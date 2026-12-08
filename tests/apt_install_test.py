#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""scripts/apt-install.sh: a first attempt that hangs on the first mirror is stopped, the mirror is replaced, and the second attempt installs. With
APT_DEB_CACHE, the packages are downloaded into the folder and installed from it the next time, without the mirror; a folder that does not install
falls back to the mirror."""
import os
import subprocess
import tempfile
import time
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "scripts" / "apt-install.sh"


def run(tmp, mirror, apt_body, limit=2, last=60, extra=None):
    sources = tmp / "ubuntu.sources"
    sources.write_text(f"URIs: http://{mirror}/ubuntu/\n")
    fake = tmp / "apt-get"
    fake.write_text(f"#!/bin/sh\necho \"$@\" >> '{tmp}/calls'\n{apt_body.replace('SRC', str(sources))}\n")
    fake.chmod(0o755)
    env = dict(os.environ, APT_GET=str(fake), APT_SOURCES=str(sources), APT_SUDO="", APT_LIMIT=str(limit), APT_LAST_LIMIT=str(last))
    env.update(extra or {})
    start = time.time()
    r = subprocess.run([str(SCRIPT), "pkg-a", "pkg-b"], env=env, capture_output=True, text=True, timeout=60)
    return r, time.time() - start, sources.read_text()


def main():
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)
        # The first mirror hangs, the second answers.
        hang_on_azure = 'if grep -q azure SRC; then sleep 300; fi; exit 0'
        r, took, text = run(tmp, "azure.archive.ubuntu.com", hang_on_azure)
        assert r.returncode == 0, r
        assert "trying archive.ubuntu.com" in r.stderr and "archive.ubuntu.com/ubuntu/" in text and "azure" not in text, (r.stderr, text)
        assert took < 30, took
        calls = (tmp / "calls").read_text()
        assert "install -y -qq pkg-a pkg-b" in calls and "install -y -qq --download-only pkg-a pkg-b" in calls, calls
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)
        # A good first mirror: one attempt, nothing rewritten.
        r, _, text = run(tmp, "azure.archive.ubuntu.com", "exit 0")
        assert r.returncode == 0 and "trying" not in r.stderr and "azure" in text, (r.stderr, text)
    with tempfile.TemporaryDirectory() as t:
        # A slow mirror that works must not become a failure: both limited attempts hang, the last one (a longer limit) finishes.
        slow = 'n=$(grep -c "^update" CALLS); if [ "$1" = update ] && [ "$n" -le 2 ]; then sleep 300; fi; exit 0'.replace('CALLS', str(Path(t) / 'calls'))
        r, took, _ = run(Path(t), "azure.archive.ubuntu.com", slow)
        assert r.returncode == 0 and "one more, with 60 s" in r.stderr and took < 40, (r.stderr, took)
    with tempfile.TemporaryDirectory() as t:
        # Both fail: it says so and fails.
        r, _, _ = run(Path(t), "azure.archive.ubuntu.com", "exit 100")
        assert r.returncode == 1 and "could not be installed" in r.stderr and "status 100" in r.stderr, r
    with tempfile.TemporaryDirectory() as t:
        # The installation itself is not stopped by the limit: a slow install (longer than the limit) ends well, with one install call and no second attempt.
        slow_install = 'if [ "$1" = -o ]; then sleep 4; fi; exit 0'
        r, took, _ = run(Path(t), "azure.archive.ubuntu.com", slow_install, limit=2)
        calls = (Path(t) / "calls").read_text()
        assert r.returncode == 0 and "trying" not in r.stderr and calls.count("-o DPkg::Lock::Timeout=300 install") == 1, (r.stderr, calls)
    cache_cases()
    print("apt_install PASS")


def fake(path, body):
    path.write_text(f"#!/bin/sh\n{body}\n")
    path.chmod(0o755)
    return str(path)


# The fake apt-get writes a package into the folder that `-o Dir::Cache::archives=` names, when it downloads.
DOWNLOAD = 'for a in "$@"; do case "$a" in Dir::Cache::archives=*) d=${a#Dir::Cache::archives=};; esac; done; ' \
    'case "$*" in *--download-only*) : > "${d}pkg-a_1_amd64.deb";; esac; exit 0'


def cache_cases():
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)
        cache = tmp / "cache"
        # An empty folder: apt downloads into it, and the list is written beside the packages; the folder of partial downloads is not kept.
        r, _, _ = run(tmp, "azure.archive.ubuntu.com", DOWNLOAD, extra={"APT_DEB_CACHE": str(cache)})
        assert r.returncode == 0, r
        assert (cache / "pkg-a_1_amd64.deb").exists() and (cache / "packages").read_text() == "pkg-a pkg-b", list(cache.iterdir())
        assert not (cache / "partial").exists()
        assert f"Dir::Cache::archives={cache}/" in (tmp / "calls").read_text()
        # The same list again: installed from the folder with dpkg, no call of apt-get.
        (tmp / "calls").unlink()
        installed = {"DPKG": fake(tmp / "dpkg", f'echo "$@" >> {tmp}/dpkg-calls; exit 0'),
                     "DPKG_QUERY": fake(tmp / "dpkg-query", "printf 'install ok installed'")}
        r, _, _ = run(tmp, "azure.archive.ubuntu.com", "exit 100", extra={"APT_DEB_CACHE": str(cache), **installed})
        assert r.returncode == 0 and "installed from the cache of the job (1 files)" in r.stderr, r
        assert not (tmp / "calls").exists(), (tmp / "calls").read_text()
        assert (tmp / "dpkg-calls").read_text().strip() == f"-i {cache}/pkg-a_1_amd64.deb"
        # dpkg fails on the folder: the mirror is asked, as without the folder.
        broken = dict(installed, DPKG=fake(tmp / "dpkg-bad", "exit 1"))
        r, _, _ = run(tmp, "azure.archive.ubuntu.com", DOWNLOAD, extra={"APT_DEB_CACHE": str(cache), **broken})
        assert r.returncode == 0 and "did not install; the mirror is asked" in r.stderr and "install -y -qq pkg-a pkg-b" in (tmp / "calls").read_text(), r
        assert f"-f -o Dir::Cache::archives={cache}/ -o DPkg::Lock::Timeout=300 install -y -qq pkg-a pkg-b" in (tmp / "calls").read_text(), \
            "apt completes what dpkg left"
        # dpkg ends well but a package of the list is not installed: the mirror is asked.
        (tmp / "calls").unlink()
        absent = dict(installed, DPKG_QUERY=fake(tmp / "dpkg-query-absent", "printf 'unknown ok not-installed'"))
        r, _, _ = run(tmp, "azure.archive.ubuntu.com", DOWNLOAD, extra={"APT_DEB_CACHE": str(cache), **absent})
        assert r.returncode == 0 and "did not install pkg-a pkg-b; the mirror is asked" in r.stderr and (tmp / "calls").exists(), r
        # A folder made for another list is not used.
        (tmp / "calls").unlink()
        (tmp / "dpkg-calls").unlink()
        (cache / "packages").write_text("other")
        r, _, _ = run(tmp, "azure.archive.ubuntu.com", DOWNLOAD, extra={"APT_DEB_CACHE": str(cache), **installed})
        assert r.returncode == 0 and not (tmp / "dpkg-calls").exists() and (tmp / "calls").exists(), r
        assert (cache / "packages").read_text() == "pkg-a pkg-b"


if __name__ == "__main__":
    main()
