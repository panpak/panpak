# The socket of systemd-resolved in the view of an app without network (2026-12-16)

Host: the maintainer's computer (`system.txt`: Ubuntu 26.04.1, kernel 7.0.0-44, Landlock ABI 8, AppArmor 5.0.2, bubblewrap 0.11.1).

Both runs use the binaries built with `cargo build --release --target x86_64-unknown-linux-musl -p panpak -p panpak-stub` from a clean tree,
and the test scripts of commit 429b117 (`tests/view.py`, `tests/app_dirs.py`, `tests/isolation.py`):

- `without-fix-view-test.txt`: binaries of commit ceed89e, the last commit before the fix (the folders `/run/systemd/resolve` and of resolv.conf
  were mounted for every app), with the scripts of 429b117 copied unchanged into the short folder `/home/user/work/rr`, which holds only them and
  the binaries. Command: `python3 /home/user/work/rr/tests/view.py /home/user/work/rrw`. The base case, an app without network, fails at the check
  `resolver_socket == 'absent'`: the socket of the resolver is in its view. Stub sha256 in `sha256.txt`.
- `with-fix-view-test.txt`: binaries of commit 429b117 (without network only the file that `/etc/resolv.conf` leads to). Command:
  `python3 tests/view.py /home/user/work/mfw` in the checkout at 429b117. All view tests pass: the app without network has no resolver socket,
  the app with network has it.

Only the presence of the socket was looked at (`os.path.lexists`); no connection to it was made and no name was looked up.

Edited after the runs: the name of the user and the work folders are replaced by `/home/user` and `/home/user/work`.
`exits.txt` has the exit status of each run.
