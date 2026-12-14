#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Install packages on a CI runner with a time limit and a second mirror.
#
# Usage: scripts/apt-install.sh [--no-update] <package>...
#
# The package mirror of the runner image (azure.archive.ubuntu.com) is the largest variable of the CI: the same step took 23 s in most runs and 518 to 716 s in
# others. The first attempt has APT_LIMIT seconds (180 by default); when it does not finish or fails, the same mirror is replaced by archive.ubuntu.com and the
# second attempt has the same limit. A slow mirror that works must not turn into a failure (both mirrors were slow on the same day, and a step that used to end in
# 400 s failed): the third attempt, on the second mirror, has APT_LAST_LIMIT seconds (900 by default), and the downloads of the attempts before are kept by apt and
# go on from where they stopped. Nothing else changes: the packages are the same, from the same suite, checked by apt against the same signing keys.
# APT_DEB_CACHE=<folder> keeps the downloaded packages in that folder (a job saves it with actions/cache, under a key that names the image of the runner and the
# packages): when it already holds the packages of this list, they are installed from it with dpkg and no mirror is asked. When that fails, or the folder holds
# another list, the steps above run as without it, never worse. The packages in the folder were downloaded by apt in an earlier run of this repository, checked then
# against the signing keys; the folder is trusted as the cache of the workflow is.
# Only the sources of Ubuntu (the files of APT_SOURCES) are read: apt is given a folder of its own with a link to each of them, and no other source of the runner
# image is updated or installed from. A source of the image that is not of Ubuntu failed every attempt twice (packages.microsoft.com answered 403 on
# 2026-12-11 and 2026-12-14, tests/UNSTABLE.md), and no job needs one.
# Test hooks: APT_GET (the command, `sudo apt-get` by default), APT_SOURCES (the files that name the mirror), APT_SUDO (`sudo` by default), DPKG (`sudo dpkg`), DPKG_QUERY (`dpkg-query`).
set -u
limit="${APT_LIMIT:-180}"
last_limit="${APT_LAST_LIMIT:-900}"
apt_get="${APT_GET:-sudo apt-get}"
sudo_cmd="${APT_SUDO-sudo}"
sources="${APT_SOURCES:-/etc/apt/sources.list /etc/apt/sources.list.d/ubuntu.sources}"
dpkg_cmd="${DPKG:-sudo dpkg}"
dpkg_query="${DPKG_QUERY:-dpkg-query}"
cache="${APT_DEB_CACHE:-}"
update=1
if [ "${1:-}" = "--no-update" ]; then update=0; shift; fi
[ "$#" -gt 0 ] || { echo "usage: apt-install.sh [--no-update] <package>..." >&2; exit 2; }

parts=$(mktemp -d) || exit 1
trap 'rm -rf "$parts"' EXIT
chmod 755 "$parts"
n_sources=0
for f in $sources; do
  case "$f" in
    *.list | *.sources) [ -f "$f" ] && ln -s "$f" "$parts/$(basename "$f")" && n_sources=$((n_sources + 1)) ;;
  esac
done
if [ "$n_sources" = 0 ]; then
  echo "apt-install: none of the sources of Ubuntu is there ($sources): nothing to install from" >&2
  exit 1
fi
apt_get="$apt_get -o Dir::Etc::sourcelist=/dev/null -o Dir::Etc::sourceparts=$parts"

if [ -n "$cache" ]; then
  # The list of the packages is kept with them: a folder made for another list is not used.
  if [ -f "$cache/packages" ] && [ "$(cat "$cache/packages")" = "$*" ]; then
    shopt -s nullglob
    debs=("$cache"/*.deb)
    shopt -u nullglob
    if [ "${#debs[@]}" = 0 ] || $dpkg_cmd -i "${debs[@]}" >/dev/null; then
      missing=""
      for p in "$@"; do
        $dpkg_query -W -f='${Status}' "$p" 2>/dev/null | grep -q ' installed$' || missing="$missing $p"
      done
      if [ -z "$missing" ]; then
        echo "apt-install: installed from the cache of the job (${#debs[@]} files)" >&2
        exit 0
      fi
      echo "apt-install: the cache of the job did not install$missing; the mirror is asked" >&2
    else
      echo "apt-install: the packages of the cache of the job did not install; the mirror is asked" >&2
    fi
    $sudo_cmd dpkg --configure -a >/dev/null 2>&1 || true
    # A package that dpkg unpacked without its dependencies would make apt refuse to run: apt completes them.
    apt_get="$apt_get -f"
  fi
  # apt downloads into the folder (only the packages that this list needs); it is saved at the end of the job.
  $sudo_cmd mkdir -p "$cache/partial"
  apt_get="$apt_get -o Dir::Cache::archives=$cache/"
fi

attempt() {
  # Only the part that waits for the network has a limit: the update and the download. Stopping `apt-get install` while dpkg works on the files leaves dpkg running with
  # its lock, and every later attempt then fails with "Could not get lock /var/lib/dpkg/lock" (the CI of main failed that way on 2026-11-23: the install was at its last
  # triggers when the 180 s ended). The installation itself works on files that are on the disk and is not stopped; it waits for the lock of dpkg for a while.
  timeout --kill-after=10 "${LIMIT:-$limit}" bash -c '
    set -e
    upd=$1; apt=$2; shift 2
    if [ "$upd" = 1 ]; then $apt update -qq; fi
    $apt install -y -qq --download-only "$@"
  ' _ "$update" "$apt_get" "$@" || return $?
  $apt_get -o DPkg::Lock::Timeout=300 install -y -qq "$@"
}

done_ok() {
  # The folder is saved by the runner user; the folder of the partial downloads, empty after a download that ended, is not kept.
  if [ -n "$cache" ]; then
    $sudo_cmd rmdir "$cache/partial" 2>/dev/null || true
    $sudo_cmd chown -R "$(id -u):$(id -g)" "$cache"
    printf '%s' "$*" > "$cache/packages"
  fi
  exit 0
}

attempt "$@" && done_ok "$@"
status=$?
echo "apt-install: the first attempt did not finish in ${limit} s or failed (status $status); trying archive.ubuntu.com" >&2
for f in $sources; do
  [ -f "$f" ] && $sudo_cmd sed -i 's#//[a-z0-9.-]*archive\.ubuntu\.com#//archive.ubuntu.com#g' "$f"
done
$sudo_cmd dpkg --configure -a >/dev/null 2>&1 || true
# The lists were made from the first mirror: the next attempts always update.
update=1
attempt "$@" && done_ok "$@"
status=$?
echo "apt-install: the second attempt did not finish in ${limit} s or failed (status $status); one more, with ${last_limit} s" >&2
$sudo_cmd dpkg --configure -a >/dev/null 2>&1 || true
LIMIT="$last_limit" attempt "$@" && done_ok "$@"
status=$?
echo "apt-install: the last attempt did not finish in ${last_limit} s or failed (status $status): the packages could not be installed" >&2
exit 1
