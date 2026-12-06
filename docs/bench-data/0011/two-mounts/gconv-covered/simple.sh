#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# glibc family, the simplified variant: the family (with the full set of gconv modules) is in the tree of the app, already visible in the view at /t;
# two file mounts: the loader of the family over /lib64/ld-linux-x86-64.so.2, and an ld.so.cache that puts /t/glibc before the libraries of the
# system; GCONV_PATH=/t/glibc/gconv. The cache is made inside the sandbox by the ldconfig of the family, never outside.
# Ubuntu 24.04 in toolbox on the Fedora kernel (VM A). Local file, not in the repository.
# Usage: simple.sh [step ...]   steps: prep mech ldpath cost a l n c (default: all, in this order)
set -u
export LC_ALL=C
B=$HOME/panpak-bench/glibc; FAM=$B/d14; LIBDIR=/usr/lib/x86_64-linux-gnu; T=$B/t
TREE=$B/apptree; TG=/t/glibc; OUT=$B/simpleout; CACHE=$OUT/ld.so.cache
# For the comparison with the 3 mounts of the variant of today (folder at /run/panpak/glibc, cache made the same way as today).
G=/run/panpak/glibc; FOLDER=$B/famdir; OUT3=$B/cacheout; CACHE3=$OUT3/ld.so.cache
LOADER_REAL=$(realpath /lib64/ld-linux-x86-64.so.2)
STEPS=${*:-prep mech ldpath cost a l n c}
run() { echo "\$ $*"; "$@"; echo "[rc=$?]"; }
# The view: the system read-only, and the tree of the app at /t (in Panpak the tree is mounted anyway: it is not a mount of the variant).
VIEW=(bwrap --unshare-user --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin --symlink usr/sbin /sbin
      --ro-bind /etc /etc --proc /proc --dev /dev --tmpfs /tmp --ro-bind "$B" "$B" --ro-bind "$TREE" /t)
# The two mounts of the simplified variant.
S2=(--ro-bind "$TREE/glibc/ld-linux-x86-64.so.2" /lib64/ld-linux-x86-64.so.2 --ro-bind "$CACHE" /etc/ld.so.cache)
GC=(env GCONV_PATH=$TG/gconv)
# The 3 mounts of today, and two neutral controls (the same mounts, of the files of the system onto themselves).
V3=(--ro-bind "$FOLDER" "$G" --ro-bind "$FOLDER/ld-linux-x86-64.so.2" "$LOADER_REAL" --ro-bind "$CACHE3" /etc/ld.so.cache)
N2=(--ro-bind "$LOADER_REAL" "$LOADER_REAL" --ro-bind /etc/ld.so.cache /etc/ld.so.cache)
LIBS="libstdc++.so.6 libnss_systemd.so.2 $(cd $LIBDIR && ls libgallium-*.so libLLVM.so.* libEGL_mesa.so.0 libGLX_mesa.so.0 2>/dev/null | tr '\n' ' ')"

echo "== facts $(date -Is)"
ldd --version | head -1; uname -r; bwrap --version; cat /proc/loadavg
echo "loader of the system: /lib64/ld-linux-x86-64.so.2 -> $LOADER_REAL"

for s in $STEPS; do case $s in
prep)
  echo; echo "== prep: the tree of the app with the family in glibc/ (lib, gconv, the ldconfig of the family)"
  rm -rf "$TREE" "$OUT" "$FOLDER" "$OUT3"; mkdir -p "$TREE/glibc" "$OUT" "$FOLDER" "$OUT3"
  cp -a "$FAM"/lib/. "$TREE/glibc/"; cp -a "$FAM/gconv-full" "$TREE/glibc/gconv"; mkdir -p "$TREE/glibc/sbin"; cp -a "$FAM/ldconfig" "$TREE/glibc/sbin/ldconfig"
  printf '#!/bin/sh\necho app\n' > "$TREE/app"; chmod +x "$TREE/app"
  echo "tree/glibc: $(find "$TREE/glibc" -type f | wc -l) files, $(du -sb "$TREE/glibc" | cut -f1) bytes; ldconfig sha256 $(sha256sum "$TREE/glibc/sbin/ldconfig" | cut -c1-16)..."
  printf '%s\n' "$TG" 'include /etc/ld.so.conf.d/*.conf' > "$OUT/ld.so.conf"
  echo "-- ld.so.conf:"; cat "$OUT/ld.so.conf"
  echo "-- the cache made INSIDE the sandbox (own user, pid, net, ipc, uts namespaces, no capabilities, new session), by the ldconfig of the family;"
  echo "   the only writable place is the folder of the output (in Panpak: a folder of the app's data). Timed."
  t0=$(date +%s%N)
  run "${VIEW[@]}" --unshare-pid --unshare-net --unshare-ipc --unshare-uts --cap-drop ALL --new-session --die-with-parent --bind "$OUT" /out \
      -- /t/glibc/sbin/ldconfig -X -C /out/ld.so.cache -f /out/ld.so.conf
  echo "time of the ldconfig run in the sandbox (with bwrap): $(( ($(date +%s%N) - t0) / 1000000 )) ms"
  ls -l "$CACHE"; sha256sum "$CACHE"
  echo "-- the header and the size of the cache (format glibc-ld.so.cache1.1):"
  python3 - "$CACHE" <<'PY'
import struct, sys
d = open(sys.argv[1], "rb").read()
magic = d[:20]; nlibs, lstr = struct.unpack_from("<II", d, 20); flags = d[28]; ext_off = struct.unpack_from("<I", d, 32)[0]
print(f"magic {magic!r} nlibs {nlibs} len_strings {lstr} flags {flags} extension_offset {ext_off} file {len(d)} bytes")
hdr = 48; ent = 24
strings = hdr + nlibs * ent
print(f"header {hdr} + entries {nlibs}x{ent} = {strings}; string table at {strings}; extensions from {ext_off}")
def s(off):
    e = d.index(b"\0", off); return d[off:e].decode()
names = []
for i in range(nlibs):
    fl, k, v, osv, hw = struct.unpack_from("<iIIIQ", d, hdr + i * ent)
    names.append((s(k), s(v), fl, hw))
fam = [n for n in names if n[1].startswith("/t/glibc/")]
print(f"entries of the family: {len(fam)}; first entries for libc.so.6: {[n[1] for n in names if n[0] == 'libc.so.6']}")
print(f"entries with a hwcap value: {sum(1 for n in names if n[3])}; flags seen: {sorted(set(n[2] for n in names))}")
if ext_off:
    m, cnt = struct.unpack_from("<II", d, ext_off); print(f"extension header magic {m:#x} count {cnt}")
PY
  echo "-- the entries for the family names, in the order of the cache (= the order of the lookup):"
  "${VIEW[@]}" "${S2[@]}" -- /t/glibc/sbin/ldconfig -p -C /etc/ld.so.cache 2>/dev/null | grep -E '\b(libc|libm|libpthread|libdl|libresolv|libnss_files|libnss_dns|libnss_compat)\.so\.[0-9]+ '
  echo "entries: in the view $("${VIEW[@]}" "${S2[@]}" -- /sbin/ldconfig -p | head -1); of the system $(/sbin/ldconfig -p | head -1)"
  echo "-- for the comparison: the folder and the cache of the 3 mounts of today (made as today: ldconfig of the system, folder at $G)"
  cp -a "$FAM"/lib/. "$FOLDER"/; cp -a "$FAM/gconv-full" "$FOLDER/gconv"
  printf '%s\n' "$G" 'include /etc/ld.so.conf.d/*.conf' > "$OUT3/ld.so.conf"
  bwrap --unshare-user --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin --symlink usr/sbin /sbin --ro-bind /etc /etc \
     --proc /proc --dev /dev --tmpfs /tmp --ro-bind "$FOLDER" "$G" --bind "$OUT3" "$OUT3" --tmpfs /var/cache/ldconfig -- /sbin/ldconfig -X -i -C "$CACHE3" -f "$OUT3/ld.so.conf"
  sha256sum "$CACHE3"
  ;;
mech)
  echo; echo "== mechanism: t without --library-path and without LD_LIBRARY_PATH, in the view with the 2 mounts and GCONV_PATH"
  run env -u LD_LIBRARY_PATH "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- "$T" libstdc++.so.6
  echo "-- where libc and the loader come from (LD_DEBUG=libs), the maps of python3 and grep, and the inodes:"
  "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- /bin/sh -c "LD_DEBUG=libs $T 2>&1 >/dev/null | grep -E 'trying file=.*libc.so|calling init: .*(libc.so|ld-linux)' | head -4
    python3 -c 'import re; [print(l.split()[4], l.split()[-1]) for l in open(\"/proc/self/maps\") if re.search(r\"libc\.so|ld-linux|libm\.so\", l)]' | sort -u
    grep -E 'libc\.so|ld-linux|libm\.so' /proc/self/maps | awk '{print \$5, \$6}' | sort -u
    stat -L -c '%n %i' $TG/libc.so.6 $TG/ld-linux-x86-64.so.2 /lib64/ld-linux-x86-64.so.2 $LOADER_REAL $LIBDIR/libc.so.6"
  echo "-- programs of the host in the view (sh, python3, perl, ls, getent):"
  run "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- /bin/sh -c 'python3 -c "import ssl;print(\"python\", ssl.OPENSSL_VERSION)"; perl -e "print \"perl ok\n\""; ls / | head -3; getent passwd $(id -u) | cut -d: -f1'
  ;;
ldpath)
  echo; echo "== LD_LIBRARY_PATH that names the folder of the glibc of the system, without and with its removal (and, for the record, with /t/glibc put first)"
  # What the stub would do: drop every entry whose real path is the folder of the libc of the system; the libraries of that folder stay reachable
  # through the cache, after the family.
  SYSDIR=$(dirname "$(realpath $LIBDIR/libc.so.6)")
  clean() { local out=() e; IFS=: read -ra parts <<< "$1"; for e in "${parts[@]}"; do [ -n "$e" ] && [ "$(realpath -m "$e")" = "$SYSDIR" ] && continue; out+=("$e"); done; (IFS=:; echo "${out[*]}"); }
  for val in "$LIBDIR" "/lib/x86_64-linux-gnu" "/opt/none/lib:$LIBDIR" "$LIBDIR/:/usr/lib"; do
    c=$(clean "$val")
    echo "-- LD_LIBRARY_PATH='$val'"
    echo "   without removal:"; "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- /usr/bin/env LD_LIBRARY_PATH="$val" "$T" $LIBS 2>&1 | sed -n '1p;$p' | sed 's/^/     /'
      "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- /usr/bin/env LD_LIBRARY_PATH="$val" /bin/true; echo "     /bin/true rc=$?"
    echo "   with removal (LD_LIBRARY_PATH='$c'):"; "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- /usr/bin/env LD_LIBRARY_PATH="$c" "$T" $LIBS 2>&1 | grep -v ': ok$' | sed 's/^/     /'
      "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- /usr/bin/env LD_LIBRARY_PATH="$c" /bin/sh -c 'python3 -c "import ssl; print(1)" >/dev/null && echo "     python3 ok"'
    echo "   with /t/glibc first (LD_LIBRARY_PATH='$TG:$val'):"; "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- /usr/bin/env LD_LIBRARY_PATH="$TG:$val" "$T" $LIBS 2>&1 | grep -v ': ok$' | sed 's/^/     /'
  done
  ;;
cost)
  echo; echo "== cost: /bin/true in the view (tree at /t in every case), 30 starts per case after 5 warm-ups, alternated, 2 rounds (ms). Load before: $(cat /proc/loadavg)"
  SEP=$'\x1f'
  S2F=$(IFS=$SEP; echo "${S2[*]}"); V3F=$(IFS=$SEP; echo "${V3[*]}"); N2F=$(IFS=$SEP; echo "${N2[*]}")
  for round in 1 2; do
  echo "-- round $round"
  S2F=$S2F V3F=$V3F N2F=$N2F GCONV_PATH=$TG/gconv python3 - "${VIEW[@]}" -- /bin/true <<'PY'
import os, subprocess, sys, time, statistics as st
a = sys.argv[1:]; k = a.index("--")
sp = lambda n: os.environ[n].split("\x1f")
cases = [("0 mounts", []), ("2 neutral mounts (control)", sp("N2F")), ("2 mounts (simplified)", sp("S2F")), ("3 mounts (variant of today)", sp("V3F"))]
r = {}
for i in range(35):
    for name, extra in cases:
        t = time.perf_counter(); p = subprocess.run(a[:k] + extra + a[k:]); d = (time.perf_counter() - t) * 1000
        assert p.returncode == 0, name
        if i >= 5: r.setdefault(name, []).append(d)
base = st.median(r["0 mounts"])
for n, v in r.items():
    print(f"{n:30s}: median {st.median(v):6.2f} ms stdev {st.stdev(v):5.2f} min {min(v):6.2f} max {max(v):6.2f} (n={len(v)}) difference {st.median(v) - base:+.2f} ms")
PY
  done
  echo "load after: $(cat /proc/loadavg)"
  ;;
gconv3)
  echo; echo "== gconv, third mount: an empty folder over the gconv folder that the libc of the family has compiled in ($LIBDIR/gconv), only when the"
  echo "   family wins; with GCONV_PATH=$TG/gconv. Which gconv files are opened, and does it work"
  EMPTY=$B/empty; rm -rf "$EMPTY"; mkdir -p "$EMPTY"
  echo "-- the path compiled in the libc of the family: $(grep -a -o '/usr/lib[a-z0-9_/-]*/gconv' "$TREE/glibc/libc.so.6" | sort -u | tr '\n' ' ')"
  for mode in bind tmpfs; do
    if [ $mode = bind ]; then E3=(--ro-bind "$EMPTY" "$LIBDIR/gconv"); else E3=(--tmpfs "$LIBDIR/gconv"); fi
    echo "-- third mount as $mode"
    run "${GC[@]}" "${VIEW[@]}" "${S2[@]}" "${E3[@]}" -- "$T"
    run "${GC[@]}" "${VIEW[@]}" "${S2[@]}" "${E3[@]}" -- python3 -c '
from gi.repository import GLib
for enc, b in (("ISO-8859-1", b"\xe8"), ("SHIFT_JIS", b"\x82\xa0"), ("EUC-KR", b"\xb0\xa1"), ("GB18030", b"\xb0\xa1")):
    try: print("g_convert", enc, GLib.convert(b, "UTF-8", enc)[0].decode())
    except Exception as x: print("g_convert", enc, "FAIL", x)'
    echo "   gconv files opened by t (strace -f -e openat,stat-like, without ENOENT), and the ENOENT ones under $LIBDIR/gconv:"
    "${GC[@]}" strace -f -qq -e trace=openat -o "$B/c.log" "${VIEW[@]}" "${S2[@]}" "${E3[@]}" -- "$T" >/dev/null
    grep -E 'gconv' "$B/c.log" | grep -v ENOENT | sed -E 's/^[0-9]+ +//; s/, O_[A-Z|_]+.*= ([0-9]+).*/ = ok/' | sort -u | sed 's/^/   /'
    grep -E "$LIBDIR/gconv" "$B/c.log" | grep ENOENT | sed -E 's/^[0-9]+ +//; s/, O_.*//' | sort -u | sed 's/^/   ENOENT /'
    echo "   ls of $LIBDIR/gconv in the view: $("${VIEW[@]}" "${S2[@]}" "${E3[@]}" -- ls -A $LIBDIR/gconv | wc -l) entries"
  done
  echo "-- without GCONV_PATH and with the empty folder (what a program sees if GCONV_PATH is dropped, for example by a script that clears the environment):"
  run env -u GCONV_PATH "${VIEW[@]}" "${S2[@]}" --ro-bind "$EMPTY" "$LIBDIR/gconv" -- "$T"
  echo; echo "== cost of the third mount: /bin/true, tree at /t in every case, 30 starts per case after 5 warm-ups, alternated, 3 rounds. Load: $(cat /proc/loadavg)"
  SEP=$'\x1f'
  S2F=$(IFS=$SEP; echo "${S2[*]}"); B3F=$(IFS=$SEP; echo "${S2[*]}${SEP}--ro-bind${SEP}$EMPTY${SEP}$LIBDIR/gconv"); T3F=$(IFS=$SEP; echo "${S2[*]}${SEP}--tmpfs${SEP}$LIBDIR/gconv")
  for round in 1 2 3; do
  echo "-- round $round"
  S2F=$S2F B3F=$B3F T3F=$T3F GCONV_PATH=$TG/gconv python3 - "${VIEW[@]}" -- /bin/true <<'PY'
import os, subprocess, sys, time, statistics as st
a = sys.argv[1:]; k = a.index("--")
sp = lambda n: os.environ[n].split("\x1f")
cases = [("0 mounts", []), ("2 mounts", sp("S2F")), ("3 mounts (empty folder bound)", sp("B3F")), ("3 mounts (tmpfs)", sp("T3F"))]
r = {}
for i in range(35):
    for name, extra in cases:
        t = time.perf_counter(); p = subprocess.run(a[:k] + extra + a[k:]); d = (time.perf_counter() - t) * 1000
        assert p.returncode == 0, name
        if i >= 5: r.setdefault(name, []).append(d)
base = st.median(r["0 mounts"]); two = st.median(r["2 mounts"])
for n, v in r.items():
    print(f"{n:30s}: median {st.median(v):6.2f} ms stdev {st.stdev(v):5.2f} (n={len(v)}) vs 0: {st.median(v) - base:+.2f} ms, vs 2 mounts: {st.median(v) - two:+.2f} ms")
PY
  done
  echo "load after: $(cat /proc/loadavg)"
  ;;
a)
  echo; echo "== A: the libraries of the host under the 2.43 of the family, view with the 2 mounts, no --library-path, no LD_LIBRARY_PATH"
  run env -u LD_LIBRARY_PATH "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- "$T" $LIBS
  ;;
l)
  echo; echo "== L: the locales of the host read by the 2.43 (view with the 2 mounts); the reference outside the view is in the third part"
  for l in it_IT.UTF-8 en_US.UTF-8 ja_JP.UTF-8 de_DE@euro C.UTF-8; do
    run env LC_ALL=$l "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- /bin/sh -c "$T | sed -n 1,2p; date; ls --zzz 2>&1 | head -1"
  done
  run env LC_ALL=it_IT.UTF-8 "${GC[@]}" "${VIEW[@]}" "${S2[@]}" -- python3 -c 'import locale; locale.setlocale(locale.LC_ALL,""); print(sorted(["è","e","z","a"], key=locale.strxfrm), locale.format_string("%.2f",1234.5,True))'
  ;;
n)
  echo; echo "== N: NSS in the view with the 2 mounts (plus /run/systemd, /run/dbus and /run/host: in the toolbox /etc/resolv.conf points into /run/host)"
  grep -v -e '^#' -e '^$' /etc/nsswitch.conf
  NV=("${VIEW[@]}" --ro-bind-try /run/systemd /run/systemd --ro-bind-try /run/dbus /run/dbus --ro-bind-try /run/host /run/host "${S2[@]}")
  for conf in system compat; do
    X=()
    if [ $conf = compat ]; then
      sed -E 's/^passwd:.*/passwd:         compat systemd/' /etc/nsswitch.conf > "$B/nsswitch-compat.conf"; X=(--ro-bind "$B/nsswitch-compat.conf" /etc/nsswitch.conf)
      echo "-- with passwd: compat systemd (bound over /etc/nsswitch.conf)"
    else echo "-- with the nsswitch.conf of the system"; fi
    run "${GC[@]}" "${NV[@]}" "${X[@]}" -- /bin/sh -c "$T | grep -E 'getpwuid|getaddrinfo'; getent passwd \$(id -u); getent hosts localhost; getent hosts example.org; echo '-- the nss modules initialised (LD_DEBUG=libs, calling init):'; LD_DEBUG=libs getent hosts example.org 2>&1 >/dev/null | grep -E 'calling init: .*nss' | sort -u; LD_DEBUG=libs $T 2>&1 >/dev/null | grep -E 'calling init: .*nss|cannot open' | sort -u"
  done
  ;;
c)
  echo; echo "== C: gconv from the tree of the app (GCONV_PATH=$TG/gconv), and for the record without GCONV_PATH"
  for mode in path unset; do
    if [ $mode = path ]; then E=("${GC[@]}"); echo "-- GCONV_PATH=$TG/gconv"; else E=(env -u GCONV_PATH); echo "-- no GCONV_PATH (the compiled path: the modules of the system, 2.39)"; fi
    run "${E[@]}" "${VIEW[@]}" "${S2[@]}" -- "$T"
    run "${E[@]}" "${VIEW[@]}" "${S2[@]}" -- python3 -c '
from gi.repository import GLib
for enc, b in (("ISO-8859-1", b"\xe8"), ("SHIFT_JIS", b"\x82\xa0"), ("EUC-KR", b"\xb0\xa1"), ("GB18030", b"\xb0\xa1")):
    try: print("g_convert", enc, GLib.convert(b, "UTF-8", enc)[0].decode())
    except Exception as x: print("g_convert", enc, "FAIL", x)'
    echo "   gconv files opened by t (strace -f -e openat, without ENOENT):"
    "${E[@]}" strace -f -qq -e trace=openat -o "$B/c.log" "${VIEW[@]}" "${S2[@]}" -- "$T" >/dev/null
    grep -E 'gconv' "$B/c.log" | grep -v ENOENT | sed -E 's/^[0-9]+ +//; s/, O_[A-Z|_]+.*= ([0-9]+).*/ = ok/' | sort -u | sed 's/^/   /'
  done
  ;;
*) echo "unknown step $s" >&2;;
esac; done
echo; echo "== end $(date -Is)"
