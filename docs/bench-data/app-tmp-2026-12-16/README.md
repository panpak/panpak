# The copies of one app share /tmp in the view: LibreOffice, a second start and a document (2026-12-15 and 2026-12-16)

Question: in the isolated view, does a second start of LibreOffice reach the copy that runs (its single-instance pipe is in `/tmp`), and
does a document given to a later start open in that copy? Cited by CHANGELOG.md and by PANPAK-FORMAT.md §9.4 (`/tmp` is shared by the
copies of one app).

## Builds
- **Before: 6ee612b** (`/tmp` a tmpfs of each copy). panpak `06819941...`, panpak-stub `42499243...`. `before-6ee612b.txt`: the
  system part and the LibreOffice part of the output of a longer measure; its other parts are not in this folder.
- **After: 2c0cd05** (branch of this change before a rebase over later commits of the branch below it, which changed no file of
  `panpak-stub`: `git diff 2c0cd05 383302f -- panpak-stub` is empty). panpak `66a9bccb...`, panpak-stub `67e464c8...`; the stub that
  ran was checked in the isolated home (`runtime stubs of ...: 67e464c8e06c5fc6`). `after-2c0cd05.txt`.

## System
Fedora 45 KDE, a test VM reverted to its clean snapshot before and after each run. Kernel `7.2.15-300.fc45`, Landlock ABI 10, Plasma
6.8.2 (Wayland session), libreoffice-core 26.8.2.2-2. The app: LibreOffice of the system in a package (`exec /usr/bin/libreoffice "$@"`,
no permission: "Full isolation"), installed in an isolated home and started from its launcher with the environment of `plasmashell`
(`HOME` and `PATH` replaced). The document: `Documenti/m4-letter.txt` of that home, outside the folders the app is given
(`Documenti` is the documents folder of the Italian session of the VM). n = 1.

## Results
| | Before (6ee612b) | After (2c0cd05) |
|---|---|---|
| `/tmp` of the first copy | a tmpfs of its own, with the pipe `OSL_PIPE_1000_SingleOfficeIPC_<hash>` | `/dev/shm/panpak-1000-tmp/<id>` (mode `0700`, as the folder above), with the pipe |
| A second start (`--writer`) 30 s after the first | still running after 40 s, **two `soffice.bin`** | **ended after 2010 ms**, exit 0, **one `soffice.bin`** |
| A third start with the document | a **third `soffice.bin`** with the path of the document portal | **ended after 1005 ms**, exit 0, **one `soffice.bin`**, which holds a descriptor on the document (a path of the document portal; the kernel shows it with "(deleted)", not looked into) |
| After the last copy ended (TERM to the process groups started by the script) | - | the folder of the app in `/dev/shm/panpak-1000-tmp` is empty |

## Not seen or not measured
The windows (screenshots failed on this VM, and a KWin script that should list them printed nothing): that the document opens in the
first copy rests on its descriptor, not on a window. Saving that document; other single-instance programs; Ubuntu.

## Files
`before-6ee612b.txt`, `after-2c0cd05.txt`, `scripts/kde-apptmp.sh` (with the functions of
`../noview-converted-2026-12-15/scripts/common.sh`). In these copies the name of the user is replaced by `user`; the lines of `ls`,
`rpm`, of the shell and of Panpak's own summary, printed in the language of the VM, are given in English, and so is the name of the test
document; the script got the license header and this folder's name. Sums as they ran: `kde-apptmp.sh` `16238918...`, `common.sh` `5e8a4970...`
(the copy in the other folder differs only in its header and in names given in English).
