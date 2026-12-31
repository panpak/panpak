# When updates are checked, downloaded and applied

This page is for the person who uses Panpak. The rules for implementers are in PANPAK-FORMAT.md section 6.6 and 6.7.

## Short version

- An app checks for an update **once a day**, in the background, at the lowest CPU priority and with idle disk priority. The check starts 20 s after the app starts, or when the last copy of the app ends. It never delays the start of the app and never changes the version that is running.
- An app in **protected mode** (its author reported a serious problem in the version you have) looks for the fix **at every start**, at once, but not more than once every 10 minutes (one hour after a fix that was downloaded and could not be put in place). If the disk is full, a notification says so. Panpak looks for it, not the app, so the app needs no internet for this.
- A new version is **downloaded and checked** (signature and pinned key) when the check finds one. Nothing is asked at this point.
- The new version is **applied when the app is closed** and no copy of it is running. The next start is the new version.
- A version that asks for **new permissions**, or that can do more than the one you have (for example it no longer protects its web pages), is not applied by itself. It waits until you accept it (`panpak update <id>` or the "Update now" window). When it also fixes a security problem
  you get one notification for that version: "A security fix for {name} is waiting for your answer.", with the command that updates it.
- A start never waits for the network.
- A version that **needs a newer Panpak** is not installed: the app keeps working at its version. You get one notification for that version, with how to update
  Panpak, and `panpak doctor` says it. The check comes back in a week, or as soon as Panpak is updated; on the next day when the
  notification could not be shown.

## What this means in practice

An app that is started twice in a day can be a new version at the second start without a command from you: the first start did the check, and the end of that start applied the update. `panpak list` shows the version that is installed now.

The same job also reads a part of the installed files each day (64 MB by default, in the order of the signed index) to find damaged files, and repairs them when the app is not running. It leaves the memory cache as it found it: what it reads leaves the cache chunk by chunk, so it does not push out what your apps use.

## Updating every app now

`panpak update --all` checks every installed app, one after the other, and says one line for each. An app whose libraries leave symbols undefined also gets the warning of the runtime (PANPAK-FORMAT.md §7, rule 4), with its name:

```text
Checking 4 apps for updates…
Notes: updated 1.2 → 1.3
Paint: version 5.1 is ready; it starts the next time you open Paint
Mail: not updated: version 3.0 can do more: it needs your yes
Maps: up to date (2.4)
Updated: 2. Up to date: 1. Need your OK: 1. Errors: 0.
The new versions of these apps can do more: they need your yes. Check them one at a time with:
  Mail 2.9 → 3.0: panpak update org.example.Mail
```

- When Panpak is already downloading the update of the app, `panpak update` says so and waits for it. Ctrl+C stops the wait, not the download.
- An app that is running is not changed: its new version is downloaded and starts the next time you open it.
- A version that asks for **new permissions**, or that can do more than the one you have, is downloaded and waits. `--all` never accepts permissions: you check them one app at a time with
  `panpak update <id>`, which shows what the new version asks for. `--all --accept-new-permissions` is refused, and so are `--allow-downgrade`,
  `--switch-channel`, `--force-host` and `--despite-domain-mismatch`: they are choices for one app.
- A version that needs a newer Panpak, an app without an update address, or an error on one app does not stop the others. The summary says which apps to
  try again.
- `--stage` downloads and checks every new version but applies none: each one starts the next time its app starts.
- The exit status is 1 when the update of an app failed, and 0 otherwise. An app that waits for your OK is not a failure.

## Looking for updates by hand

"Check for updates" in the menu of the Panpak app asks for every app that updates itself, one after the other, and downloads what is new. The search itself puts nothing in place: the apps with a new version get "Update", and the version also starts the next time that you open the app, as any other. It is for apps that you have not opened for a long time, and for
people who turned the automatic updates off: for them a version that was found this way starts only after they press "Update". When the app is open "Update" does not touch it: the version starts the next time.

A server has 10 seconds for each thing that it is asked before the download. One that gives no answer is not asked again for its other apps, and the search goes on with the others.

## Turning it off

- `panpak config set background.updates false` turns the check off for every app, also in protected mode. Updates then come only when somebody asks: `panpak update <id>`, or the Panpak app.
- `panpak config set background.verify_mb 0` turns the daily reading of files off.
- The environment variable `PANPAK_NO_BACKGROUND=1` keeps the stub from starting the job at all (for measures and tests).

## Languages

- An update downloads only the translations of the languages that the app has: yours (from the session, the system and your account) and English.
- When you start to use another language, the daily job adds its translations when no copy of the app runs, from the update address of the app
  (not when `background.updates` is off).
  `panpak repair <app-id>` does it at once.
- `panpak config set translations.languages "it;de"` chooses the languages instead; `"*"` keeps every one, `default` goes back to yours.
  PANPAK-FORMAT.md §7.8.

## Where the state is

`~/.local/share/panpak/apps/<id>/update-state` holds the time of the last and of the next check, of the last search in protected mode, and what the job found. The file is plain text.
