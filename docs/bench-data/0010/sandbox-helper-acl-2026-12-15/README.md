# Who may run the sandbox helper: an ACL of its folder, and the other ways (2026-12-15)

Decision 0010, "Who may run it". The question: can the person start a Chromium app with its own sandbox right after the permission is
given, with no new login, while every other account of the machine stays unable to run the sandbox helper?

- Machine: the Ubuntu 26.04.1 test VM (kernel 7.0.0-44-generic, polkitd 127, packagekit 1.3.4, `kernel.yama.ptrace_scope` 1,
  `fs.protected_hardlinks` 1), from its clean snapshot, with the graphical session of the autologin. One run, 07:44 to 07:47.
- Programs: the sandbox helper built from the code pull request (sha256 `a3c74a5592ab2f73e787454b27fff32a52f4cdf463beb84ac23907b1f6e18958`),
  its profile file (sha256 `153728287b3c434caa8c9da72100e474cf6d3329870d48d1eb75e7dfa4af5db9`), the runtime of the same build with the use of
  the sandbox helper (stub sha256 `5cf6b9d83980383cbb15212a4ffe143b6df697d672b584b40bf9345350ca6b0b`, checked on the running stubs), and
  Brave 1.101.63 (Chromium 159.0.8154.59) packed from Brave's `.deb` with `inner_sandbox = "chromium"`.
- "Old session": a process started by the systemd user manager of the autologin (`systemd-run --user`). Its groups are those of the login
  at boot, the same as `gnome-shell`'s (P0 in `A.txt`), so a program started there sees what a browser started from the desktop sees.
- `A.txt`: one ssh login opened before any change of groups (P0 to P4). `B.txt`: a new login (P5). The user name is replaced with `user`
  and the host name with `vm`; the progress lines of `apt` and the lines of `debconf` are removed, and so are the kernel log lines at the
  end of `B.txt`.
- `tools/`: the script run on the VM (`vmtest.sh`), the build of the test packages (`mkdebs.sh`), and the test programs of the ways that
  were not chosen (`sgcheck.c`, `ptr.py`, `pkprobe`, the polkit action and rule). None of them is code of Panpak.

## Results

| Way | With no new login | Another account | An update with `dpkg` | Removal |
|---|---|---|---|---|
| ACL `u:user:--x` on `/usr/libexec/panpak/` (mode 0750; the file 0755) | Brave "You are adequately sandboxed", video playing, own sandbox on after 1661 ms; after two updates, 436 ms | running it, listing the folder and a hard link: refused | 1 to 2 (file replaced): the folder keeps 0750 and the entry; 2 to 3 (the package ships the folder 0755): the same; a reinstall: the same. An entry on the file is lost at the update | the next start is refused |
| Group `panpak`, the member added by the package from `SUDO_USER` | no: `SUDO_USER=user` under `sudo apt`, the member is added, but the old session has no group: the sandbox helper is refused and Brave stops with `PANPAK-E2009`; `newgrp` and `sg` are not installed | (not tried) | (not tried) | a new login that has the group keeps it after `gpasswd -d` |
| `pkexec --user <self>` with a polkit rule `subject.isInGroup("panpak")` | yes, as a mechanism (Brave not tried); the program runs with the group | "Not authorized" | (not tried) | the next start falls back to the default of the action (here `auth_admin`: a password is asked) |
| A setgid program (root:panpak 2755) that reads the group from the user database and then drops it | yes, as a mechanism (Brave not tried) | refused; under `PTRACE_TRACEME` the setgid bit does not apply and it refuses; `PTRACE_ATTACH` fails with `EPERM` | (not tried) | the next start is refused |

`pkexec`: a file descriptor open in the caller (5) did not reach the program (it saw 0, 1, 2, 3 and 10, not 5), a variable of
the caller (`FOO`) was cleared, and the working folder became the home folder. Without the rule, `pkexec` waited for an authentication
(stopped after 20 s). The way through PackageKit (which the App Center uses for a `.deb`) was not tried: `pkcon` is not on the VM.

The VM was returned to its clean snapshot after the run.
