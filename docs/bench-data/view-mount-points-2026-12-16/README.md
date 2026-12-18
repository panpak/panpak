# Mount points of the view inside the private home (2026-12-16)

The measure behind THREAT-MODEL.md, "Mount points of the view". Commit measured: `dea264a` (main before the fix). The scripts that put the links in
place are not published; this file gives the systems, what was asked and what was seen.

Before the fix the view made the mount points of the home (the environment of the user, the grants, the store when it is in the home, the cache)
inside the private home of the app, and the source of `/var/tmp` was a folder inside the cache of the app. The app, and a running copy of it, can
change both.

## Systems

| | Ubuntu 24.04 (a VM) | Fedora 45 KDE (a VM) | the maintainer's computer |
|---|---|---|---|
| kernel | 7.0.0-44-generic | 7.2.15-300.fc45.x86_64 | 7.0.0-44-generic |
| Landlock ABI | 8 | 10 | 8 |
| bubblewrap | 0.9.0 (0.9.0-1ubuntu0.3) | 0.13.1 (0.13.1-1.fc45) | 0.11.1 (0.11.1-1ubuntu0.3) |

## What was seen

1. **A link left by the app at the place of a mount point of its home.** With bubblewrap 0.9.0 the link was followed at the next start: an empty
   read-only file was made at its target, outside the private home. With bubblewrap 0.13.1 it was refused ("Can't mount on symlink destination")
   and the app did not start.
2. **The source of `/var/tmp` swapped with a link by a running copy of the same app while other copies started.** Of the starts that were not
   refused, some mounted the folder the link led to at `/var/tmp`:

   | | starts in each of 4 rounds | starts that showed the other folder |
   |---|---|---|
   | Ubuntu 24.04, bubblewrap 0.9.0 | 40, 20, 20, 20 | 2, 3, 2, 3 |
   | Fedora 45, bubblewrap 0.13.1, a link to a path of the host | 40, 20, 20, 20 | 13, 7, 8, 6 |
   | Fedora 45, bubblewrap 0.13.1, a link to a path of the old root of the view | 40, 20, 20, 20 | 0, 0, 0, 0 |

   The other starts were refused (`PANPAK-E3000`, or bubblewrap did not find its source).

3. **The regression check** (`regression-check.txt`), on the maintainer's computer: the check of the unit tests, a link at the place of a mount of the
   home that leads to a folder of the test, fails on `dea264a` (a file is made in that folder) and passes with the fix.

Both VMs were reverted to their snapshots after the runs.

## The socket of the resolver (`resolver/`)

A separate run of `tests/view.py` on the maintainer's computer: with the binaries of `ceed89e` (before an app without network lost the folder of
systemd-resolved) the base case fails because the socket of the resolver is in its view; with the binaries of `429b117` all view tests pass. The
README of that folder gives the commits, the commands and the hashes.
