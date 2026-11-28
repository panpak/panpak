# Questions that Panpak asks, with and without `zenity` or `kdialog`

Panpak asks a question in six places. Each one is a window with two buttons. A seventh message is not a question: the notification that an app did not start (below).

| Question | When | Buttons |
|---|---|---|
| "{app} doesn't start" | an updated version failed to start twice and an earlier version worked | Go back to {old} / Try again |
| Remove {app} | the menu action "Uninstall" | Remove / Cancel |
| {app} is in protected mode: update | the author reported a serious problem; the update asks for new permissions | Update / Not now |
| Turn the internet back on for {app} | the menu action of protected mode | Turn on / Not now |
| Update {app} | the update asks for new permissions | Update / Not now |
| {app} is no longer known to the desktop | the start finds the menu entry of the app gone, written with `Hidden=true` (a menu editor did it) or its launcher gone; asked once for each app (docs/DESKTOP-INTEGRATION.md, section 4b) | Hide it from the menu / Put it back |

The last question differs from the others in one rule: its second button, and a window that is closed, put the entry back (as before the menu editor), but a window tool that fails (it cannot start, it is killed) is no answer and nothing is written, and without a display that can be reached (`WAYLAND_DISPLAY`, `DISPLAY` naming a socket that is there) no window tool is used at all: the question goes to the notification service, and with no session bus nothing is asked.

## With `zenity` or `kdialog`

The window of the tool that the desktop uses (`kdialog` on KDE, else `zenity`). Panpak looks for the tool only in `/usr/bin`, `/bin` and `/run/current-system/sw/bin`.

## An app that did not start (a notification, with or without those tools)

Every time an app fails to start (it closes at once with an error code, it crashes, or the system stops it, within 20 seconds), a notification says so: "{app} didn't start", and the reason in one sentence: "The app closed right after starting (error code N).", "The app crashed while starting." or "The app was stopped by the system." The reason is Panpak's own words; it is never taken from what the app printed. When Panpak itself stops the start before the app runs (the signature does not verify, a requirement of the app about the system is not met, a permission is refused, the files of the app are missing from the store), the same notification shows the first line of the error that Panpak gives in a terminal (`PANPAK-Exxxx: ...`, without the paths of your folders), with no button, and the start is not counted as a failed start of that version. This is for a plain start: a start with the flag `--panpak-open` (a file given to the stub) or another flag of the stub that starts with `--panpak-` does not get it (the error text could hold the name of your file). A file that you open by double click is a plain argument and does not change this. What fails inside the sandbox, after it is made (the kernel does not have Landlock, a filter is refused), is **not** told with its own reason: you get the general notification "closed right after starting (error code 1)", and the real reason (for example `PANPAK-E3001: ...`, what Panpak wrote to its standard error) is in the log behind the button **Show details**. It is counted as a failed start. This is a known limit (to improve: the inner part cannot tell the outer one yet). The notification is shown as a banner and does not stay in the list of notifications (a `transient` notification), so that when the second failure in a row brings the question "{app} doesn't start" there are not two. Every failed start has its own notification: Panpak does not try to replace one with another (GNOME Shell 51 does not allow that between two processes). The question has the same reason in front of its sentence.

The last part of what the app wrote to its standard error is kept in the file `last-start.log` of the app (in the store, readable by you only, 16 KiB at most, emptied at each start, removed with the app), and the notification has the button **Show details** that opens it (when the app wrote something: with nothing in the log there is no button). The log begins with a line of Panpak's, then the text of the app. The log can hold personal data: do not send it anywhere without reading it. When you start the app from a terminal nothing is captured and there is no "didn't start" notification: the reason is written in the terminal. The question "{app} doesn't start" is the exception: after two failures in a row of a version that has an earlier version that worked, it is shown also when the app was started from a terminal (it was so before this notification existed; a known defect, to be dealt with in step 14, the programs of the terminal). With no notification service nothing is shown, and the log stays.

The button **Show details** opens the log with `xdg-open`, that is, with the program that your desktop uses for that file. Known limit: on GNOME 51 the type of the file came from its name (`.log`) for text, HTML, PDF and binary content (measured on 2026-11-26: `xdg-open` calls `gio open`, seen with a stand-in `gio`; `gio info` gives `text/x-log` for each of them), but on a desktop where `xdg-open` looks at the content, an app can write text that makes its log open in another program, for example the browser or a PDF viewer. The first line of the file is always Panpak's own, but it does not decide the type on such a desktop.

## After "Go back" (with or without those tools)

After **Go back** a notification, titled with the name of the app, says that the app is back to the version ("{app} is back to version {old}. Your documents stay as they are.") or that it could not go back and why ("{app} could not go back to version {old}: {reason}"). After **Try again** nothing is said: the app starts again, and that is the answer.

## Without them (Fedora Silverblue, for example)

The question is a notification with the same two buttons: of the notification service of the desktop (`org.freedesktop.Notifications`, which also takes a question that starts from the menu of GNOME) and, if there is none or it shows no buttons, of the notification portal (only for a process that the desktop started as an app; otherwise it would refuse in silence, and nothing is asked). A click on the text of the notification is not an answer and does not start anything: the notification of the service stays. The portal can still refuse in silence from an app scope, when the shell does not know the desktop entry of that app (`InvalidApp` in its journal): nothing is shown, the question stays pending and the next start asks again. If you dismiss the notification, the question stays unanswered at once and the process does not wait any longer.

- A small process waits for a button for **5 minutes** on the notification service of the desktop and **1 minute** on the portal. Then it withdraws the notification, so that no button stays on the screen that would do nothing.
- "Uninstall" moves the process out of the scope of the app before it asks, so that the document portal does not take it for the app. The portal would then refuse the question in silence, so it is not used for "Uninstall": with no notification service nothing is asked, nothing is removed, and the command (`panpak remove <id>`) is told.
- "Uninstall": with no answer nothing is removed, and the question is not kept. Use the menu action again, or run `panpak remove <id>`.
- "{app} doesn't start": the question stays **pending** until a button answers it. At the next start of the app it is asked again, and one line with the command (`panpak rollback <id>`)
  appears on the standard error of the start. The pending question is dropped when it is not the case any more (the version was proven, or you went back by command).
- "{app} is no longer known to the desktop": with no answer nothing is written, and the question is not asked again for that break (the mark `identity-told` stays until the entry is right again); `panpak doctor` says what is wrong and `panpak doctor --fix` or `panpak hide <id>` is the answer in a terminal.
- Protected mode and the update with new permissions: nothing changes without an answer; the next notice asks again. The button "Update now" answers only when the press comes from the notification service of the desktop: a signal that another program of the session sends is ignored.
- Known limit (postponed until after the beta): if a question is not answered, its notification stays in the list of notifications of the desktop, and the question comes back at the next start of the app. Another start while the question still waits does not show the notification again: the desktop (GNOME Shell 51, measured on 2026-11-26) accepts a new `replaces_id` only from the process that made the notification, as long as that process is alive. To find a question that you did not see, open the list of notifications, or start the app again after the wait (5 minutes on the service, 1 minute on the portal).
- With no tool, no notification service, no portal and no session bus: nothing is asked. The commands in the text of the messages (`panpak rollback`, `panpak update`, `panpak allow-internet`,
  `panpak remove`) do the same in a terminal.

Nothing about a question leaves the computer.
