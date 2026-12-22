# An X11 app in the isolated view reads the clipboard of Wayland apps (2026-12-19)

What THREAT-MODEL.md §3 and KL-1 cite. Fedora Linux 45.20261119.1 (Silverblue), kernel 7.3.4-300.fc45, GNOME on Wayland with Xwayland.
Build: a local prototype of the parity model (commit ac172fd, never published); its X11 reaches the display by the path socket
`/tmp/.X11-unix/X0` with the Landlock scope of abstract sockets on, as the parity PR does.

Method: the maintainer, logged in on the VM, typed `PANPAK-APPUNTI-PROVA` in Text Editor (a Wayland app), copied it (Ctrl+C), selected it
(the primary selection), and kept Text Editor in front. `clip.py`, packed as a small AppImage (`AppRun` here) and converted with
`panpak convert`, ran in the isolated view with `x11 = true` and an unmapped window, so never in front, and asked the owner of CLIPBOARD
and PRIMARY for their text every 4 s for 24 s: first with the cookie of the session, then with an untrusted cookie made with
`xauth generate ... untrusted`.

`clip.py` here has the license line in addition to the file that ran.

Result (`clipboard-test.txt`; the user name and the work folder are replaced on the same line): with both cookies, both selections read
the text at every try; the owner is the selection bridge of Mutter. So an X11 app reads what is copied in any app, Wayland apps too, at any
time, and the untrusted cookie does not stop it. Not measured: other compositors (KDE is planned before the beta), xwayland-satellite.
