# Raw data of decision record 0010 (apps with Chromium keep their own sandbox in the view)

The files that `docs/decisions/0010-chromium-keeps-its-own-sandbox-in-the-view.md` cites, copied from the maintainer's results folder. Each file keeps
its lines: the user name, the host name of the test VM and the private work folders are replaced on the same line (`/home/user`, `test-vm`,
`<results>`), so that the line numbers the record cites hold. The files that these files name but the record does not cite are not copied. Times are
CET. Builds dd43c93 and 9080f9d are test builds of the branch `e-h-filter`, never published; ee8efe4 and 6c0ac32 are builds of local branches of
2026-12-01. The build of each folder, as its README names it: `h1h2-20261127/` and `h3h7-20261127/` dd43c93; `vm-27-11/` and `s1-1-12/` 9080f9d;
`vm-a-gpu-28-11/` 9080f9d and dd43c93 (its README says which for each part); `ubuntu-1-12/` ee8efe4; `vm-27-11-b/` not recorded (its README names the hashes of
the binaries of a pull request for one part, not a commit).

| Folder | What | Date | Machine |
|---|---|---|---|
| `h1h2-20261127/` | H1 (Brave, Zulip start with their sandbox in the view) and H2 (the system calls of Brave, 10 pages): `README.md`, the `strace` of Brave (`out/h2-brave/strace.log`) and the shapes seen (`forms-seen.tsv`) | 2026-11-27 | VM A, Fedora Silverblue 45 |
| `h3h7-20261127/` | H3 to H7: the network of the app's own namespace (H4), `/proc/<child>/mem` (H5), OOM scores, the Flatpak comparison on VM B | 2026-11-27 | VM A and VM B |
| `vm-27-11/` | S2: `oom_score_adj` with and without Landlock `Truncate` | 2026-11-27 | VM A |
| `vm-27-11-b/` | H7 three series (first window, new tab, memory) and S5 (Panpak's part of the cost of the sandbox): `README.md`, `three-series.txt` | 2026-11-27 | VM A |
| `vm-a-gpu-28-11/` | G: Brave with the GPU (virgl) in native, Flatpak and Panpak; OOM with the GPU on | 2026-11-28 | VM A |
| `s1-1-12/` | S1: the sockets of Chromium in its own network namespaces and in the view | 2026-12-01 | VM A |
| `ubuntu-1-12/` | Ubuntu 26.04: the namespaces of Flatpak's Chromium (test 1), b0 and its security test (afternoon, afternoon 2 and 3, `vm-pm2/sec-log.txt`), R0 (`vm-pm3/r0-out.txt`) | 2026-12-01 | the Ubuntu test VM, Ubuntu 26.04.1, kernel 7.0.0-44-generic |
| `sandbox-helper-2026-12-10/` | The sandbox helper on Ubuntu 24.04 and 26.04: the new mount API under a private bubblewrap, the `deny mount` defect of parser 4.0.1, Chrome through the sandbox helper (F1 to F11), a tracer before its filter and the ptrace rules of its profiles; prototype 1783526 and 8191a38 of a local branch, never published (its README) | 2026-12-09 and 10 | the Ubuntu 24.04 and 26.04 test VMs |
| `sandbox-helper-acl-2026-12-15/` | Who may run the sandbox helper: an ACL of its folder (no new login, another account refused, `dpkg` updates), the group with `SUDO_USER`, `pkexec` with a polkit rule, a setgid program; the sandbox helper and the runtime of the code pull requests (its README gives the hashes) | 2026-12-15 | the Ubuntu 26.04 test VM |
