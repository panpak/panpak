# The socket of systemd-resolved in the view of an app without network (2026-12-16)

Host: the maintainer's computer (`system.txt`: kernel 7.0.0-44, Landlock ABI 8, AppArmor 5.0.2, bubblewrap 0.11.1). The two runs were made on the
branch view/mount-points-outside-home at ceed89e with the round-3 changes in the working tree, before they were committed (as bf6532f): the
build was not of a commit.

- `without-fix-view-test.txt`: `tests/view.py` with the stub built with the old rule (the folders `/run/systemd/resolve` and of resolv.conf
  mounted for every app): the base case, an app without network, fails at `resolver_socket == 'absent'`: the socket `io.systemd.Resolve` is in
  its view.
- `with-fix-view-test.txt`: the same test with the fix (without network only the file that `/etc/resolv.conf` leads to): all view tests pass;
  the app without network has no resolver socket, the app with network has it.

Only the presence of the socket was looked at (`os.path.lexists`); no connection to it was made and no name was looked up. Commands:
`cargo build --release --target x86_64-unknown-linux-musl -p panpak-stub`, then `python3 tests/view.py <work folder>`. Edited after the runs:
the name of the user and the work folders are replaced by `/home/user` and `/home/user/work`.
