# Who may run the sandbox helper: an ACL of its folder, and the other ways (2026-12-15)

Decision 0010, "Who may run it". The question: can the person start a Chromium app with its own sandbox right after the permission is
given, with no new login, while every other account of the machine stays unable to run the sandbox helper?

- Machine: the Ubuntu 26.04.1 test VM (kernel 7.0.0-44-generic, polkitd 127, packagekit 1.3.4, `kernel.yama.ptrace_scope` 1,
  `fs.protected_hardlinks` 1), from its clean snapshot, with the graphical session of the autologin. One run, 07:44 to 07:47.
- Programs: the sandbox helper built from the code pull request (sha256 `a3c74a5592ab2f73e787454b27fff32a52f4cdf463beb84ac23907b1f6e18958`,
  from the list of the build, not printed by the run) and its profile file (sha256 `153728287b3c434caa8c9da72100e474cf6d3329870d48d1eb75e7dfa4af5db9`,
  printed in `R2.txt` and `R3.txt`), the two files that `tools/mkdebs.sh` put in the test packages (`vm-sha.txt`: the hashes of the files
  copied to the VM, the packages included); the runtime of the same build with
  the use of the sandbox helper (stub sha256 `5cf6b9d83980383cbb15212a4ffe143b6df697d672b584b40bf9345350ca6b0b`, checked on the running
  stubs); and Brave packed with `inner_sandbox = "chromium"` from `brave-browser_1.101.63_amd64.deb` (the name of the source is not printed by
  the run; Brave reports `Chrome/159.0.8154.59`).
- "Old session": a process started by the systemd user manager of the autologin (`systemd-run --user`). Its groups are those of the login
  at boot, the same as `gnome-shell`'s (P0 in `A.txt`), so a program started there sees what a browser started from the desktop sees.
- `A.txt`: one ssh login opened before any change of groups (P0 to P4). `B.txt`: a new login (P5). The user name is replaced with `user`
  (no host name is in them); the progress lines of `apt` and the lines of `debconf` are removed, and so are the kernel log lines at the
  end of `B.txt`.
- `tools/`: the script run on the VM (`vmtest.sh`; here it and `ptr.py` have one more line, the license, so their hashes differ from `vm-sha.txt`), the build of the test packages (`mkdebs.sh`), and the test programs of the ways that
  were not chosen (`sgcheck.c`, `ptr.py`, `pkprobe`, the polkit action and rule). None of them is code of Panpak.

## Results

| Way | With no new login | Another account | An update with `dpkg` | Removal |
|---|---|---|---|---|
| ACL `u:user:--x` on `/usr/libexec/panpak/` (mode 0750; the file 0755) | Brave "You are adequately sandboxed", video playing, own sandbox on after 1661 ms; after two updates, 436 ms | running it, listing the folder and a hard link: refused | 1 to 2 (file replaced): the folder keeps 0750 and the entry; 2 to 3 (the package ships the folder 0755): the same; a reinstall: the same. An entry on the file is lost at the update | the next start is refused |
| Group `panpak`, the member added by the package from `SUDO_USER` | no: `SUDO_USER=user` under `sudo apt`, the member is added, but the old session has no group: the sandbox helper is refused and Brave stops with `PANPAK-E2009`; `newgrp` and `sg` are not installed | (not tried) | (not tried) | a new login that has the group keeps it after `gpasswd -d` |
| `pkexec --user <self>` with a polkit rule `subject.isInGroup("panpak")` | yes, as a mechanism (Brave not tried); the program runs with the group | "Not authorized" (run with `sudo -u`, so with no session: `allow_any` is `no`, so this does not show the rule refusing) | (not tried) | the next start did not return within 20 s (stopped by `timeout`), as when `pkexec` waits for an authentication |
| A setgid program (root:panpak 2755) that reads the group from the user database and then drops it | yes, as a mechanism (Brave not tried) | refused; under `PTRACE_TRACEME` the setgid bit does not apply and it refuses; `PTRACE_ATTACH` fails with `EPERM` | (not tried) | the next start is refused |

`pkexec`: a file descriptor open in the caller (5) did not reach the program (it saw 0, 1, 2, 3 and 10, not 5), a variable of
the caller (`FOO`) was cleared, and the working folder became the home folder. Without the rule, `pkexec` did not return within 20 s
(stopped by `timeout`). The way through PackageKit (which the App Center uses for a `.deb`) was not tried: `pkcon` is not on the VM.

The VM was returned to its clean snapshot after the run.

## Rounds 2 and 3: a descriptor passed to another account, and the entry on the file

After the review of the text: with the entry on the folder alone, can a descriptor of the file get past it? Same VM from its clean
snapshot, runs at 08:06:34 to 08:07:06 and 08:08:51 to 08:09:05, `/usr` on ext4. Programs of the next build of the code pull requests: sandbox helper sha256
`825970f611cf0f053e5987d5e83b17017110651404396718ec4b5371f5a9c154`, profile file as above, stub sha256
`ab6ff914ffc783e6cb10ca3b62c9a656b77bd9619c35cfab331a336efa0e942d` (checked on the running stubs); in R1 to R3 the sandbox helper is the one of
package 1 (above). `R2.txt` (`tools/vmtest2.sh`) and `R3.txt` (`tools/vmtest3.sh`, the third round); `tools/fdpass.py` opens the file with
`O_PATH` in the account `user`, passes the descriptor over a unix socket to the account `other`, which runs it with `execveat(fd, "",
AT_EMPTY_PATH)`, or keeps it while the entry is removed; `tools/install-helper-acl.sh` and `tools/uninstall-helper-acl.sh` are the scripts
of the manual test in their form of round 3 (in R5 the install script made the form of R1).

| Form | `other` directly | A descriptor passed to `other` | A descriptor kept while the entry is removed |
|---|---|---|---|
| R1: folder 0750 with the entry, file 0755 | refused | runs (`bubblewrap 0.11.1`) | runs |
| R2: the same entry on the file too, file 0750 | refused | `execveat`: Permission denied | Permission denied (the entry removed from both) |
| R4: an update to package 4 (the file replaced, mode 0750; the `postinst` copies the ACL of the folder to the file) | refused | Permission denied | (not tried) |
| Round 3: the install script with the folder 0700 and the file 0750, the entry on both | refused | Permission denied | (not tried) |
| Round 4: the form of the specification, folder and file 0700, the entry on both (mask `--x`) | refused | Permission denied, also to an account whose group is root | (not tried) |

R3: with the folder created with mode 0700 the entry leaves the mask at `--x` and `group::---`, and an account whose group is root could not
list the folder. Brave from the old session: R5 (form R1, made by the install script from nothing) own sandbox on after 1703 ms; round 3 (the form
with the entry on both) on after 2299 ms, video playing. In both the line of `chrome://sandbox` is cut by the script at 300 characters,
after "You are adeq" (the whole sentence is in `A.txt`, round 1). Round 4 (`R4.txt`, 08:31:55 to 08:32:11, `tools/vmtest4.sh` with
`tools/install-helper-acl-0700.sh`): "You are adequately sandboxed.", own sandbox on after 2062 ms, video playing. The removal script left
neither the folder nor the profile file.

