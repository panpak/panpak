#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# Mixed libglvnd dispatchers: libOpenGL of 1.5.0 next to libGLdispatch of 1.7.0, against each whole family.
# Usage: glvnd-mix.sh <image rootfs> <work folder>
# The work folder holds src/libglvnd-v1.5.0.tar.gz, src/libglvnd-v1.7.0.tar.gz (from gitlab.freedesktop.org/glvnd/libglvnd, archive of the tag)
# and src/t.c (the t.c next to this script). Everything runs in the build image (read-only, no network, only the minimal /dev of bwrap, no GPU): the two releases are built from source with meson, t.c with
# gcc against the image's headers, and t runs with Mesa's EGL vendor of the image (surfaceless, llvmpipe; the vendor folder is given, since a
# libglvnd built with another prefix looks for vendors under that prefix). Three cases, 5 runs each:
# 1.7.0 whole, 1.5.0 whole, mix (libOpenGL.so.0 of 1.5.0, the other six of 1.7.0). Prints each run's exit status and output (unbuffered, so the
# lines before a crash are kept).
set -eu
root=$1
work=$(cd "$2" && pwd)
run() {
    bwrap --ro-bind "$root" / --bind "$work" /work --dev /dev --proc /proc --tmpfs /tmp --unshare-all --die-with-parent --new-session \
        --clearenv --setenv PATH /usr/bin:/bin --setenv HOME /tmp --chdir /work "$@"
}
echo "date: $(date '+%F %T %Z'); host kernel: $(uname -srm); image: $(basename "$(dirname "$root")"); Debian $(run cat /etc/debian_version)"
for v in 1.5.0 1.7.0; do
    if [ ! -e "$work/inst-$v/lib/libGLdispatch.so.0" ]; then
        run sh -c "tar -xzf src/libglvnd-v$v.tar.gz -C /tmp && cd /tmp/libglvnd-v$v && meson setup b --prefix=/work/inst-$v --libdir=lib --buildtype=release >/dev/null && ninja -C b install >/dev/null"
    fi
    echo "built $v: $(ls "$work/inst-$v/lib" | grep -c '\.so\.[0-9]*$') libraries"
done
run gcc -O1 -o t src/t.c -lEGL -lOpenGL
mkdir -p "$work/mix"
for f in libGLdispatch.so.0 libGL.so.1 libGLX.so.0 libEGL.so.1 libGLESv1_CM.so.1 libGLESv2.so.2; do ln -sfn "../inst-1.7.0/lib/$f" "$work/mix/$f"; done
ln -sfn ../inst-1.5.0/lib/libOpenGL.so.0 "$work/mix/libOpenGL.so.0"
echo "mix: $(cd "$work/mix" && for f in *; do printf '%s -> %s; ' "$f" "$(readlink "$f")"; done)"
for case in inst-1.7.0/lib inst-1.5.0/lib mix; do
    for i in 1 2 3 4 5; do
        set +e
        out=$(run env LD_LIBRARY_PATH="/work/$case" __EGL_VENDOR_LIBRARY_DIRS=/usr/share/glvnd/egl_vendor.d LIBGL_ALWAYS_SOFTWARE=1 stdbuf -o0 ./t 2>&1)
        rc=$?
        set -e
        echo "== $case run $i: exit status $rc$( [ $rc -gt 128 ] && echo " (signal $((rc - 128)))")"
        echo "$out"
    done
done
