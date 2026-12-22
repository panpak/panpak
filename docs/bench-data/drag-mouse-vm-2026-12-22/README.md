# Drag and drop with the mouse on a VM (2026-12-21 23:50 to 2026-12-22 00:56 CET)

Code: commit 5654dc12 (branch portal/drag-and-drop), built with `./build.sh --no-install`, clean tree: panpak
c24861cf077b1b8974d9b9eb7d82dc0bf18a38b5143350ca97d0a6fe00297191, panpak-stub
9293ec6a03815b5e776c54c09aa9f33d7c6fcb14a63f6d8904a4d88a6cfb0064. Installed on the VM with `install-runtime` as runtime 2; the stub that
ran was checked in /proc (`runtimes/2/panpak-stub` 9293ec6a, `links.txt` section 0).

Machine: a VM, Fedora Linux 45.20261119.1 Silverblue (kernel 7.3.4), xdg-desktop-portal 1.22.1, GVfs 1.62.0, flatpak 1.18.4 (package
1.19.0^really1.18.4), reverted to its clean snapshot before and after. n = 1 per case.

Receiver: Chromium 156 of Debian 13 in a Panpak package (package sha256 0e516724..., with `inner_sandbox` and the download folder), on a
page served on 127.0.0.1 with a drop zone that walks folders and reads files, and that also reads files pasted on it. Senders: GNOME Files,
Loupe 51 (Flatpak, `filesystems=host`), Brave (Flatpak, `xdg-download`). The page and the scripts are not kept in the repository.

Shares: an sftp share of the VM itself (`localhost`), and an sftp share of a container on the VM (docker.io/library/alpine:3.21, digest
sha256:2d8a11041a92082ba21e364dec73559ce44f1de69b60fa68315f6d3774e59117, openssh 9.9_p2, an account `remote`) reached by the name
`sftpbox.local` on port 2222, published for the VM's address with `avahi-publish`. The rule does not know that name as one of this machine
(a name that only the network knows, THREAT-MODEL.md KL-7), so the share is judged as one of another machine, which is what the measure
needs.

The names and texts of the test files were Italian; in this folder they are given in English (`condivisa` is `shared`, `remoto` is
`remote`, `.segreto.txt` is `.secret.txt`, and the texts of the files are translated). The user name is replaced by `<user>`.

## By script, no mouse (`links.txt`)

- 1, 2: a probe Panpak app without permissions and the Flatpak app GNOME Decibels take the folder `shared` of the container share through
  `RetrieveFiles`, from a script that plays a GTK 4 sender. Both get the same document. Both make links in it to `/home/remote/.secret.txt`,
  to `../.secret.txt` and to `/home/remote/.ssh`: `ln` answers "Input/output error", but the link is made on the server. Both read the hidden
  file through the links; the Flatpak app also reads through the links that the Panpak app made. The same for both.
- 3: a file and a folder of the share of this machine (`localhost`): refused, with the approved text; the root of the container share:
  refused as holding far more than one task needs.

## With the mouse, by the maintainer (what the page showed)

1. A file of the home, a folder: given.
2. A file on a real USB drive (exFAT, under `/run/media/<user>/`): given, 55 bytes; the document has the drive's path as its origin, read
   and write.
3. The container share: a file given; the folder `shared` given with all it holds, the links of the script included: the page read
   `.secret.txt` and `.ssh/authorized_keys` of the remote account. Known limit KL-7, the same for a Flatpak app (above). The root of the share
   was not tried: the path bar of Files does not start a drag.
4. A file of the share of this machine: nothing on the page, and one notification (seen on the session bus) with the title
   `DROP_REFUSED_TITLE` and the text `DROP_HERE` of `panpak-core/src/messages.rs`, in the Italian of `po/it.po`, with the place
   `/run/user/1000/gvfs/sftp:host=localhost/var/home/<user>/...`.
5. Loupe (Flatpak) to Chromium, an image: given, 105906 bytes. The portal gave the real path, since Loupe reaches the file with its own
   permissions; the document of Chromium is read and write.
6. The downloads of Brave (Flatpak) to Chromium, a file in the download folder: given, 65 bytes, as its real path.
7. A file copied in Files and pasted on the page: given, 55 bytes.
8. The trash: nothing, and no notification: Files offers only `trash://` addresses and no transfer of the portal, so the runtime sees no
   drag.
9. Recent: a file given (Files sends the file, not `recent://`).
10. The results of a search: a file given.

At every drop on Chromium GNOME Shell showed its own notice that the window is ready; it did not pass on the session bus, so it is not
Panpak's (not compared with another browser).

Not tried: a hidden file and the home folder with the mouse (the private-bus lab covers them, `tests/privbus.py` G), Dolphin, X11, a
Flatpak app that has the file only through the portal as the sender.
