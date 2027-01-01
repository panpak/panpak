// SPDX-License-Identifier: MIT OR Apache-2.0
//! The messages that a person reads in a window or a notification: `panpak remove` (the menu action "Uninstall") and protected mode. The ids are the English sentences; a catalog
//! `po/<language>.po` translates them (see `i18n`). A message with a `{name}` takes the value with `i18n::fill`.

pub const REMOVE_ASK: &str = "Remove {name}?";
pub const REMOVE_WHAT: &str = "The app and its launcher are removed.";
pub const REMOVE_KEPT: &str =
    "Your settings and data are kept ({size}). If you install the app again, they are still there.";
pub const REMOVE_NO_DATA: &str = "It has no settings or data.";
/// The title of that window and its button.
pub const REMOVE_OK_LABEL: &str = "Remove {name}";
pub const REMOVE_CANCEL_LABEL: &str = "Cancel";
pub const REMOVED_TITLE: &str = "Panpak: app removed";
pub const REMOVED: &str = "{name} was removed.";
pub const REMOVED_KEPT: &str = "{name} was removed. Your settings and data are kept.";
pub const NOT_REMOVED_TITLE: &str = "Panpak: the app was not removed";
pub const NOTHING_REMOVED_TITLE: &str = "Panpak: nothing was removed";
pub const NO_DIALOG_TOOL: &str = "There is no dialog tool (zenity or kdialog) to ask you. To remove {name}, run in a terminal: {command}";
pub const IS_OPEN: &str = "{name} is open. Close it and try again.";
pub const CANNOT_TAKE_BACK: &str = "Panpak could not take back the files that {name} was given ({why}). Nothing was removed; try again.";

// A drag that the runtime refuses (docs/FILE-CHOOSER.md 11): the destination is checked, never a link, which the sender has already followed.
pub const DROP_REFUSED_TITLE: &str = "Panpak blocked the files";
pub const DROP_SYSTEM: &str = "{name} cannot receive {place}: it is part of the system.";
pub const DROP_HIDDEN: &str =
    "{name} cannot receive {place}: it is hidden or inside a hidden folder, where settings and keys are often kept.";
pub const DROP_PROGRAM_DATA: &str =
    "{name} cannot receive {place}: programs keep their settings and data there.";
pub const DROP_PATH: &str =
    "{name} cannot receive {place}: it is in a folder of programs that your system runs.";
pub const DROP_HOME: &str =
    "{name} cannot receive your whole home folder, or a folder that contains it.";
pub const DROP_MAIN: &str =
    "{name} cannot receive your whole {folder} folder. Drag or paste only the files or folders it needs, or give it the folder from the app with Open or Choose Folder.";
pub const DROP_WIDE: &str =
    "{name} cannot receive all of {place}: it holds far more than one task needs. Drag or paste only the files or folders it needs.";
pub const DROP_HOLDS: &str = "{name} cannot receive all of {place}: it holds {inner}. Drag or paste only the files or folders it needs, or give it the folder from the app with Open or Choose Folder.";
pub const DROP_HERE: &str = "{name} cannot receive {place}: it is on a network share of this same computer. Drag or paste it from its own folder instead.";
pub const DROP_LINK: &str =
    "{name} cannot receive {place}: it was replaced by a link while it was being passed, and the link could lead to another file.";
pub const DROP_DOC_OLD: &str =
    "{name} cannot receive {place}: it was shared through the document portal, and this version of the portal does not say which real file it is.";
pub const DROP_NOT_RECEIVED: &str = "{name} did not receive the files: {reason}.";
pub const DROP_WHY_HOME: &str = "Panpak cannot find your home folder";
pub const DROP_WHY_USER: &str = "Panpak cannot find your user name";
pub const DROP_WHY_SESSION: &str = "Panpak cannot find the folder of your session";
pub const DROP_WHY_TOO_MANY: &str = "there are more than 4096 of them";
pub const DROP_WHY_NO_FOLDERS: &str = "the document portal of this system cannot pass folders";
pub const DROP_WHY_GONE: &str = "the file no longer exists";
pub const DROP_WHY_PORTAL: &str = "the document portal did not answer";
pub const DROP_WHY_OPEN: &str = "Panpak cannot open one of the files";
pub const DROP_WHY_MOVED: &str = "one of the files was moved while it was being passed";

// Protected mode (an installed version below the floor of its author): see PANPAK-FORMAT.md 3.1.10.
pub const PROTECTED_TITLE: &str = "{name} is running in protected mode";
pub const PROTECTED_BODY: &str = "The author of {name} reported a serious problem in this version. Until you update, it runs without internet.";
pub const PROTECTED_LINE: &str = "{name} is in protected mode: no internet.";
pub const PROTECTED_LINE_NET: &str =
    "{name} is in protected mode: you turned the internet back on.";
// An app that runs without isolation (a converted package without the isolated view, PANPAK-FORMAT.md 7.9, or a permission of the level Very high risk) can
// reach other programs of the computer: protected mode still takes the network and the direct start of written programs away from the app itself, but no text says that the
// internet or the files are out of its reach (THREAT-MODEL.md KL-4, "Protected mode"). An app that does not start on this system: only what the author said.
pub const PROTECTED_REPORTED: &str =
    "The author of {name} reported a serious problem in this version.";
pub const PROTECTED_NOT_ISOLATED_NOTE: &str = "{name} runs without isolation, so protected mode cannot keep the problem away from your files or from the internet.";
pub const PROTECTED_LIST_NOT_ISOLATED: &str = "protected mode: it runs without isolation";
/// For an app in the isolated view whose permissions reach programs on this computer that can reach the internet (`protected::Reach::Partial`).
pub const PROTECTED_PARTIAL_NOTE: &str = "{name} can reach other programs on this computer that can reach the internet, so protected mode cannot keep the problem away from the internet.";
pub const PROTECTED_LIST_REPORTED: &str = "protected mode until updated";
pub const PROTECTED_WAITS: &str =
    "Panpak will download the fixed version as soon as it can, and the mode will end by itself.";
pub const LINKS_BLOCKED: &str = "{name} is in protected mode: links do not open until you update.";
/// An app asked to open more addresses than `FEW` in `opener.rs`: the title and the text of a notification.
pub const MANY_PAGES: &str = "{name} is opening too many pages";
pub const MANY_PAGES_BLOCKED: &str = "Panpak blocked some of them.";
// The record of the environment of the start script was refused for this version (PANPAK-FORMAT.md 7.5): the app starts through its script, as before.
pub const FAST_START_OFF: &str =
    "Fast start is not available for this app: it starts the normal way.";
// The line of `panpak inspect` that says it; {why} is the sentence above.
pub const INSPECT_START_LINE: &str = "start: {why}";
// The lines of `panpak doctor --fix` when it forgets that record, or cannot remove its file.
pub const FAST_START_FORGOTTEN: &str =
    "{name}: the record of the start script is forgotten; the next start tries again";
pub const FAST_START_NOT_FORGOTTEN: &str =
    "{name}: the record of the start script ({path}) could not be removed: {why}";
// The line of `panpak doctor --fix` when it takes away the compiled Python files of the installed versions (PANPAK-FORMAT.md §7.6); the next start makes them again.
pub const PYC_FORGOTTEN: &str =
    "folders of compiled Python files taken away: {n}; the next start of each app makes them again";
/// `panpak doctor`, without the isolated view: an app whose programs find their loader at the tree's fixed path (PANPAK-FORMAT.md §7.4) does not start.
/// The plain line, and the detail of `doctor --details`.
pub const DOCTOR_LOADER_AT_TREE: &str = "{name} cannot start: it needs Panpak's protection (the isolated view), which does not work here. See the isolated view line above.";
pub const DOCTOR_LOADER_AT_TREE_DETAILS: &str = "{n} of its programs look for their loader in {path}/..., which exists only in the isolated view.";
// The last start of an app ended in two systemd units: the desktop moved the stub and Panpak did not bring it back (PANPAK-FORMAT.md 9.5).
pub const DOCTOR_SCOPE_SPLIT: &str = "{name} works, but at its last start the system registered it as two apps: it may appear twice in the system monitor, and if memory runs low it could be closed abruptly.";
// The advice after it, chosen by the error of systemd that the stub wrote: a hitch of that start only (an error verified to go away when the app is
// opened again), or a reason that stays, or an unknown error.
pub const DOCTOR_SCOPE_SPLIT_REOPEN: &str = "To fix this, close and reopen {name}.";
pub const DOCTOR_SCOPE_SPLIT_LIMIT: &str = "There's nothing you need to do: this is a Panpak limit on this system. If it happens often, please report it.";
// The one line of `doctor --details` under it: {unit} is the unit the part is in now, as systemd names it; {reason} is one of the three below.
pub const DOCTOR_SCOPE_SPLIT_DETAILS: &str = "After the start, part of {name} was moved into another systemd unit ({unit}) and Panpak did not move it back: {reason}. So the memory of that part is counted separately.";
// The reason, chosen by the kind of error that the stub wrote: a unit that is not the app's (Panpak does not try: its name does not carry the id of the
// app that the portal reads, or it is not a scope), an answer of systemd ({error} is systemd's own text, after the name of its error), or anything else.
pub const DOCTOR_SCOPE_SPLIT_WHY_FOREIGN: &str = "that unit does not belong to the app (its name does not carry panpak.{id}, or it is not a scope), and Panpak does not move parts out of units that are not the app's";
pub const DOCTOR_SCOPE_SPLIT_WHY_REFUSED: &str = "systemd did not allow it ({error})";
pub const DOCTOR_SCOPE_SPLIT_WHY_OTHER: &str = "the reason is not known";
// A start refused because the programs of the app need the isolated view (their loader is at /t, PANPAK-FORMAT.md 7.4) and it is not available.
pub const START_NEEDS_VIEW: &str = "{name} does not start on this system: it needs Panpak's protection, which is not available here. To see why: panpak doctor";
pub const START_WINDOW_NEEDS_VIEW: &str =
    "Panpak does not start: this computer does not let it protect apps. To see why: panpak doctor";
// Without the isolated view a package converted from an AppImage starts only without isolation, after the person allowed it (PANPAK-FORMAT.md
// §7.9): the question of the stub on a terminal (four lines, then the line of what Panpak still does, permissions::NO_VIEW_LINE, comes second),
// the line after yes, the refusal after no, and the refusal of a start with no terminal (the text of the notification, under NOT_STARTED_TITLE).
pub const NO_VIEW_ASK: &str = "Panpak: on this system {name} can run only without isolation, like the AppImage it comes from: Panpak's protection is not available here (panpak doctor says why).";
pub const NO_VIEW_ASK_UNSIGNED: &str =
    "Nobody confirms who made this package: it was converted from an AppImage.";
pub const NO_VIEW_ASK_NO: &str = "With \"no\" it does not start.";
pub const NO_VIEW_ASK_PROMPT: &str = "Allow it always, on this system? [y/N]";
pub const NO_VIEW_ALLOWED: &str = "{name}: without isolation while this system lacks Panpak's protection. To undo: panpak deny {id}";
pub const NO_VIEW_REFUSED: &str = "{name} does not start. To allow it: panpak allow {id}. To get Panpak's protection: panpak doctor";
/// A start that waited for a removal (PANPAK-E2004). `name`: or the id, when it is not known any more.
pub const START_REMOVED: &str = "{name} was removed, or its removal is still going on.";
/// A start that waited `sharedtmp::LOCK_WAIT` for the lock of its app and gave up (PANPAK-E2012); the notification has the name of the app in its title
/// and shows the first line of the error, at most 200 characters with the code: the text stays below that, in every language.
pub const START_LOCK_BUSY: &str = "Another copy of the app is holding it, or Panpak is updating, repairing or removing it. Close the windows of the app or wait a few seconds, then try again.";
pub const NO_VIEW_NOT_ASKED: &str = "On this system it can run only without isolation. To allow it, type in a terminal: panpak allow {id}";
// `panpak allow` of a package that is not converted from an AppImage, and `panpak deny`.
pub const NO_VIEW_ALLOW_NOT_CONVERTED: &str = "{name} does not come from an AppImage: it starts only with Panpak's protection, and that cannot be changed.";
/// `panpak allow` for a converted package that does not start without the view either: it keeps a sandbox of its own, or its programs look for
/// their loader under `/t` (PANPAK-FORMAT.md §7.9).
pub const NO_VIEW_ALLOW_NEEDS_VIEW: &str =
    "{name} starts only with Panpak's protection, and that cannot be changed.";
pub const NO_VIEW_DENIED: &str = "{name}: no longer allowed without isolation. At its next start without Panpak's protection it asks again.";
pub const NO_VIEW_NOTHING_TO_DENY: &str =
    "{name} was not allowed to run without isolation: nothing to undo.";
// `doctor`, one line for each package converted from an AppImage on a system without the isolated view.
pub const DOCTOR_NO_VIEW_ALLOWED: &str = "{name}: without isolation on this system (allowed by you on {date}). To undo: panpak deny {id}";
pub const DOCTOR_NO_VIEW_TO_ASK: &str =
    "{name}: without isolation on this system, to be asked at its first start";
// Apps with their own sandbox (`inner_sandbox`, PANPAK-FORMAT.md §9.10): the window when the sandbox of the app does not come on (the cancel button is
// REMOVE_CANCEL_LABEL), the line on the terminal after "Start without protection", the lines of `inspect` and of `doctor`.
pub const OWN_SANDBOX_NOT_ACTIVE: &str =
    "Web page protection for {name} is not active. To turn it on, Panpak needs an update.";
pub const OWN_SANDBOX_START_WITHOUT: &str = "Start without protection";
// The variant of the dialog of the system permission (PANPAK-FORMAT.md §9.10), approved on 2026-12-10, its second sentence on 2026-12-15.
pub const OWN_SANDBOX_PERMISSION_TITLE: &str = "{name} needs a permission to protect its web pages";
pub const OWN_SANDBOX_PERMISSION_TEXT: &str = "{name} protects the web pages it opens with a protection of its own. On Ubuntu, it needs an authorization from the system for your account to work inside Panpak: you will be asked for your password.";
pub const OWN_SANDBOX_PERMISSION_BELOW: &str = "Without it, {name} can start only without that protection: its web pages have Panpak's protection alone. \"Start without protection\" is for this start only.";
pub const OWN_SANDBOX_ALLOW: &str = "Allow";
/// The sandbox helper is not beside the panpak of the store: there is nothing that "Allow" could install, so it is not offered. The words of this one and of `INCOMPLETE_COPY` were approved on 2026-12-27.
pub const INCOMPLETE_COPY_START: &str = "{name} does not start: the installation of Panpak is incomplete. Install Panpak again, then open {name}.";
pub const INCOMPLETE_COPY_WITHOUT: &str = "\"Start without protection\" is for this start only: the web pages of {name} then have Panpak's protection alone.";
/// The same in one breath, for a notification and for `doctor`.
pub const INCOMPLETE_COPY: &str = "The installation of Panpak is incomplete. Install Panpak again.";
pub const OWN_SANDBOX_STARTED_WITHOUT: &str =
    "{name} started without its web page protection, for this start only.";
pub const OWN_SANDBOX_ON: &str = "Web page protection: on";
pub const OWN_SANDBOX_OFF_BY_APP: &str = "Web page protection: off, turned off by the app";
pub const OWN_SANDBOX_OFF_BY_APP_DETAIL: &str =
    "The app turned its own sandbox off: its web pages have only Panpak's protection.";
pub const OWN_SANDBOX_OFF_BY_YOU: &str = "Web page protection: off, turned off by you";
pub const OWN_SANDBOX_OFF_BY_YOU_DETAIL: &str =
    "You started it without its own sandbox. The question comes back at the next start.";
pub const OWN_SANDBOX_PARTLY: &str = "Web page protection: only in part";
pub const OWN_SANDBOX_PARTLY_DETAIL: &str =
    "Some pages of the app have only a part of it, or do not have it.";
pub const OWN_SANDBOX_NOT_ON: &str = "Web page protection: not on";
pub const OWN_SANDBOX_NOT_ON_DETAIL: &str = "Its web pages have only Panpak's protection.";
/// The details for a copy with full access to the computer, which has nothing of Panpak around it.
pub const OWN_SANDBOX_OFF_BY_APP_OUTSIDE: &str = "The app turned its own sandbox off, and it has full access to the computer: its web pages have no protection.";
pub const OWN_SANDBOX_NOT_ON_OUTSIDE: &str =
    "The app has full access to the computer: its web pages have no protection.";
pub const OWN_SANDBOX_NOT_READ: &str =
    "Web page protection: cannot be read for a copy of the app that is open";
pub const OWN_SANDBOX_NO_PERMISSION: &str = "Web page protection: off on this computer";
pub const OWN_SANDBOX_NO_PERMISSION_DETAIL: &str =
    "It needs a system permission: panpak doctor explains how to give it.";
/// `inspect` of an installed app that a conversion of today would give `inner_sandbox`.
pub const OWN_SANDBOX_CONVERTED_BEFORE: &str = "Converted with an earlier Panpak. Convert it again to have web page protection, if the app uses it. Your data stays; permissions that you chose yourself must be given again.";
/// Instead of `OWN_SANDBOX_NOT_ACTIVE`, when its window could not be shown.
pub const OWN_SANDBOX_CLOSED_BY_PANPAK: &str =
    "Panpak closed {name}: it could not turn on web page protection.";
pub const OWN_SANDBOX_CLOSED: &str = "Web page protection: cannot be checked while the app is closed. Open the app and run this command again.";
pub const DOCTOR_OWN_SANDBOX_AVAILABLE: &str =
    "Web page protection for apps that have their own sandbox: available";
pub const DOCTOR_OWN_SANDBOX_NOT_AVAILABLE: &str =
    "Web page protection for apps that have their own sandbox: not available ({cause})";
pub const DOCTOR_OWN_SANDBOX_NO_VIEW: &str = "the isolated view is missing";
pub const DOCTOR_OWN_SANDBOX_NO_USERNS: &str =
    "the system does not allow a user namespace in the view";
// The causes and the lines of `doctor` for the sandbox helper of Ubuntu (PANPAK-FORMAT.md §9.10), approved by the maintainer on 2026-12-15.
pub const DOCTOR_OWN_SANDBOX_HELPER_MISSING: &str = "the sandbox helper is not installed";
pub const DOCTOR_OWN_SANDBOX_HELPER_NOT_LOADED: &str =
    "the profiles of the sandbox helper are not loaded";
pub const DOCTOR_OWN_SANDBOX_HELPER_NOT_ALLOWED: &str =
    "this account cannot use the sandbox helper";
pub const DOCTOR_HELPER_ALLOW: &str = "To allow this account: {command}";
pub const DOCTOR_HELPER_ACCOUNTS: &str = "Sandbox helper, accounts that can use it: {accounts}";
pub const DOCTOR_HELPER_GROUP: &str = "group {name}";
pub const DOCTOR_HELPER_EVERY_ACCOUNT: &str = "every account";
pub const DOCTOR_HELPER_GONE: &str = "account {uid} (no longer exists)";
pub const UPDATE_NOW: &str = "Update now";
pub const PROTECTED_LIST: &str = "protected mode until updated: no internet";
pub const PROTECTED_LIST_NET: &str =
    "protected mode until updated: you turned the internet back on";
pub const PROTECTED_DOCTOR: &str = "{name} ({id}) is in protected mode: the author reported a serious problem in the installed version. It runs without internet. The mode ends when the app is updated.";
pub const PROTECTED_DOCTOR_NET: &str = "{name} ({id}) is in protected mode: the author reported a serious problem in the installed version. You turned the internet back on. The mode ends when the app is updated.";
pub const PROTECTED_DOCTOR_NOT_ISOLATED: &str = "{name} ({id}) is in protected mode: the author reported a serious problem in the installed version. It runs without isolation, so protected mode cannot keep the problem away from your files or from the internet. The mode ends when the app is updated.";
pub const PROTECTED_DOCTOR_REPORTED: &str = "{name} ({id}) is in protected mode: the author reported a serious problem in the installed version. The mode ends when the app is updated.";
pub const ASK_UPDATE: &str = "Update {name} now? [Y/n]";
pub const ASK_UPDATE_NEW: &str = "Update {name} now and accept these permissions? [y/N]";
pub const ASK_INTERNET: &str = "Turn the internet back on for {name}? [y/N]";
pub const ASK_INTERNET_OFF: &str = "Turn the internet off again for {name}? [y/N]";
pub const UPDATE_DIALOG_TITLE: &str = "Update {name}";
pub const UPDATE_DIALOG_OK: &str = "Update";
pub const NOT_NOW: &str = "Not now";
/// The letters after a question of the terminal whose text is in the language of the person; the capital one is what Enter means.
pub const YES_NO: &str = "[y/N]";
/// The answers that are a yes there, small letters, one letter first; `y` and `yes` are always one (`i18n::is_yes`).
pub const YES_WORDS: &str = "y yes";
pub const INTERNET_DIALOG_TITLE: &str = "Turn the internet back on for {name}?";
pub const INTERNET_RISK: &str = "The author of {name} reported a serious problem in this version. With the internet on, the problem can be used against you, for example to send your files out. This applies only to {name}, it ends when you update, and you can cancel it at any time.";
pub const INTERNET_ON_LABEL: &str = "Turn the internet on";
pub const INTERNET_OFF_DIALOG_TITLE: &str = "Turn the internet off again for {name}?";
pub const INTERNET_OFF_LABEL: &str = "Turn the internet off";
pub const INTERNET_ON_DONE: &str = "Close and reopen {name} to use the internet.";
pub const INTERNET_ON_NOW: &str = "The internet is back on for {name}, until you update.";
pub const INTERNET_OFF_DONE: &str = "The internet is off again for {name}.";
pub const INTERNET_NOT_NEEDED: &str =
    "{name} is not in protected mode: there is nothing to turn back on.";
pub const ENDED_TITLE: &str = "{name} is updated";
pub const ENDED_BODY: &str = "The problem is fixed and the internet works again.";
pub const UPDATE_WAITS: &str = "The update of {name} is ready and applies the next time it starts. Close it and open it again.";
pub const UPDATE_FAILED: &str = "{name} was not updated: {why}";
pub const NO_DIALOG_FOR_PERMISSIONS: &str = "The new version of {name} can do more: it needs your yes, but there is no window to ask you. To update, open a terminal and type: panpak update {id}";
pub const NO_DIALOG_FOR_INTERNET: &str = "To turn the internet back on for {name} you must confirm, but there is no window to ask you. Open a terminal and type: panpak allow-internet {id}";
pub const NO_DIALOG_FOR_INTERNET_OFF: &str = "There is no window to ask you. To turn the internet off again for {name}, open a terminal and type: panpak allow-internet --undo {id}";
pub const UPDATES_FROM: &str = "Updates: from {host}, named by the author.";
pub const UPDATES_NONE: &str =
    "This app does not update itself: for a new version, download the file again from the author.";
pub const DOCTOR_SWITCH: &str = "{name}: after switching to another channel you received a version with the same number as the one you had, but with different content. It is not dangerous, but it is an error of the author: tell them.";
pub const KEY_CHANGED: &str = "{name}: the author changed their signing key in the regular way. You do not need to do anything.";
pub const KEY_RECOVERED: &str = "{name}: the author took control of the app back after losing their key, or after it was stolen. Versions signed with the old key are no longer accepted. You do not need to do anything.";
pub const MENU_INTERNET_ON: &str = "Turn the internet back on…";
pub const MENU_INTERNET_OFF: &str = "Turn the internet off again…";
pub const NEEDS_CONFIRMATION: &str = "Nothing was changed: this needs your answer, and there is no terminal and no dialog to ask it.";

pub const DEVICE_GAMEPAD: &str = "game pads";
pub const DEVICE_CAMERA: &str = "cameras";
pub const HOST_CANNOT_RUN: &str = "{app} cannot run on this system:";
pub const HOST_CANNOT_RUN_SESSION: &str = "{app} cannot run in this session:";
pub const HOST_GLIBC_FLOOR: &str = "{app} cannot be installed on this system: the system is too old for it. Panpak supports it on Ubuntu 24.04, Linux Mint 22, Debian 13 and equivalent systems, or newer.";
pub const BUILT_NEEDS_VIEW: &str = "{app} is installed, but it cannot start on this computer yet: it needs a permission from the system. You can give it whenever you want: panpak doctor tells you how.";
pub const HOST_FORCE_HINT: &str = "To install it anyway, give --force-host (it may not start).";
pub const HOST_LINE: &str = "needs {need}; found {have}. {todo}";
/// What the app needs, and what is found.
pub const HOST_ARCH: &str = "a {arch} machine";
pub const HOST_ARCH_TODO: &str = "Get the package for this architecture from the author.";
pub const HOST_GLIBC_NEED: &str = "glibc {version} or newer (it uses symbols of that version)";
pub const HOST_GLIBC_HAVE: &str = "glibc {version}";
pub const HOST_GLIBC_TODO: &str = "It cannot run here: install it on a newer distribution.";
pub const HOST_KERNEL_NEED: &str = "Linux {version} or newer";
pub const HOST_KERNEL_HAVE: &str = "Linux {version}";
pub const HOST_KERNEL_TODO: &str =
    "Update the kernel of the system, or run the app on a newer one.";
pub const HOST_LANDLOCK_NEED: &str = "Landlock ABI {version} or newer";
pub const HOST_LANDLOCK_HAVE: &str = "Landlock ABI {version}";
pub const HOST_LANDLOCK_NONE: &str = "no Landlock";
pub const HOST_LANDLOCK_TODO: &str =
    "Use a kernel with that Landlock ABI (Linux 5.13 has ABI 1, 6.7 has 4, 6.12 has 6).";
/// What the app needs, and what is found.
pub const HOST_DISPLAY: &str = "the display server {names}";
pub const HOST_DISPLAY_NONE: &str = "no display server in this session";
pub const HOST_DISPLAY_TODO: &str =
    "Start it from a graphical session, or give a display to the one that you are in.";
pub const HOST_PORTALS_NEED: &str = "the {names} portal";
pub const HOST_PORTALS_HAVE: &str = "no such portal in this session";
pub const HOST_PORTALS_TODO: &str =
    "Install xdg-desktop-portal and the portal of your desktop, then start a new session.";
pub const HOST_BUS_NEED: &str = "a session bus and xdg-dbus-proxy (the filtered bus)";
pub const HOST_BUS_HAVE: &str = "no session bus, or no xdg-dbus-proxy";
pub const HOST_BUS_START_NOTE: &str = "{app} starts without a connection to your session bus, so what goes through it will not work (portals, notifications): {line}";
pub const HOST_BUS_TODO: &str =
    "Install xdg-dbus-proxy and start it from a session that has a user bus.";
pub const HOST_SESSION_NOTE: &str = "the current session does not give what {app} needs: {line}";
pub const HOST_FORCED_NOTE: &str = "(installed with --force-host)";
pub const HOST_FORCED_WARNING: &str =
    "{app} cannot run on this system (installed anyway because of --force-host):";

// The confirmation of the domain of an author (PANPAK-FORMAT.md 3.2.1).
pub const DOMAIN_PUBLISHER: &str = "Published by:";
pub const DOMAIN_CONFIRMED: &str =
    "Confirmed: {domain} lists this key for {app} (https://{domain}/.well-known/panpak.toml).";
pub const DOMAIN_CONFIRMED_SUCCESSION: &str = "Confirmed: {domain} lists the new key of {app}.";
pub const DOMAIN_SUCCESSION_NOT_CONFIRMED: &str = "The new key is signed by the one before it, so the update is valid. The author's site does not confirm it, though: if anything looks strange to you, ask the author.";
pub const DOMAIN_INSTALL_ONLY_IF: &str =
    "Install it only if you trust the place where you got the file.";
pub const DOMAIN_NOT_CONFIRMED: &str =
    "Not confirmed: {why}. The key of the package is the only proof of who made it.";
pub const DOMAIN_WHY_NO_DOMAIN: &str = "the package names no domain";
pub const DOMAIN_WHY_OFF: &str =
    "the check is turned off (panpak config set trust.confirm_domain on)";
pub const DOMAIN_WHY_OFFLINE: &str = "this command was run with --offline";
pub const DOMAIN_WHY_NOT_LISTED: &str = "{domain} does not list {app}";
pub const DOMAIN_WHY_UNREACHABLE: &str = "{domain} could not be asked ({detail})";
pub const DOMAIN_WHY_MALFORMED: &str = "the file of {domain} is not valid ({detail})";
pub const DOMAIN_WHY_REDIRECT: &str = "{domain} sent the request to another address";
pub const DOMAIN_WHY_TOO_BIG: &str = "the file of {domain} is too large";
pub const DOMAIN_CONTRADICTED_OTHER: &str = "{domain} says otherwise: it lists other keys for {app}, and this package is signed with none of them. Do not go on unless the author tells you, in another way, that the key changed.";
pub const DOMAIN_CONTRADICTED_REPLACED: &str = "{domain} says otherwise: it lists the key of this package as replaced. Whoever holds that key is no longer the author of {app}.";
pub const DOMAIN_CONTRA_REFUSED_INSTALL: &str = "Nothing was installed. If you know better, run the command again with --despite-domain-mismatch and say whom you trust (--trust-first-key or --expect-key).";
pub const DOMAIN_CONTRA_REFUSED_UPDATE: &str =
    "The update was not downloaded and the version you have stays.";
pub const DOMAIN_CONTRA_FORCED: &str =
    "Going on because of --despite-domain-mismatch: the domain says otherwise.";
pub const DOMAIN_PRIVACY: &str = "To confirm who stands behind {domain}, Panpak asks https://{domain}/.well-known/panpak.toml. That server sees your internet address and that someone is installing an app of {domain}; nothing else is sent. To never ask: panpak config set trust.confirm_domain off (or --offline for one command).";
pub const DOMAIN_KEY_HIDDEN: &str =
    "The key is not shown because {domain} confirms it (--show-key shows it).";

// Kept versions: the question after two failed starts, and the line of `panpak rollback` (PANPAK-FORMAT.md 6.10).
pub const NO_START_TITLE: &str = "{name} doesn't start";
/// The sentence for a version: `text`, or the one without a version when it is unknown (empty: `version_said`).
pub fn for_version(text: &'static str, version: &str) -> &'static str {
    if !version.is_empty() {
        return text;
    }
    match text {
        ROLLBACK_INSTEAD => ROLLBACK_INSTEAD_UNKNOWN,
        NEEDS_NEWER_TITLE => NEEDS_NEWER_TITLE_UNKNOWN,
        NEEDS_NEWER_BODY => NEEDS_NEWER_BODY_UNKNOWN,
        DOCTOR_NEEDS_NEWER => DOCTOR_NEEDS_NEWER_UNKNOWN,
        FRONT_UPDATE_READY => FRONT_UPDATE_READY_UNKNOWN,
        FRONT_UPDATE_NOW => FRONT_UPDATE_NOW_UNKNOWN,
        FRONT_NEW_PERMISSIONS => FRONT_NEW_PERMISSIONS_UNKNOWN,
        UPDATE_ALL_READY => UPDATE_ALL_READY_UNKNOWN,
        UPDATE_ALL_NEEDS_OK => UPDATE_ALL_NEEDS_OK_UNKNOWN,
        UPDATE_ALL_NEEDS_NEWER => UPDATE_ALL_NEEDS_NEWER_UNKNOWN,
        NO_START_BODY => NO_START_BODY_UNKNOWN,
        NO_START_GO_BACK => NO_START_GO_BACK_UNKNOWN,
        ROLLBACK_DONE => ROLLBACK_DONE_UNKNOWN,
        ROLLBACK_FAILED => ROLLBACK_FAILED_UNKNOWN,
        ROLLED_BACK => ROLLED_BACK_UNKNOWN,
        ROLLBACK_RUNNING => ROLLBACK_RUNNING_UNKNOWN,
        ROLLBACK_LATER => ROLLBACK_LATER_UNKNOWN,
        ROLLBACK_KEY_CHANGED => ROLLBACK_KEY_CHANGED_UNKNOWN,
        FRONT_PREVIOUS => FRONT_PREVIOUS_UNKNOWN,
        OPERATION_UPDATED => OPERATION_UPDATED_UNKNOWN,
        FAILED_TITLE => FAILED_TITLE_UNKNOWN,
        LATE_TITLE => LATE_TITLE_UNKNOWN,
        FAILED_NETWORK => FAILED_NETWORK_UNKNOWN,
        FAILED_TEXT => FAILED_TEXT_UNKNOWN,
        FAILED_SPACE => FAILED_SPACE_UNKNOWN,
        REFUSED_TITLE => REFUSED_TITLE_UNKNOWN,
        REFUSED_TRUST => REFUSED_TRUST_UNKNOWN,
        REFUSED_VERSION => REFUSED_VERSION_UNKNOWN,
        FRONT_GO_BACK => FRONT_GO_BACK_UNKNOWN,
        _ => text,
    }
}
// The same sentences where one of the two versions is unknown (an AppImage that says none): the number that `convert` makes from the time is never shown.
pub const ROLLBACK_INSTEAD_UNKNOWN: &str = "The last version of {name} that worked is damaged or missing: going back to the previous one instead.";
pub const NEEDS_NEWER_TITLE_UNKNOWN: &str = "The new version of {name} needs a newer Panpak";
pub const NEEDS_NEWER_BODY_UNKNOWN: &str =
    "{name} keeps working. To get the new version, update Panpak: {how}.";
pub const DOCTOR_NEEDS_NEWER_UNKNOWN: &str =
    "{name}: a new version is available but needs a newer Panpak. Update Panpak: {how}.";
pub const FRONT_UPDATE_READY_UNKNOWN: &str =
    "The new version starts the next time you open the app";
pub const FRONT_NEW_PERMISSIONS_UNKNOWN: &str =
    "The new version of {name} can do more: it needs your yes";
pub const UPDATE_ALL_READY_UNKNOWN: &str =
    "{name}: the new version is ready; it starts the next time you open {name}";
pub const UPDATE_ALL_NEEDS_OK_UNKNOWN: &str =
    "{name}: not updated: the new version can do more: it needs your yes";
pub const UPDATE_ALL_NEEDS_NEWER_UNKNOWN: &str =
    "{name}: not updated: the new version needs a newer Panpak";
pub const NO_START_BODY_UNKNOWN: &str = "After the update it failed to start twice. You can go back to the previous version, which worked.\nYour documents stay as they are.";
pub const NO_START_GO_BACK_UNKNOWN: &str = "Go back to the previous version";
pub const ROLLBACK_DONE_UNKNOWN: &str =
    "{name} is back to the previous version. Your documents stay as they are.";
pub const ROLLBACK_FAILED_UNKNOWN: &str =
    "{name} could not go back to the previous version: {reason}";
pub const ROLLED_BACK_UNKNOWN: &str = "Back to the previous version of {name}. Your documents are not touched; settings changed by the newer version may not work in this one.";
pub const ROLLBACK_RUNNING_UNKNOWN: &str = "{name} cannot go back to the previous version while it is open: close all its windows and background processes, and try again.";
pub const ROLLBACK_LATER_UNKNOWN: &str = "{name} is open, so it cannot go back to the previous version now. Close it: Panpak asks again the next time you open it.";
pub const ROLLBACK_KEY_CHANGED_UNKNOWN: &str = "Cannot go back to the previous version of {name}: the author has changed the key that signs the app. The installed version stays.";
/// An install over an app whose installed version cannot be read: nobody knows what it could do, so every permission is asked.
pub const REPAIR_ASKS: &str =
    "The installed version is damaged and cannot be read. This package asks for:";
pub const REPAIR_NO: &str = "If you do not accept, nothing is installed.";
pub const NO_START_BODY: &str = "After the update to {new} it failed to start twice. You can go back to {old}, which worked.\nYour documents stay as they are.";
pub const NO_START_GO_BACK: &str = "Go back to {old}";
pub const NO_START_TRY_AGAIN: &str = "Try again";
// An app that did not start: the notification, the reason (always Panpak's own words, never taken from what the app printed) and the button for the log.
pub const NOT_STARTED_TITLE: &str = "{name} didn't start";
pub const NOT_STARTED_EXIT: &str = "The app closed right after starting (error code {code}).";
/// The same in the notification, whose title has the name; the second sentence only with the button.
pub const NOT_STARTED_CLOSED: &str =
    "{name} closed right after starting. It may not work with Panpak.";
pub const NOT_STARTED_WHERE: &str = "The reason is in “Show details”.";
pub const NOT_STARTED_CRASH: &str = "The app crashed while starting.";
pub const NOT_STARTED_STOPPED: &str = "The app was stopped by the system.";
pub const NOT_STARTED_DETAILS: &str = "Show details";
// An app that the desktop does not know any more (its menu entry is gone or was hidden by a menu editor; a missing launcher alone is not asked): the question, shown once
// for each app, and what is told after the person chose.
pub const IDENTITY_TITLE: &str = "{name} is no longer in the menu";
pub const IDENTITY_BODY: &str =
    "Do you want to keep it hidden? Answer and {name} will work fully again.";
pub const IDENTITY_RESTORE: &str = "No, put it back in the menu";
pub const IDENTITY_HIDE: &str = "Yes, keep it hidden";
pub const IDENTITY_DONE_RESTORED: &str = "Done: {name} is back in the menu.";
pub const IDENTITY_DONE_HIDDEN: &str =
    "Done: {name} stays hidden. To put it back in the menu: panpak show {id}";
pub const IDENTITY_FAILED: &str = "{name} could not be put right: {reason}";
pub const MENU_HIDDEN_LIST: &str = "hidden from the menu";
// The lines of `panpak doctor` and `panpak inspect` for an app without its identity, in the words of the question (the technical detail is in the documentation).
pub const DOCTOR_ENTRY_MISSING: &str = "{name} is no longer in the menu, so its notifications are off. To put it back in the menu: panpak doctor --fix. To keep it hidden with all its functions: panpak hide {id}";
pub const DOCTOR_ENTRY_HIDDEN: &str = "{name} was hidden by a menu editor, so its notifications are off. To put it back in the menu: panpak doctor --fix. To keep it hidden with all its functions: panpak hide {id}";
pub const DOCTOR_LAUNCHER_MISSING: &str = "The launcher of {name} is missing, so its notifications are off. To put it back: panpak doctor --fix";
pub const ROLLBACK_DONE: &str = "{name} is back to version {old}. Your documents stay as they are.";
pub const ROLLBACK_FAILED: &str = "{name} could not go back to version {old}: {reason}";
pub const ROLLBACK_RUNNING: &str = "{name} cannot go back to version {old} while it is open: close all its windows and background processes, and try again.";
/// After "Go back", when the app is open and stays open.
pub const ROLLBACK_LATER: &str = "{name} is open, so it cannot go back to version {old} now. Close it: Panpak asks again the next time you open it.";
/// Said by `panpak rollback` before anything changes, when the last version that worked cannot be used and the previous one comes back.
pub const ROLLBACK_INSTEAD: &str = "The last version of {name} that worked is damaged or missing: going back to version {old} instead.";
pub const ROLLED_BACK: &str = "Back to {name} {old}. Your documents are not touched; settings changed by the newer version may not work in this one.";
// An update of an app that needs a newer panpak (`[format].min_panpak`, an unknown compression or critical field, `[runtime].min_runtime`): the notice, given
// once per version of the app, and the line of `panpak doctor` (`--details` adds the levels, for the format level). `{how}` is what `how_to_update` gives.
pub const NEEDS_NEWER_TITLE: &str = "{name} {version} needs a newer Panpak";
pub const NEEDS_NEWER_BODY: &str =
    "{name} keeps working at version {installed}. To get the new version, update Panpak: {how}.";
pub const DOCTOR_NEEDS_NEWER: &str =
    "{name}: version {version} is available but needs a newer Panpak. Update Panpak: {how}.";
pub const DOCTOR_NEEDS_LEVELS: &str = "(format level {need}, this Panpak reads {have})";
/// `panpak doctor`, when the copy of panpak in the store (run by the background jobs) is newer than the panpak that runs: nothing is touched.
// `panpak doctor` when the `libc.so.6` of the system is not found (its glibc is read from it).
pub const DOCTOR_NO_LIBC: &str = "the C library of the system was not found";
// `panpak inspect` and `panpak doctor --details`: the side of the glibc and Wayland families of an app (PANPAK-FORMAT.md §7.7), as the resolution of the
// start chose it. `{have}` is the glibc of the system, `{needs}` `[host].glibc`, `{carried}` `[host].glibc_carried`.
pub const FAMILY_GLIBC_SYSTEM: &str = "C library: the system's ({have}); the app asks {needs}";
pub const FAMILY_GLIBC_SYSTEM_CARRIES: &str = "C library: the system's ({have}); the app asks {needs} and carries {carried}, used only where the system's is too old";
pub const FAMILY_GLIBC_PACKAGE: &str =
    "C library: the app's ({carried}), because the system's ({have}) is older than the app asks ({needs})";
// `{why}` is `DOCTOR_NO_LIBC`.
pub const FAMILY_GLIBC_UNKNOWN: &str = "C library: {why}";
// A package file, or an app whose files are not on disk yet: only what its manifest says.
pub const FAMILY_GLIBC_FILE: &str = "C library: the app carries {carried}; it is used only on systems whose C library is older than {needs}";
pub const FAMILY_WAYLAND_SYSTEM: &str = "Wayland: the system's copy: {reason}";
// The package's copy has no version in its file name (`.panpak/wayland/libwayland-client.so.0`).
pub const FAMILY_WAYLAND_PACKAGE_COPY: &str = "Wayland: the app's copy: {reason}";
// `{reason}`: the rule that chose the side (§7.7, rules 1 to 5).
pub const WAYLAND_WHY_PACKAGE_HAS_MORE: &str =
    "the app's copy has everything the system's has, and more";
pub const WAYLAND_WHY_SYSTEM_HAS_ALL: &str = "the system's copy has everything the app's has";
pub const WAYLAND_WHY_ONLY_THIS_SIDE: &str =
    "neither copy has everything the other has; only this one has what the app asks";
pub const WAYLAND_WHY_BOTH_OR_NEITHER: &str = "neither copy has everything the other has; both or neither have what the app asks, so the system's is used";
pub const WAYLAND_WHY_PREFER_HOST: &str = "the app asks for the system's (prefer_host)";
pub const WAYLAND_WHY_NO_SYSTEM_COPY: &str = "the system has no libwayland-client";
// The Enchant family (§7.7): libenchant-2; `{reason}` as for Wayland.
pub const FAMILY_ENCHANT_SYSTEM: &str =
    "Enchant: the system's copy, with its dictionaries: {reason}";
pub const FAMILY_ENCHANT_PACKAGE_COPY: &str = "Enchant: the app's copy: {reason}";
pub const ENCHANT_WHY_SYSTEM_DEFINES_ASKED: &str = "it has everything the app needs";
pub const ENCHANT_WHY_SYSTEM_LACKS_ASKED: &str = "the system's copy lacks something the app asks of it; the system's spelling providers are hidden from the app in the isolated view";
pub const ENCHANT_WHY_NO_SYSTEM_COPY: &str = "the system has no Enchant";
// The GLib family (§7.7): libglib, libgio, libgobject, libgmodule, libgthread; `{reason}` as for Wayland.
pub const FAMILY_GLIB_SYSTEM: &str = "GLib: the system's copy: {reason}";
pub const FAMILY_GLIB_PACKAGE_COPY: &str = "GLib: the app's copy: {reason}";
pub const GLIB_WHY_NO_SYSTEM_COPY: &str = "the system has no GLib";
pub const GLIB_WHY_SYSTEM_LACKS_MEMBER: &str =
    "the system lacks a library of GLib that the app carries";
// `panpak doctor`: the apps whose glibc family wins; the security updates of the system's glibc do not reach them (THREAT-MODEL.md).
pub const DOCTOR_GLIBC_FAMILY: &str = "{name} uses the C library that it carries, because this system's is older than it needs: the security updates of the system do not reach it until {name} is updated.";
pub const DOCTOR_GLIBC_FAMILY_MANY: &str = "{n} apps use the C library that they carry, because this system's is older than they need: the security updates of the system do not reach them until they are updated ({names}).";
// `panpak doctor` and `panpak inspect` when the isolated view does not work: how to get it (`view::ViewProblem`).
pub const VIEW_TO_GET_IT: &str = "to get it: {remedy}";
pub const VIEW_REMEDY_MISSING: &str = "install the bubblewrap package (for example `apt install bubblewrap`, `dnf install bubblewrap` or `pacman -S bubblewrap`)";
/// The notification when the sound server of Panpak did not start for an app with `audio` (PANPAK-FORMAT.md §9.2).
pub const SOUND_LATE_TITLE: &str = "Panpak: no sound for {name}";
pub const SOUND_LATE_BODY: &str =
    "Panpak's sound server did not start, so {name} has no sound. Restart the app to try again.";
pub const SOUND_FILTER_BODY: &str = "The sound of {name} stopped. Close the app and open it again.";
pub const PROXY_REMEDY_MISSING: &str = "install the xdg-dbus-proxy package (for example `apt install xdg-dbus-proxy`, `dnf install xdg-dbus-proxy` or `pacman -S xdg-dbus-proxy`)";
pub const VIEW_REMEDY_USERNS: &str = "enable user namespaces: `sysctl -w user.max_user_namespaces=15000`, and on Debian kernels `sysctl -w kernel.unprivileged_userns_clone=1`";
// A bwrap of the system that Panpak does not run (others can change it): the fix is in the file, not in running it.
pub const VIEW_REMEDY_REFUSED: &str = "reinstall the bubblewrap package of your distribution, so that bwrap and its folders belong to root and only root can change them";
pub const VIEW_REMEDY_FAILED: &str =
    "run `/usr/bin/bwrap --unshare-user --ro-bind / / /usr/bin/true` and read its error";
// AppArmor stops bubblewrap, and the system ships the profile for it (or apt can install it): the commands follow, one per line.
pub const VIEW_APPARMOR_STEPS: &str =
    "to get it, turn on the bubblewrap profile that your system ships, once, as administrator:";
pub const VIEW_APPARMOR_DETAILS: &str = "The profile is your system's own (the one Ubuntu 26.04 turns on by default); it applies to every program that runs /usr/bin/bwrap, and it stays after a restart. An update of apparmor-profiles does not update the copy: run the last two commands again after it.";
pub const VIEW_APPARMOR_OTHER: &str = "to get it, AppArmor needs a profile that lets /usr/bin/bwrap create user namespaces: ask your distribution for one. Do not turn the restriction off for the whole system.";
// The profile is in /etc/apparmor.d and also in /etc/apparmor.d/disable (`aa-disable`): the administrator turned it off.
pub const VIEW_APPARMOR_OFF: &str =
    "the bubblewrap profile of this system is turned off: ask whoever manages this computer";
pub const DOCTOR_STORE_COPY_NEWER: &str = "There are two versions of Panpak on this computer, {mine} and {have}. Update the older one: {how}.";
pub const HOW_SOURCE: &str = "in its source folder, run git pull and then ./build.sh";
pub const HOW_SYSTEM: &str = "with your system's software updates";
pub const HOW_PAGE: &str = "follow the instructions at panpak.org/update";
/// The same three on a line of their own, for a front end that this panpak is too old for (`how_to_update_line`).
pub const HOW_SOURCE_LINE: &str = "In its source folder, run git pull and then ./build.sh";
pub const HOW_SYSTEM_LINE: &str = "Install the updates of your system.";
pub const HOW_PAGE_LINE: &str = "Follow the instructions at panpak.org/update";
// What a front end shows about the apps (docs/JSON.md).
pub const FRONT_PROTECTED: &str = "This computer supports all of Panpak's protections.";
pub const FRONT_LESS_PROTECTED: &str =
    "This computer does not support some of Panpak's protections.";
pub const FRONT_NOT_PROTECTED: &str = "This computer does not let Panpak protect apps.";
// What an operation of a front end says while it goes on and at its end.
pub const STEP_CHECK: &str = "Looking for the new version";
pub const STEP_DOWNLOAD: &str = "Downloading it";
pub const STEP_PREPARE: &str = "Preparing it";
pub const STEP_APPLY: &str = "Installing it";
pub const OPERATION_CANCELLED: &str = "Cancelled. The version that you have stays.";
pub const OPERATION_CURRENT: &str = "{name} is up to date.";
pub const OPERATION_UPDATED: &str = "{name} was updated to version {version}.";
pub const OPERATION_UPDATED_UNKNOWN: &str = "{name} was updated.";
// How a removal ended; what stayed besides is said on a line of its own.
pub const OPERATION_REMOVED_ONLY: &str = "You removed {name}.";
pub const DOCUMENTS_KEPT: &str = "The files that you saved were kept.";
pub const OPERATION_REMOVED: &str = "You removed {name}. Its data stays on this computer.";
// The question of the removal, in a window of its own (REMOVE_ASK and REMOVE_CANCEL_LABEL are of it too), and how it ended.
pub const STEP_ASK: &str = "Opening the confirmation…";
pub const ASK_NOT_SHOWN: &str = "The confirmation window did not open. Nothing was changed.";
pub const ASK_REMOVE_DATA: &str = "Also delete its data and settings ({size})";
/// The same when it was not possible to count what stays: a number would be of that too.
pub const ASK_REMOVE_DATA_UNCOUNTED: &str = "Also delete its data and settings";
pub const ASK_REMOVE_OK: &str = "Remove";
pub const DATA_STAYS_WHOSE: &str = "The data stays: Panpak does not know whose it is.";
pub const OPERATION_REMOVED_DATA: &str = "You removed {name} and its data.";
pub const REMOVE_CHANGED: &str = "{name} changed in the meantime. Nothing was removed.";
/// What tells two apps with one name apart: where its updates come from, or else when it was installed.
pub const APART_FROM: &str = "from {place}";
pub const APART_DAY: &str = "installed on {month} {day}";
pub const APART_DAY_YEAR: &str = "installed on {month} {day}, {year}";
pub const APART_DAY_TIME: &str = "installed on {month} {day} at {time}";
pub const APART_TODAY: &str = "installed today";
pub const APART_TODAY_TIME: &str = "installed today at {time}";
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub const OPERATION_OFFER_CHANGED: &str = "There is another new version now. Nothing was changed.";
pub const WINDOW_WAIT: &str = "Wait a few seconds and try again.";
pub const ALREADY_DOWNLOADING: &str =
    "Panpak is already downloading the update of {name}: waiting for it to finish.";
pub const WINDOW_CHECKED: &str = "You just checked. Try again in a minute.";
pub const CHECK_FAILED_TITLE: &str = "The check failed";
pub const FAILED_TITLE: &str = "The update to {version} failed";
pub const FAILED_TITLE_UNKNOWN: &str = "The update failed";
pub const FAILED_NETWORK: &str = "The connection was interrupted. Version {now} stays.";
pub const FAILED_NETWORK_UNKNOWN: &str =
    "The connection was interrupted. The version that you have stays.";
/// Any other trouble of an update: what it was is in the technical line.
pub const FAILED_TEXT: &str = "Version {now} stays.";
pub const FAILED_TEXT_UNKNOWN: &str = "The version that you have stays.";
pub const FAILED_SPACE: &str = "There is not enough free space on the disk. Version {now} stays.";
pub const FAILED_SPACE_UNKNOWN: &str =
    "There is not enough free space on the disk. The version that you have stays.";
pub const FAILED_BUSY: &str = "Panpak is already working on {name}. Wait a moment and try again.";
pub const FAILED_NOT_INSTALLED: &str = "The app is not installed on this computer.";
/// The record of the author's key is damaged. Panpak never takes a new key by itself: the person removes the app and installs it again.
pub const KEY_LOST_TITLE: &str = "{name} cannot be updated";
pub const KEY_LOST_TEXT: &str = "A file of Panpak on this computer is damaged, and Panpak can no longer check who the author of {name} is. The version that you have stays. To get updates again, remove {name} and install it again, only from a source that you trust. Its data stays on this computer: Panpak will ask you whether to use it.";
pub const GO_BACK_FAILED_TITLE: &str = "{name} could not go back to the previous version";
pub const REMOVE_FAILED_TITLE: &str = "{name} was not removed";
pub const REMOVE_FAILED_TEXT: &str = "The app is still installed.";
pub const REMOVE_PARTLY_TITLE: &str = "{name} was not removed completely";
pub const REMOVE_PARTLY_TEXT: &str = "Some of its files are still on this computer.";
// The operation failed after the other version was in its place.
pub const LATE_TITLE: &str = "{name} now has version {now}";
pub const LATE_TITLE_UNKNOWN: &str = "{name} now has another version";
pub const LATE_TEXT: &str = "Some of the last steps did not succeed.";
pub const REFUSED_TITLE: &str = "Update to {version} refused";
pub const REFUSED_TITLE_UNKNOWN: &str = "Update refused";
pub const REFUSED_TRUST: &str = "It is not signed by the author of {name}. Version {now} stays.";
pub const REFUSED_TRUST_UNKNOWN: &str =
    "It is not signed by the author of {name}. The version that you have stays.";
pub const REFUSED_VERSION: &str =
    "It does not follow on from the version that you have. Version {now} stays.";
pub const REFUSED_VERSION_UNKNOWN: &str =
    "It does not follow on from the version that you have, which stays.";
/// The first of `detail`, with why the package was refused.
pub const REFUSED_NOT_SIGNED: &str = "It is not signed by the author of {name}.";
pub const REFUSED_NOT_NEXT: &str = "It does not follow on from the version that you have.";
pub const REFUSED_CAUSE: &str =
    "The publisher may have made a mistake, or somebody else may have put the file there.";
pub const REFUSED_CALM: &str = "You do not have to do anything.";
pub const REFUSED_GO_ON: &str = "You can go on using the version that you have. When the author publishes a correct version, you will find it among the updates.";
pub const FRONT_REFUSED: &str = "Update refused: the signature is not the right one";
pub const FRONT_REFUSED_VERSION: &str = "Update refused: it does not follow on from your version";
pub const FRONT_HOST_CHANGED: &str =
    "Updates come from {host}. Until {date} they came from {before}.";
pub const FRONT_KEY_CHANGED: &str = "On {date} the author changed the key that signs the app.";
pub const SIZE_MB: &str = "{n} MB";
pub const SIZE_GB: &str = "{n}.{tenth} GB";
// "Good to know", under the permissions of an app: why its protection is limited (the first reason that holds, `leaves::Reason`), and X11.
pub const KNOW_LIMITED: &str = "Limited protection.";
pub const KNOW_PROGRAMS: &str = "It can start programs outside the protection.";
pub const KNOW_STARTS: &str = "It can change how other programs start.";
pub const KNOW_CONTROLS: &str = "It can control the other apps and the desktop.";
pub const KNOW_SOUND: &str =
    "It can use the sound system to start components outside the protection.";
pub const KNOW_FILES: &str = "It can reach your files through the services of the system.";
pub const KNOW_MIGHT: &str = "It might start programs outside the protection.";
pub const KNOW_ALWAYS: &str = "This cannot be turned off.";
pub const KNOW_X11: &str = "It can see other open apps.";
pub const KNOW_X11_TEXT: &str =
    "It can also control some of them, and read what you copy. This cannot be turned off.";
pub const KNOW_MORE: &str = "What this means";
// Who made an app.
pub const MADE_CONFIRMED: &str = "Confirmed by {domain}";
pub const MADE_NOT_CONFIRMED: &str = "Not confirmed";
pub const MADE_APPIMAGE: &str = "Not confirmed. Installed from an AppImage";
pub const MADE_FROM: &str = "New versions from {host}";
// An app that has full access.
pub const FULL_ACCESS_TERMINAL: &str = "It is a terminal, and you gave it full access.";
pub const FULL_ACCESS_TERMINAL_WHY: &str =
    "It needs it to use all your files and the commands of the computer.";
pub const FULL_ACCESS_APP: &str = "You gave it full access.";
pub const FULL_ACCESS_APP_WHY: &str = "It can use all your files and the commands of the computer.";
pub const FULL_ACCESS_WITHOUT: &str =
    "If you take it back, {name} opens protected, and commands such as sudo do not work.";
pub const FRONT_DOES_NOT_START: &str = "Does not start";
pub const FRONT_PROTECTED_MODE_NO_INTERNET: &str = "In protected mode: no internet";
pub const FRONT_PROTECTED_MODE: &str = "In protected mode";
pub const FRONT_CURRENT: &str = "Up to date";
pub const FRONT_YOURSELF: &str = "Manual update";
pub const FRONT_VERSION: &str = "Version {version}";
pub const FRONT_VERSION_CURRENT: &str = "Version {version}, up to date";
pub const FRONT_VERSION_BY_HAND: &str = "Version {version}, manual update";
pub const FRONT_UPDATE_READY: &str = "Version {version} starts the next time you open the app";
/// The same with the app closed: a click puts it in place.
pub const FRONT_UPDATE_NOW: &str = "Version {version} is ready";
pub const FRONT_UPDATE_NOW_UNKNOWN: &str = "The new version is ready";
pub const FRONT_UPDATE_ASKS: &str = "The new version can do more: it needs your yes";
pub const FRONT_UPDATES_BY_HAND: &str = "Manual";
pub const FRONT_UPDATES_OFF: &str = "The checks are off";
pub const FRONT_UPDATES_NOT_YET: &str = "Not checked yet: Panpak checks after you open the app";
pub const FRONT_UPDATES_BY_ITSELF: &str = "Automatic";
pub const FRONT_PREVIOUS: &str =
    "If the new version gives you trouble, you can go back to {version}.";
pub const FRONT_GO_BACK: &str = "Go back to {version}";
pub const FRONT_NEW_PERMISSIONS: &str =
    "Version {version} of {name} can do more: it needs your yes";
pub const FRONT_SEE: &str = "See";
/// Protected mode, with the version that ends it ready and nothing to answer: the app is closed, or open.
pub const MUST_UPDATE: &str = "Needs to be updated.";
pub const MUST_UPDATE_OPEN: &str = "Needs to be updated. Close it and open it again.";
pub const MUST_UPDATE_WHY: &str = "The author reported a problem in this version.";
/// Only where it is true.
pub const MUST_UPDATE_NO_INTERNET: &str = "Until you update it, {name} works without the internet.";
pub const FRONT_PARTS_MISSING: &str =
    "Some files of {name} are missing. Install it again: your data stays.";
pub const FRONT_VERSION_UNKNOWN: &str = "Unknown version";
pub const FRONT_PREVIOUS_UNKNOWN: &str =
    "If the new version gives you trouble, you can go back to the previous one.";
pub const FRONT_GO_BACK_UNKNOWN: &str = "Go back to the previous one";
// The row "Protection" of an app, the worst state first, and the line below it.
pub const PROTECTION_NOT_HERE: &str = "Not available on this computer";
pub const PROTECTION_DOES_NOT_OPEN: &str = "The app does not open";
pub const PROTECTION_WILL_ASK: &str = "Panpak will ask you before opening it without protection.";
pub const PROTECTION_OFF: &str = "Off, by your choice";
pub const PROTECTION_OFF_SINCE: &str = "Since {date}";
pub const PROTECTION_LIMITED: &str = "Limited";
pub const PROTECTION_PARTIAL: &str = "Partial on this computer";
pub const PROTECTION_ON: &str = "On";
pub const PROTECTION_ON_ALLOWED: &str = "It can also open without it: you allowed it on {date}";
/// The line of the command line: the word of the row, then the state.
pub const PROTECTION_LINE: &str = "Protection: {state}";
/// How a date is written in the language of the person.
pub const DATE: &str = "{year}-{month}-{day}";
pub const PROTECTION_WHY: &str = "To learn why: panpak doctor";
pub const PROTECTION_OLD_KERNEL: &str =
    "The kernel of this system is older than Linux 6.12 and lacks a protection that keeps the app away from some services of your session";
pub const FRONT_CANNOT_HERE: &str =
    "This holds for this computer, where all of Panpak's protections are active.";
pub const FRONT_CANNOT_LESS: &str =
    "On this computer some protections are not active, so the list is shorter.";
pub const FRONT_APPS_ONE: &str = "{n} app installed";
pub const FRONT_APPS_MANY: &str = "{n} apps installed";
// `panpak update --all`: a line for each app as it is checked, then the summary and what the person has to do.
pub const UPDATE_ALL_START: &str = "Checking {n} apps for updates…";
pub const UPDATE_ALL_UPDATED: &str = "{name}: updated {old} → {new}";
pub const UPDATE_ALL_READY: &str =
    "{name}: version {new} is ready; it starts the next time you open {name}";
pub const UPDATE_ALL_UP_TO_DATE: &str = "{name}: up to date ({version})";
pub const UPDATE_ALL_NEEDS_OK: &str =
    "{name}: not updated: version {new} can do more: it needs your yes";
pub const UPDATE_ALL_NEEDS_NEWER: &str = "{name}: not updated: version {new} needs a newer Panpak";
pub const UPDATE_ALL_NO_UPDATES: &str = "{name}: does not update itself";
pub const UPDATE_ALL_ERROR: &str = "{name}: error: {reason}";
pub const UPDATE_ALL_SUMMARY: &str =
    "Updated: {u}. Up to date: {c}. Need your OK: {w}. Errors: {e}.";
pub const UPDATE_ALL_PERMISSIONS: &str =
    "The new versions of these apps can do more: they need your yes. Check them one at a time with:";
pub const UPDATE_ALL_PERMISSIONS_LINE: &str = "  {name} {old} → {new}: panpak update {id}";
pub const UPDATE_ALL_NEWER: &str = "These apps need a newer Panpak: {names}. Update Panpak: {how}.";
pub const UPDATE_ALL_RETRY: &str = "Try these again later: panpak update {id}";
// The refusals of `update --all`: the choices of trust are made one app at a time.
pub const UPDATE_ALL_NO_ID: &str =
    "update --all takes no app id: to update one app, run panpak update <app-id>";
pub const UPDATE_ALL_NO_ACCEPT: &str = "update --all does not accept new permissions: check them one app at a time with panpak update <app-id>";
pub const UPDATE_ALL_NO_DOWNGRADE: &str = "update --all does not go back to older versions: to do it for one app, run panpak update --allow-downgrade <app-id>";
pub const UPDATE_ALL_NO_SWITCH: &str = "update --all does not change the channel of an app: to do it for one app, run panpak update --switch-channel <app-id>";
pub const UPDATE_ALL_NO_FORCE_HOST: &str = "update --all does not install versions that this system may not be able to run: to do it for one app, run panpak update --force-host <app-id>";
pub const UPDATE_ALL_NO_DESPITE: &str = "update --all does not go on when an author's new key does not match their domain: to do it for one app, run panpak update --despite-domain-mismatch <app-id>";

/// How this panpak is updated, fixed when it is built: `PANPAK_UPDATED_BY=system` (for a package of a distribution) says "with your system's software
/// updates", `PANPAK_UPDATED_BY=source` (set by `build.sh` when it installs) the way of a build from the sources. Any other build, a release among them, does not
/// know: the page of the site says it.
pub fn how_to_update() -> &'static str {
    how(HOW_SYSTEM, HOW_SOURCE, HOW_PAGE)
}

/// The same as a line of its own.
pub fn how_to_update_line() -> &'static str {
    how(HOW_SYSTEM_LINE, HOW_SOURCE_LINE, HOW_PAGE_LINE)
}

fn how(system: &'static str, source: &'static str, page: &'static str) -> &'static str {
    match option_env!("PANPAK_UPDATED_BY") {
        Some("system") => system,
        Some("source") => source,
        _ => page,
    }
}

// The notice of a full `/tmp` of an app (PANPAK-FORMAT.md §9.4): the shared folder in the system's `/dev/shm`, or a tmpfs of its own with a cap.
pub const TMP_FULL_SHARED: &str = "{app}: its temporary folder /tmp is full (it is in the memory of the system's /dev/shm, {mib} MiB, which other programs use too). Programs that write there will fail until it is emptied; large temporary files belong in the folder $TMPDIR points to.";
pub const TMP_FULL_OWN: &str = "{app}: its temporary folder /tmp is full ({mib} MiB is the most one app may keep there). Programs that write there will fail until it is emptied; large temporary files belong in the folder $TMPDIR points to.";
// `panpak rollback` with no version to go back to: the app was never updated, or the collection took the previous version out (PANPAK-FORMAT.md section 6.10).
pub const ROLLBACK_NOTHING: &str = "There is no earlier version of {name} to go back to. To keep the previous version from the next update on: panpak keep-previous {id}";

/// `panpak rollback` when no earlier version that is kept is signed by the key that the app pins now (PANPAK-E1004): the start would refuse it.
pub const ROLLBACK_KEY_CHANGED: &str = "Cannot go back to version {old} of {name}: the author has changed the key that signs the app. Version {now} stays installed.";

// `panpak allow-unsafe-versions` (PANPAK-FORMAT.md section 6.11): the floor of the author is set aside. The version is known only when the floor is its revision.
pub const UNSAFE_ASK: &str = "The author of {name} reported a serious problem in the versions before {version}. If you remove the warning, Panpak will let you install and open those versions with access to the internet. Remove the warning?";
pub const UNSAFE_ASK_SOME: &str = "The author of {name} reported a serious problem in some versions. If you remove the warning, Panpak will let you install and open those versions with access to the internet. Remove the warning?";
pub const UNSAFE_DONE: &str = "The warning about {name} is removed. It comes back if the author reports another problem, or if you install a version that carries it.";
pub const UNSAFE_NOTHING: &str = "There is no warning to remove for {id}.";
// `panpak allow-own-programs` (PANPAK-FORMAT.md section 3.1.8): a converted app may start the programs that it wrote.
pub const OWN_PROGRAMS_ASK: &str = "{name} will be able to start programs that it downloads or makes, such as extensions and what you build in it. They have the same limits as {name}. Allow it?";
pub const OWN_PROGRAMS_DONE: &str = "{name} can do this from the next time you open it. To undo: panpak allow-own-programs --undo {id}";
pub const OWN_PROGRAMS_UNDONE: &str = "From the next time you open it, {name} cannot directly start the programs that it downloads or makes.";
pub const OWN_PROGRAMS_PROTECTED: &str =
    "{name} is in protected mode: your choice takes effect after you update it.";
pub const OWN_PROGRAMS_NOT_CONVERTED: &str =
    "{name} does not come from an AppImage: only its author can ask for this permission.";
pub const OWN_PROGRAMS_BY_PACKAGE: &str = "{name} can do this already: there is nothing to change.";
pub const OWN_PROGRAMS_BY_PACKAGE_UNDO: &str =
    "The package of {name} asks for this permission: this command does not take it away.";
// Full access to the computer (PANPAK-FORMAT.md section 3.1.14), after `panpak allow` and `panpak deny`; approved by the maintainer on 2026-12-28.
pub const FULL_ACCESS_GIVEN: &str =
    "{name} has full access to the computer. To take it back: panpak deny {id}";
pub const FULL_ACCESS_REFUSED: &str = "{name} opens protected. To change it: panpak allow {id}";
/// After the line above, when a copy of the app is open.
pub const FULL_ACCESS_NEXT_START: &str = "It takes effect at the next start.";
pub const FULL_ACCESS_NOT_POSSIBLE: &str =
    "{name} stays protected: the way it is made, it cannot run with full access.";
/// The same for `panpak allow` and at a start, where the web pages of the app could not be protected outside the view on this system.
pub const FULL_ACCESS_PAGES: &str = "{name} stays protected: on this computer its web pages could not be protected with full access.";
/// After FULL_ACCESS_GIVEN, for an app with types of file or address.
pub const FULL_ACCESS_NO_FILES: &str = "With full access, {name} no longer opens files with a double click: open them from inside the app.";
/// `convert`, for a terminal.
pub const FULL_ACCESS_CONVERT: &str = "{name} is a terminal: the package will ask for full access to the computer. Who opens it decides, at the first start.";
/// Below the row of the permission, only on the command line: before the person answered, and after a no.
pub const FULL_ACCESS_WILL_ASK: &str = "Panpak will ask you at the first start.";
pub const FULL_ACCESS_HOW: &str = "To give it: panpak allow {id}";
// The question at the first start, the same in a terminal and in a window: the title, what it means, who signed the app, what a no means. The first button is chosen.
pub const FULL_ACCESS_ASK: &str = "Give {name} full access to the computer?";
pub const FULL_ACCESS_ASK_WHAT: &str = "It will be able to do everything that you can do: read, change and delete your files, start programs, ask for your administrator password.";
pub const FULL_ACCESS_BY_DOMAIN: &str = "Signed by {domain}, which confirms it.";
pub const FULL_ACCESS_BY_NOBODY: &str = "Nobody confirms who signed this package.";
pub const FULL_ACCESS_CONVERTED: &str = "Panpak cannot confirm who made this app.";
pub const FULL_ACCESS_ASK_NO: &str = "With No it opens protected: it does not see all your files, and commands such as sudo do not work.";
pub const FULL_ACCESS_BUTTON_NO: &str = "No, open it protected";
pub const FULL_ACCESS_BUTTON_YES: &str = "Give full access";
pub const FULL_ACCESS_PROMPT: &str = "Give full access, always? [y/N]";
/// Nobody could answer: the title and the text of the notification.
pub const FULL_ACCESS_NOT_ASKED: &str = "{name} opened protected";
pub const FULL_ACCESS_NOT_ASKED_HOW: &str = "For full access: panpak allow {id}";
/// The two lines of the notification: a desktop may show only the first one, so that one is whole without the command.
pub const FULL_ACCESS_HAS_NOT: &str = "It does not have full access.";
pub const FULL_ACCESS_TO_GIVE: &str = "To give it, in a terminal: panpak allow {id}";
/// The notice of a security update that asks for a new permission: it is not applied until the person answers.
pub const SECURITY_WAITS: &str = "A security fix for {name} is waiting for your answer.";
pub const SECURITY_WAITS_HOW: &str = "To update it, open a terminal and type: panpak update {id}";
/// In the last column of `panpak list`.
pub const FULL_ACCESS_LIST: &str = "full access";
/// An install of a version below a floor that was kept after the app was removed (PANPAK-E4003).
pub const UNSAFE_REFUSED: &str = "The author of {name} reported a serious problem in this version, so it is not installed. To install it anyway: panpak allow-unsafe-versions {id}";
// Data that are there when an app is installed, and nothing says that they are of this app (PANPAK-E2013).
pub const DATA_ASK: &str = "This computer already has data for {id} ({size}). Panpak cannot confirm that it belongs to this app. Let this app use it?";
// Data of an id that may be of another app (PANPAK-FORMAT.md 6.11); approved by the maintainer on 2026-12-22.
/// A package starts without data, and there are some of its id.
pub const DATA_NONE_HERE: &str = "{app} starts without data. This computer has data of {id} that Panpak cannot attribute to this package. To see it: panpak data {id}";
/// The question before a package file starts where there are data that nothing says whose it is.
pub const DATA_CHOICE: &str = "This computer already has data of {app} ({id}, {size}), and Panpak does not know who made it. Use it only if you trust this file, which will be able to read everything, saved logins included. If you start from scratch, the data stays where it is.";
pub const DATA_CHOICE_KEY: &str = "Signature of the file: {key}";
pub const DATA_CHOICE_USE: &str = "Use this data";
pub const DATA_CHOICE_SCRATCH: &str = "Start from scratch";
/// The question of `install` between a converted app and the package of an author.
pub const DATA_OTHER_KIND: &str = "This computer already has data of {app} ({id}, {size}), used by a converted AppImage. {who} 1. Use this data: the new app will be able to read everything, saved logins included. 2. Start from scratch: the old data is kept aside, it is not deleted. To see it: panpak data {id}. Type 1 or 2.";
pub const DATA_WHO_DOMAIN: &str = "The new package is confirmed by {domain}.";
pub const DATA_WHO_UNKNOWN: &str = "Panpak cannot confirm who made the new package.";
/// The same for a conversion where the data are of the package of an author, or of another conversion.
pub const DATA_TO_CONVERTED: &str = "This computer already has data of {app} ({id}, {size}). The data will go to a file that nobody confirms. 1. Use this data: the new app will be able to read everything, saved logins included. 2. Start from scratch: the old data is kept aside, it is not deleted. To see it: panpak data {id}. Type 1 or 2.";
// What Panpak wrote down about an app id (whose the data are, the warnings of the author) cannot be used: one rule for every reason (PANPAK-FORMAT.md 6.11).
pub const NOTES_NEWER: &str =
    "They seem to have been written by a newer Panpak: update Panpak first.";
pub const NOTES_DAMAGED: &str = "The notes are damaged.";
pub const NOTES_UNREADABLE: &str = "The notes cannot be read ({why}).";
/// A package file that is started by itself.
pub const NOTES_NO_START: &str = "{app} does not start.";
/// The first sentence of every message about it; `{why}` is one of the three above.
pub const NOTES_CANNOT: &str = "Panpak cannot read its notes about this app: whose the data is, and the warnings of the author. {why}";
pub const NOTES_NOTHING: &str = "Nothing was changed.";
pub const NOTES_INSTALL: &str =
    "To start it, install this file with panpak install: it will ask you to confirm.";
/// The same while another app of the id is installed.
pub const NOTES_REMOVE_FIRST: &str = "To start it, the installed app has to be removed (its data stays) and this file installed. Do this only if you trust who made this file. The commands: panpak remove {id}, then panpak install with this file.";
/// `panpak install`: the one question, for every reason.
pub const NOTES_ASK: &str = "If you go on, and the author had reported a problem in a version, Panpak may no longer know it.";
/// The same with nobody to ask.
pub const NOTES_NO_ANSWER: &str =
    "Nothing was installed. To answer, run the install at a terminal, without --yes.";
pub const NOTES_SCRATCH: &str = "{app} starts from scratch.";
pub const NOTES_DATA_STAY: &str = "The data that is here now is not touched. It stays in: {paths}";
pub const NOTES_QUESTION: &str = "Install {app} ({id})?";
/// A program run with `sudo` that kept the home of a person.
pub const NO_SUDO: &str = "Do not run Panpak with sudo: it installs apps for your account only. Run the same command without sudo.";
/// A folder where Panpak has to write and cannot (`writable`): which one, why, and the command that puts it right when there is one.
pub const WRITE_CANNOT: &str = "Panpak cannot write to the folder {path}. {why}";
pub const WRITE_NOT_YOURS: &str = "It belongs to another account.";
pub const WRITE_RIGHTS: &str = "Its permissions do not let you write to it.";
pub const WRITE_LINK: &str = "{link} is a link that leads to {target}.";
pub const WRITE_READ_ONLY: &str = "The disk is read-only. Make it writable, then try again.";
/// The same without room for the files of an app; the numbers are in MiB.
pub const WRITE_NO_ROOM: &str = "There is not enough space in {path}: {need} MiB are needed and {free} MiB are free. Free some space (panpak gc deletes what no app uses any more), then try again.";
pub const WRITE_INSIDE: &str = "Something in it belongs to another account.";
pub const WRITE_NOT_INSTALLED: &str = "Nothing was installed.";
pub const WRITE_COMMAND: &str =
    "To put it right, copy this command into a terminal, then try again:";
/// A package file whose author has more than one set of data here.
pub const DATA_IN_USE: &str =
    "{app} uses the data in {path}. The same author has other data here: panpak data {id}";
/// `panpak remove --purge-data` of an app with a warning of its author: what stays.
pub const REMOVE_WARNING_KEPT: &str = "a warning: the author reported a serious problem in some versions, and Panpak will not install those again by mistake";
/// Said before a removal with the data.
pub const DOCUMENTS_STAY: &str = "{n} files that look like yours will stay here.";
pub const DOCUMENTS_STAY_ONE: &str = "1 file that looks like yours will stay here.";
pub const DOCUMENTS_STAY_MANY: &str = "The files that look like yours will stay here.";
/// Said before `panpak data clear`.
pub const DOCUMENTS_GO: &str = "{n} files that look like yours will be deleted too.";
pub const DOCUMENTS_GO_ONE: &str = "1 file that looks like yours will be deleted too.";
pub const DOCUMENTS_GO_MANY: &str = "The files that look like yours will be deleted too.";
/// What a deletion of the data leaves: files that a person may have saved in the private home of the app.
pub const DOCUMENTS_STAYED: &str = "{n} files that look like yours are still here.";
pub const DOCUMENTS_STAYED_ONE: &str = "1 file that looks like yours is still here.";
/// A removal that was interrupted, finished after the app was installed again or started from its file.
pub const DATA_STAYS_USED_AGAIN: &str = "The data of {id} was not deleted: the app was used again meanwhile. To delete it: panpak data clear --space {space} {id}";
// `panpak doctor`: the file that says whose the data of an app are could not be written, or is damaged.
pub const DOCTOR_OWNER: &str = "{name}: Panpak could not write down which app this data belongs to ({why}). The app works and its data is not touched. What to do: {how}";
pub const OWNER_WHY_DAMAGED: &str = "the file is damaged";
pub const OWNER_WHY_UNKNOWN: &str = "several attempts failed";
pub const DOCTOR_OWNER_FIX: &str = "run panpak doctor --fix";
pub const DOCTOR_OWNER_DISK: &str = "check that there is free disk space and that the folder {path} is yours, then run panpak doctor --fix";

/// The runtime folder of the session is in the home or below a folder that the app writes, so the view cannot make it (PANPAK-E3003). The first
/// line is what the notification of a start that did not happen shows (at most 200 characters with the code, in every language); the second says how.
pub const RUNTIME_DIR_NOT_FOR_VIEW: &str = "The folder of your session (XDG_RUNTIME_DIR) is in a place that apps can change, so Panpak cannot protect them. panpak doctor says how to move it.";
pub const RUNTIME_DIR_HOW: &str = "It is {path}. Set it to a folder outside your home that only you can open: on most systems it is /run/user/{uid}, made at login. Change it where it is set today (for example in a shell profile or a session script), then log out and back in.";
/// The sockets that a start makes in the folder of the app in the runtime folder do not fit in the 107 bytes of a socket path (PANPAK-E3004). The
/// first line is what the notification shows (at most 200 characters with the code, in every language); the second says how.
pub const SOCKET_PATHS_TOO_LONG: &str = "The sockets that Panpak makes for this app do not fit in 107 bytes: the path of the runtime folder of your session (XDG_RUNTIME_DIR) is too long.";
pub const SOCKET_PATHS_HOW: &str = "It is {path}. Set it to a shorter folder that only you can open: on most systems it is /run/user/{uid}, made at login. Change it where it is set today (for example in a shell profile or a session script), then log out and back in.";

// The icon that a package got, said when it is made.
pub const ICON_INSTEAD: &str = "The icon of {name} cannot be used: {why}. In its place: {icon}.";
pub const ICON_NEEDS: &str = "preparing it needs the package {package}. Install it and try again";
pub const ICON_UNREADABLE: &str = "its file cannot be read";
pub const ICON_IS_PNG: &str = "the PNG icon of the app";
pub const ICON_IS_INITIAL: &str = "an icon with its initial";
pub const ICON_PREPARED: &str = "Icon: prepared from the image of the app, a 512-pixel PNG.";
pub const ICON_AS_IT_IS: &str = "Icon: the PNG of the app, {side} pixels.";
pub const ICON_NONE: &str = "Icon: the app has none, so it gets one with its initial.";

/// Every message above, for the template of the translations and its test.
pub const ALL: &[&str] = &[
    RUNTIME_DIR_NOT_FOR_VIEW,
    RUNTIME_DIR_HOW,
    SOCKET_PATHS_TOO_LONG,
    SOCKET_PATHS_HOW,
    REMOVE_ASK,
    REMOVE_WHAT,
    REMOVE_KEPT,
    REMOVE_NO_DATA,
    REMOVE_OK_LABEL,
    REMOVE_CANCEL_LABEL,
    REMOVED_TITLE,
    REMOVED,
    REMOVED_KEPT,
    NOT_REMOVED_TITLE,
    NOTHING_REMOVED_TITLE,
    NO_DIALOG_TOOL,
    IS_OPEN,
    CANNOT_TAKE_BACK,
    PROTECTED_TITLE,
    PROTECTED_BODY,
    PROTECTED_LINE,
    PROTECTED_LINE_NET,
    PROTECTED_REPORTED,
    PROTECTED_NOT_ISOLATED_NOTE,
    PROTECTED_PARTIAL_NOTE,
    PROTECTED_LIST_NOT_ISOLATED,
    PROTECTED_LIST_REPORTED,
    PROTECTED_DOCTOR_NET,
    PROTECTED_DOCTOR_NOT_ISOLATED,
    PROTECTED_DOCTOR_REPORTED,
    PROTECTED_WAITS,
    LINKS_BLOCKED,
    MANY_PAGES,
    MANY_PAGES_BLOCKED,
    START_NEEDS_VIEW,
    START_WINDOW_NEEDS_VIEW,
    NO_VIEW_ASK,
    NO_VIEW_ASK_UNSIGNED,
    NO_VIEW_ASK_NO,
    NO_VIEW_ASK_PROMPT,
    NO_VIEW_ALLOWED,
    NO_VIEW_REFUSED,
    NO_VIEW_NOT_ASKED,
    START_REMOVED,
    START_LOCK_BUSY,
    NO_VIEW_ALLOW_NOT_CONVERTED,
    NO_VIEW_ALLOW_NEEDS_VIEW,
    NO_VIEW_DENIED,
    NO_VIEW_NOTHING_TO_DENY,
    DOCTOR_NO_VIEW_ALLOWED,
    DOCTOR_NO_VIEW_TO_ASK,
    OWN_SANDBOX_NOT_ACTIVE,
    OWN_SANDBOX_START_WITHOUT,
    OWN_SANDBOX_PERMISSION_TITLE,
    OWN_SANDBOX_PERMISSION_TEXT,
    OWN_SANDBOX_PERMISSION_BELOW,
    OWN_SANDBOX_ALLOW,
    INCOMPLETE_COPY_START,
    INCOMPLETE_COPY_WITHOUT,
    INCOMPLETE_COPY,
    OWN_SANDBOX_STARTED_WITHOUT,
    OWN_SANDBOX_ON,
    OWN_SANDBOX_OFF_BY_APP,
    OWN_SANDBOX_OFF_BY_APP_DETAIL,
    OWN_SANDBOX_OFF_BY_YOU,
    OWN_SANDBOX_OFF_BY_YOU_DETAIL,
    OWN_SANDBOX_PARTLY,
    OWN_SANDBOX_PARTLY_DETAIL,
    OWN_SANDBOX_NOT_ON,
    OWN_SANDBOX_NOT_ON_DETAIL,
    OWN_SANDBOX_OFF_BY_APP_OUTSIDE,
    OWN_SANDBOX_NOT_ON_OUTSIDE,
    OWN_SANDBOX_NOT_READ,
    OWN_SANDBOX_NO_PERMISSION,
    OWN_SANDBOX_NO_PERMISSION_DETAIL,
    OWN_SANDBOX_CONVERTED_BEFORE,
    OWN_SANDBOX_CLOSED_BY_PANPAK,
    OWN_SANDBOX_CLOSED,
    DOCTOR_OWN_SANDBOX_AVAILABLE,
    DOCTOR_OWN_SANDBOX_NOT_AVAILABLE,
    DOCTOR_OWN_SANDBOX_NO_VIEW,
    DOCTOR_OWN_SANDBOX_NO_USERNS,
    DOCTOR_OWN_SANDBOX_HELPER_MISSING,
    DOCTOR_OWN_SANDBOX_HELPER_NOT_LOADED,
    DOCTOR_OWN_SANDBOX_HELPER_NOT_ALLOWED,
    DOCTOR_HELPER_ALLOW,
    DOCTOR_HELPER_ACCOUNTS,
    DOCTOR_HELPER_GROUP,
    DOCTOR_HELPER_EVERY_ACCOUNT,
    DOCTOR_HELPER_GONE,
    FAST_START_OFF,
    INSPECT_START_LINE,
    FAST_START_FORGOTTEN,
    FAST_START_NOT_FORGOTTEN,
    PYC_FORGOTTEN,
    DOCTOR_LOADER_AT_TREE,
    DOCTOR_LOADER_AT_TREE_DETAILS,
    DOCTOR_SCOPE_SPLIT,
    DOCTOR_SCOPE_SPLIT_REOPEN,
    DOCTOR_SCOPE_SPLIT_LIMIT,
    DOCTOR_SCOPE_SPLIT_DETAILS,
    DOCTOR_SCOPE_SPLIT_WHY_FOREIGN,
    DOCTOR_SCOPE_SPLIT_WHY_REFUSED,
    DOCTOR_SCOPE_SPLIT_WHY_OTHER,
    UPDATE_NOW,
    PROTECTED_LIST,
    PROTECTED_LIST_NET,
    PROTECTED_DOCTOR,
    ASK_UPDATE,
    ASK_UPDATE_NEW,
    ASK_INTERNET,
    ASK_INTERNET_OFF,
    UPDATE_DIALOG_TITLE,
    UPDATE_DIALOG_OK,
    NOT_NOW,
    YES_NO,
    YES_WORDS,
    INTERNET_DIALOG_TITLE,
    INTERNET_RISK,
    INTERNET_ON_LABEL,
    INTERNET_OFF_DIALOG_TITLE,
    INTERNET_OFF_LABEL,
    INTERNET_ON_DONE,
    INTERNET_ON_NOW,
    INTERNET_OFF_DONE,
    INTERNET_NOT_NEEDED,
    ENDED_TITLE,
    ENDED_BODY,
    UPDATE_WAITS,
    UPDATE_FAILED,
    NO_DIALOG_FOR_PERMISSIONS,
    NO_DIALOG_FOR_INTERNET,
    NO_DIALOG_FOR_INTERNET_OFF,
    UPDATES_FROM,
    UPDATES_NONE,
    DOCTOR_SWITCH,
    KEY_CHANGED,
    KEY_RECOVERED,
    MENU_INTERNET_ON,
    MENU_INTERNET_OFF,
    NEEDS_CONFIRMATION,
    DEVICE_GAMEPAD,
    DEVICE_CAMERA,
    HOST_CANNOT_RUN,
    HOST_CANNOT_RUN_SESSION,
    HOST_GLIBC_FLOOR,
    BUILT_NEEDS_VIEW,
    HOST_FORCE_HINT,
    HOST_LINE,
    HOST_ARCH,
    HOST_ARCH_TODO,
    HOST_GLIBC_NEED,
    HOST_GLIBC_HAVE,
    HOST_GLIBC_TODO,
    HOST_KERNEL_NEED,
    HOST_KERNEL_HAVE,
    HOST_KERNEL_TODO,
    HOST_LANDLOCK_NEED,
    HOST_LANDLOCK_HAVE,
    HOST_LANDLOCK_NONE,
    HOST_LANDLOCK_TODO,
    HOST_DISPLAY,
    HOST_DISPLAY_NONE,
    HOST_DISPLAY_TODO,
    HOST_PORTALS_NEED,
    HOST_PORTALS_HAVE,
    HOST_PORTALS_TODO,
    HOST_BUS_NEED,
    HOST_BUS_HAVE,
    HOST_BUS_TODO,
    HOST_BUS_START_NOTE,
    HOST_SESSION_NOTE,
    HOST_FORCED_NOTE,
    HOST_FORCED_WARNING,
    DOMAIN_PUBLISHER,
    DOMAIN_CONFIRMED,
    DOMAIN_CONFIRMED_SUCCESSION,
    DOMAIN_SUCCESSION_NOT_CONFIRMED,
    DOMAIN_INSTALL_ONLY_IF,
    DOMAIN_NOT_CONFIRMED,
    DOMAIN_WHY_NO_DOMAIN,
    DOMAIN_WHY_OFF,
    DOMAIN_WHY_OFFLINE,
    DOMAIN_WHY_NOT_LISTED,
    DOMAIN_WHY_UNREACHABLE,
    DOMAIN_WHY_MALFORMED,
    DOMAIN_WHY_REDIRECT,
    DOMAIN_WHY_TOO_BIG,
    DOMAIN_CONTRADICTED_OTHER,
    DOMAIN_CONTRADICTED_REPLACED,
    DOMAIN_CONTRA_REFUSED_INSTALL,
    DOMAIN_CONTRA_REFUSED_UPDATE,
    DOMAIN_CONTRA_FORCED,
    DOMAIN_PRIVACY,
    DOMAIN_KEY_HIDDEN,
    NO_START_TITLE,
    ROLLBACK_INSTEAD_UNKNOWN,
    NEEDS_NEWER_TITLE_UNKNOWN,
    NEEDS_NEWER_BODY_UNKNOWN,
    DOCTOR_NEEDS_NEWER_UNKNOWN,
    FRONT_UPDATE_READY_UNKNOWN,
    FRONT_UPDATE_NOW,
    FRONT_UPDATE_NOW_UNKNOWN,
    FRONT_NEW_PERMISSIONS_UNKNOWN,
    UPDATE_ALL_READY_UNKNOWN,
    UPDATE_ALL_NEEDS_OK_UNKNOWN,
    UPDATE_ALL_NEEDS_NEWER_UNKNOWN,
    NO_START_BODY_UNKNOWN,
    NO_START_GO_BACK_UNKNOWN,
    ROLLBACK_DONE_UNKNOWN,
    ROLLBACK_FAILED_UNKNOWN,
    ROLLED_BACK_UNKNOWN,
    ROLLBACK_RUNNING_UNKNOWN,
    ROLLBACK_LATER_UNKNOWN,
    ROLLBACK_KEY_CHANGED_UNKNOWN,
    REPAIR_ASKS,
    REPAIR_NO,
    NO_START_BODY,
    NO_START_GO_BACK,
    NO_START_TRY_AGAIN,
    NOT_STARTED_TITLE,
    NOT_STARTED_EXIT,
    NOT_STARTED_CLOSED,
    NOT_STARTED_WHERE,
    NOT_STARTED_CRASH,
    NOT_STARTED_STOPPED,
    NOT_STARTED_DETAILS,
    IDENTITY_TITLE,
    IDENTITY_BODY,
    IDENTITY_RESTORE,
    IDENTITY_HIDE,
    IDENTITY_DONE_RESTORED,
    IDENTITY_DONE_HIDDEN,
    IDENTITY_FAILED,
    MENU_HIDDEN_LIST,
    DOCTOR_ENTRY_MISSING,
    DOCTOR_ENTRY_HIDDEN,
    DOCTOR_LAUNCHER_MISSING,
    ROLLBACK_DONE,
    ROLLBACK_FAILED,
    ROLLBACK_RUNNING,
    ROLLBACK_LATER,
    ROLLBACK_INSTEAD,
    ROLLED_BACK,
    ROLLBACK_NOTHING,
    ROLLBACK_KEY_CHANGED,
    UNSAFE_ASK,
    UNSAFE_ASK_SOME,
    UNSAFE_DONE,
    UNSAFE_NOTHING,
    UNSAFE_REFUSED,
    OWN_PROGRAMS_ASK,
    OWN_PROGRAMS_DONE,
    OWN_PROGRAMS_UNDONE,
    FULL_ACCESS_GIVEN,
    FULL_ACCESS_REFUSED,
    FULL_ACCESS_NEXT_START,
    FULL_ACCESS_NOT_POSSIBLE,
    FULL_ACCESS_PAGES,
    FULL_ACCESS_NO_FILES,
    FULL_ACCESS_CONVERT,
    FULL_ACCESS_WILL_ASK,
    FULL_ACCESS_HOW,
    FULL_ACCESS_ASK,
    FULL_ACCESS_ASK_WHAT,
    FULL_ACCESS_BY_DOMAIN,
    FULL_ACCESS_BY_NOBODY,
    FULL_ACCESS_CONVERTED,
    FULL_ACCESS_ASK_NO,
    FULL_ACCESS_BUTTON_NO,
    FULL_ACCESS_BUTTON_YES,
    FULL_ACCESS_PROMPT,
    FULL_ACCESS_NOT_ASKED,
    FULL_ACCESS_NOT_ASKED_HOW,
    FULL_ACCESS_HAS_NOT,
    FULL_ACCESS_TO_GIVE,
    FULL_ACCESS_LIST,
    SECURITY_WAITS,
    SECURITY_WAITS_HOW,
    OWN_PROGRAMS_PROTECTED,
    OWN_PROGRAMS_NOT_CONVERTED,
    OWN_PROGRAMS_BY_PACKAGE,
    OWN_PROGRAMS_BY_PACKAGE_UNDO,
    DATA_ASK,
    DATA_NONE_HERE,
    DATA_CHOICE,
    DATA_CHOICE_KEY,
    DATA_CHOICE_USE,
    DATA_CHOICE_SCRATCH,
    DATA_OTHER_KIND,
    DATA_WHO_DOMAIN,
    DATA_WHO_UNKNOWN,
    DATA_TO_CONVERTED,
    NOTES_NEWER,
    NOTES_DAMAGED,
    NOTES_UNREADABLE,
    NOTES_NO_START,
    NOTES_CANNOT,
    NOTES_NOTHING,
    NOTES_NO_ANSWER,
    NOTES_INSTALL,
    NOTES_REMOVE_FIRST,
    NOTES_ASK,
    NOTES_SCRATCH,
    WRITE_CANNOT,
    WRITE_NOT_YOURS,
    WRITE_RIGHTS,
    WRITE_LINK,
    WRITE_READ_ONLY,
    WRITE_NO_ROOM,
    NO_SUDO,
    WRITE_INSIDE,
    WRITE_NOT_INSTALLED,
    WRITE_COMMAND,
    NOTES_DATA_STAY,
    NOTES_QUESTION,
    DATA_IN_USE,
    REMOVE_WARNING_KEPT,
    DOCUMENTS_STAY,
    DOCUMENTS_STAY_ONE,
    DOCUMENTS_STAY_MANY,
    DOCUMENTS_GO,
    DOCUMENTS_GO_ONE,
    DOCUMENTS_GO_MANY,
    DOCUMENTS_STAYED,
    DOCUMENTS_STAYED_ONE,
    DATA_STAYS_USED_AGAIN,
    DOCTOR_OWNER,
    OWNER_WHY_DAMAGED,
    OWNER_WHY_UNKNOWN,
    DOCTOR_OWNER_FIX,
    DOCTOR_OWNER_DISK,
    NEEDS_NEWER_TITLE,
    NEEDS_NEWER_BODY,
    DOCTOR_NEEDS_NEWER,
    DOCTOR_NEEDS_LEVELS,
    DOCTOR_STORE_COPY_NEWER,
    DOCTOR_NO_LIBC,
    FAMILY_GLIBC_SYSTEM,
    FAMILY_ENCHANT_SYSTEM,
    FAMILY_ENCHANT_PACKAGE_COPY,
    ENCHANT_WHY_SYSTEM_DEFINES_ASKED,
    ENCHANT_WHY_SYSTEM_LACKS_ASKED,
    ENCHANT_WHY_NO_SYSTEM_COPY,
    FAMILY_GLIBC_SYSTEM_CARRIES,
    FAMILY_GLIBC_PACKAGE,
    FAMILY_GLIBC_UNKNOWN,
    FAMILY_GLIBC_FILE,
    FAMILY_WAYLAND_SYSTEM,
    FAMILY_WAYLAND_PACKAGE_COPY,
    FAMILY_GLIB_SYSTEM,
    FAMILY_GLIB_PACKAGE_COPY,
    GLIB_WHY_NO_SYSTEM_COPY,
    GLIB_WHY_SYSTEM_LACKS_MEMBER,
    WAYLAND_WHY_PACKAGE_HAS_MORE,
    WAYLAND_WHY_SYSTEM_HAS_ALL,
    WAYLAND_WHY_ONLY_THIS_SIDE,
    WAYLAND_WHY_BOTH_OR_NEITHER,
    WAYLAND_WHY_PREFER_HOST,
    WAYLAND_WHY_NO_SYSTEM_COPY,
    DOCTOR_GLIBC_FAMILY,
    DOCTOR_GLIBC_FAMILY_MANY,
    VIEW_TO_GET_IT,
    VIEW_REMEDY_MISSING,
    PROXY_REMEDY_MISSING,
    SOUND_LATE_TITLE,
    SOUND_LATE_BODY,
    SOUND_FILTER_BODY,
    DROP_REFUSED_TITLE,
    DROP_SYSTEM,
    DROP_HIDDEN,
    DROP_PROGRAM_DATA,
    DROP_PATH,
    DROP_HOME,
    DROP_MAIN,
    DROP_WIDE,
    DROP_HOLDS,
    DROP_HERE,
    DROP_LINK,
    DROP_DOC_OLD,
    DROP_NOT_RECEIVED,
    DROP_WHY_HOME,
    DROP_WHY_USER,
    DROP_WHY_SESSION,
    DROP_WHY_TOO_MANY,
    DROP_WHY_NO_FOLDERS,
    DROP_WHY_GONE,
    DROP_WHY_PORTAL,
    DROP_WHY_OPEN,
    DROP_WHY_MOVED,
    VIEW_REMEDY_USERNS,
    VIEW_REMEDY_FAILED,
    VIEW_REMEDY_REFUSED,
    VIEW_APPARMOR_STEPS,
    VIEW_APPARMOR_DETAILS,
    VIEW_APPARMOR_OTHER,
    VIEW_APPARMOR_OFF,
    HOW_SOURCE,
    HOW_SYSTEM,
    HOW_PAGE,
    HOW_SOURCE_LINE,
    HOW_SYSTEM_LINE,
    HOW_PAGE_LINE,
    UPDATE_ALL_START,
    UPDATE_ALL_UPDATED,
    UPDATE_ALL_READY,
    UPDATE_ALL_UP_TO_DATE,
    UPDATE_ALL_NEEDS_OK,
    UPDATE_ALL_NEEDS_NEWER,
    UPDATE_ALL_NO_UPDATES,
    UPDATE_ALL_ERROR,
    UPDATE_ALL_SUMMARY,
    UPDATE_ALL_PERMISSIONS,
    UPDATE_ALL_PERMISSIONS_LINE,
    UPDATE_ALL_NEWER,
    UPDATE_ALL_RETRY,
    UPDATE_ALL_NO_ID,
    UPDATE_ALL_NO_ACCEPT,
    UPDATE_ALL_NO_DOWNGRADE,
    UPDATE_ALL_NO_SWITCH,
    UPDATE_ALL_NO_FORCE_HOST,
    UPDATE_ALL_NO_DESPITE,
    TMP_FULL_SHARED,
    TMP_FULL_OWN,
    FRONT_PROTECTED,
    FRONT_LESS_PROTECTED,
    FRONT_NOT_PROTECTED,
    STEP_CHECK,
    STEP_DOWNLOAD,
    STEP_PREPARE,
    STEP_APPLY,
    OPERATION_CANCELLED,
    OPERATION_CURRENT,
    OPERATION_UPDATED,
    OPERATION_UPDATED_UNKNOWN,
    OPERATION_REMOVED,
    OPERATION_REMOVED_ONLY,
    DOCUMENTS_KEPT,
    STEP_ASK,
    ASK_NOT_SHOWN,
    ASK_REMOVE_DATA,
    ASK_REMOVE_DATA_UNCOUNTED,
    ASK_REMOVE_OK,
    DATA_STAYS_WHOSE,
    OPERATION_REMOVED_DATA,
    REMOVE_CHANGED,
    APART_FROM,
    APART_DAY,
    APART_DAY_YEAR,
    APART_DAY_TIME,
    APART_TODAY,
    APART_TODAY_TIME,
    MONTHS[0],
    MONTHS[1],
    MONTHS[2],
    MONTHS[3],
    MONTHS[4],
    MONTHS[5],
    MONTHS[6],
    MONTHS[7],
    MONTHS[8],
    MONTHS[9],
    MONTHS[10],
    MONTHS[11],
    OPERATION_OFFER_CHANGED,
    WINDOW_WAIT,
    ALREADY_DOWNLOADING,
    WINDOW_CHECKED,
    CHECK_FAILED_TITLE,
    FAILED_TITLE,
    FAILED_TITLE_UNKNOWN,
    FAILED_NETWORK,
    FAILED_NETWORK_UNKNOWN,
    FAILED_TEXT,
    FAILED_TEXT_UNKNOWN,
    FAILED_SPACE,
    FAILED_SPACE_UNKNOWN,
    FAILED_BUSY,
    FAILED_NOT_INSTALLED,
    KEY_LOST_TITLE,
    KEY_LOST_TEXT,
    GO_BACK_FAILED_TITLE,
    REMOVE_FAILED_TITLE,
    REMOVE_FAILED_TEXT,
    REMOVE_PARTLY_TITLE,
    REMOVE_PARTLY_TEXT,
    LATE_TITLE,
    LATE_TITLE_UNKNOWN,
    LATE_TEXT,
    MADE_CONFIRMED,
    MADE_NOT_CONFIRMED,
    MADE_APPIMAGE,
    MADE_FROM,
    FRONT_VERSION_BY_HAND,
    KNOW_LIMITED,
    KNOW_PROGRAMS,
    KNOW_STARTS,
    KNOW_CONTROLS,
    KNOW_SOUND,
    KNOW_FILES,
    KNOW_MIGHT,
    KNOW_ALWAYS,
    KNOW_X11,
    KNOW_X11_TEXT,
    KNOW_MORE,
    FULL_ACCESS_TERMINAL,
    FULL_ACCESS_TERMINAL_WHY,
    FULL_ACCESS_APP,
    FULL_ACCESS_APP_WHY,
    FULL_ACCESS_WITHOUT,
    REFUSED_TITLE,
    REFUSED_TITLE_UNKNOWN,
    REFUSED_TRUST,
    REFUSED_TRUST_UNKNOWN,
    REFUSED_VERSION,
    REFUSED_VERSION_UNKNOWN,
    REFUSED_NOT_SIGNED,
    REFUSED_NOT_NEXT,
    REFUSED_CAUSE,
    REFUSED_CALM,
    REFUSED_GO_ON,
    FRONT_REFUSED,
    FRONT_REFUSED_VERSION,
    FRONT_HOST_CHANGED,
    FRONT_KEY_CHANGED,
    SIZE_MB,
    SIZE_GB,
    FRONT_DOES_NOT_START,
    FRONT_PROTECTED_MODE_NO_INTERNET,
    FRONT_PROTECTED_MODE,
    FRONT_CURRENT,
    FRONT_YOURSELF,
    FRONT_VERSION,
    FRONT_VERSION_CURRENT,
    FRONT_UPDATE_READY,
    FRONT_UPDATE_ASKS,
    FRONT_UPDATES_BY_HAND,
    FRONT_UPDATES_OFF,
    FRONT_UPDATES_NOT_YET,
    FRONT_UPDATES_BY_ITSELF,
    FRONT_PREVIOUS,
    FRONT_GO_BACK,
    FRONT_NEW_PERMISSIONS,
    FRONT_SEE,
    FRONT_PARTS_MISSING,
    MUST_UPDATE,
    MUST_UPDATE_OPEN,
    MUST_UPDATE_WHY,
    MUST_UPDATE_NO_INTERNET,
    FRONT_VERSION_UNKNOWN,
    FRONT_PREVIOUS_UNKNOWN,
    FRONT_GO_BACK_UNKNOWN,
    PROTECTION_NOT_HERE,
    PROTECTION_DOES_NOT_OPEN,
    PROTECTION_WILL_ASK,
    PROTECTION_OFF,
    PROTECTION_OFF_SINCE,
    PROTECTION_LIMITED,
    PROTECTION_PARTIAL,
    PROTECTION_ON,
    PROTECTION_ON_ALLOWED,
    PROTECTION_LINE,
    DATE,
    PROTECTION_WHY,
    PROTECTION_OLD_KERNEL,
    FRONT_CANNOT_HERE,
    FRONT_CANNOT_LESS,
    ICON_INSTEAD,
    ICON_NEEDS,
    ICON_UNREADABLE,
    ICON_IS_PNG,
    ICON_IS_INITIAL,
    ICON_PREPARED,
    ICON_AS_IT_IS,
    ICON_NONE,
];
