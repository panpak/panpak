# Tests that failed once and then passed

A test that fails and then passes on its own is written here, with the date, the symptom and what was tried. **If it fails a second time, it is investigated before
anything else is merged**: it is not run again until it passes. A test leaves this list when its cause is found and fixed (the entry is then moved to the CHANGELOG), or
after a long time without a second failure, with a line that says so.

Worked example: `tests/pty.py` failed 3 times in the full suite and never alone. The failing step printed the answer of the terminal (`^C` and then the typed line, no prompt): the job did not die. Cause: the suite was started as a background command of a non-interactive shell, which makes SIGINT ignored for everything it starts, and an ignored signal is inherited through `exec`, so `sleep 30` in the shell of the test ignored Ctrl+C. Found by running the test with SIGINT ignored (it then fails every time); fixed by putting SIGINT back to its default in the child of the pty. The earlier guess (a wait of a fixed time after `fg`) was wrong, and the test says why it failed now.

| Test | First seen | Symptom | What is known | Count |
|---|---|---|---|---|
| `tests/apps/test_harness.py` `WindowEventsReader.test_close_ends_the_reader` | 2026-12-10, pull request 196 (run 48478892733, job `build-test`) | `assertTrue(readers)` failed: no new thread was found after `display.WindowEvents` started its reader; passed when the job ran again | Cause found: the test took the reader to be the thread whose ident was not alive before, and CPython gives the ident of a thread that has ended to the next one, so a thread of an earlier test that ended at that moment hid the reader (CPython says so: "Thread identifiers may be recycled when a thread exits and another thread is created", `threading.Thread.ident`; shown directly with a thread started after another one ended: the check by ident finds nothing, the check by object finds it). Fixed by the pull request of the branch `test/harness-reader-thread-by-object`: the test compares the thread objects. The row stays as a record, by the maintainer's choice: a second failure would show the cause was wrong. | 1 |
| `tests/view.py` (the start after a killed copy of the app) | 2026-12-11, pull request 199 (run 48771518579, job `build-test`) | `FileNotFoundError: /proc/3105/cmdline` at the line that waits for the processes of the killed copy to end; green in the other run of the same commit | Cause found: the wait listed `/proc`, checked that `/proc/<pid>/cmdline` existed and then read it, and a process that ends between the check and the read has no file any more. Fixed by the pull request of the branch `tests/view-proc-race`: the read takes a process that has ended as one with an empty command line (`cmdline()` in `tests/view.py`), as the other reads of `/proc` in that file already did. The row stays as a record, as the one above. | 1 |

## Failures of the infrastructure, not of a test

A job that fails because of the machine or the network (apt locked, a download that times out, a runner that is lost) and passes when it is run again. If one repeats, it is fixed (a retry in the workflow, a cache, a mirror).

| Job | Date | Symptom | Run again | Count |
|---|---|---|---|---|
| private-bus (pull request 95, and main run 317) | 2026-11-23 | `E: Could not get lock /var/lib/dpkg/lock` while installing packages; `apt-install.sh` tried 3 times, the last for 900 s | green | 2 |
| fuzz-smoke (fuzz_path), main run of 499b8b7 | 2026-11-24 | `actions/checkout` failed twice: `Failed to connect to github.com port 443 after 135911 ms`; `gate` red because it needs that job | main run of b08ff0c green (the check-out is not repeated by hand: a later push ran the same jobs) | 1 |
| private-bus (pull request 179, run 48092144002) | 2026-12-08 | `apt-install.sh` could not install the packages: three attempts timed out (180 s, 180 s, 900 s; status 124); `gate` red because it needs that job | green (the two failed jobs run again) | 1 |
| rust-tests (points) (pull request 202, run 48854808512) | 2026-12-11 | `apt-install.sh`: `packages.microsoft.com/ubuntu/24.04/prod noble InRelease 403 Forbidden`, "no longer signed", on all three attempts (the runner image's own source; archive.ubuntu.com fallback replaces only the Ubuntu sources); `gate` red because it needs that job | green (failed jobs run again) | 1 |

Cause of the first row (two failures): the first attempt of `apt-install.sh` stopped `apt-get install` after 180 s while dpkg was at its last triggers; dpkg went on with its lock and the other attempts failed on it. Fixed: only the update and the download have a limit, the installation is not stopped (`scripts/apt-install.sh`, `tests/apt_install_test.py`).

The row of pull request 179 is a failure of the mirrors themselves in `private-bus` (the first row was a lock left by the script; the job was already slow on them, 518 to 716 s on 2026-11-18, docs/CI.md): the update or the download did not end on either mirror. Fixed: the packages of the job are kept with actions/cache and installed from it with no mirror (`APT_DEB_CACHE`, docs/CI.md); only a run with a new image of the runner asks the mirrors.
