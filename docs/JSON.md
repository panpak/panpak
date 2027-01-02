# The JSON contract of `panpak`

For a front end, such as the Panpak app, and for scripts. A front end reads these documents and shows them; it does not read the store, it puts no sentence together, and it does not
give a meaning to a key that it does not know. Status: version 1, before the first beta. Until the beta one version is spoken at a time; from the beta on, the last two.

## Asking

- `panpak <command> --json=1 …`. `--json` alone asks for the version that this panpak speaks.
- Standard output has one document, on one line, and nothing else (an operation has more: see below). Standard error has the text for people, as without the option, and is not part of the contract; an operation writes nothing there.
- The exit status is the one of [ERRORS.md](ERRORS.md): 0 when the command did what was asked, 1 with an error.
- The texts are in the language of the environment (`lang` says which one). Keys and field names never change with the language. Not translated yet: some error texts and most `problems` of an app.
- The window of Panpak asks through a channel (PANPAK-FORMAT.md §9.11), which takes a part of these commands. `update` of the window itself is taken with any version of the contract, and answers in the one that this panpak speaks:
  a window that is too old can always be updated.
- `update`, `rollback` and `remove` run one at a time for each person: another one gets an error of the class `busy`.
- A file name goes after `--`; without it the argument is the id of an app, also when a file has that name.
- **No option that answers in the place of the person goes with `--json`** (`--yes`, `--trust-first-key`, `--accept-new-permissions`, …). The rule is a list of what is allowed, so an option added
  later is refused too (`PANPAK-E5012`). `--allow-insecure-http` goes with it: it answers nothing, and only lets an address of this computer itself be asked without TLS, for tests.

## The envelope

```json
{ "panpak_json": 1, "panpak": "0.1.0", "lang": "it", "data": { } }
{ "panpak_json": 1, "panpak": "0.1.0", "lang": "it", "error": { "code": "PANPAK-E2004", "class": "not_installed", "text": "…", "technical": "PANPAK-E2004: …", "retry": false } }
```

`class` says what kind of trouble it is: `file`, `trust`, `system`, `network`, `offline` (only of `check`: a server did not answer, and this computer has no way to other networks), `busy`, `opening` (only to the window of Panpak: the start before of the same app is not done, its questions included), `space`, `not_installed`, `version`, `newer_panpak`, `not_confirmed`, `usage`, `contract`, `not_available`, `internal`.
A version of the contract that is not spoken gives `"panpak_json": 0`, the code `PANPAK-E5010` and `supported: { min, max }`, in every version. A panpak from before this contract writes no document:
read that as "too old".

## The commands

| Command | `data` | Example |
|---|---|---|
| `version` | `json` (`min`, `max`), `features` (the commands that have a document), `how_to_update` (a line: how this panpak is updated, for a front end that needs a newer one). **Its form never changes, in any version** | [version](../conformance/json/version.json) |
| `list` | `summary`, `waiting` (how many apps wait for an answer), `protection`, `apps` | [list](../conformance/json/list.json) |
| `inspect <id>` | `app` (as in the list), `permissions`, `key_fingerprint`, `programs_not_working`, `modules_not_available`, `families`, `identity_problem`, `menu_hidden`, `sbom_coverage` | [inspect-app](../conformance/json/inspect-app.json) |
| `inspect -- <file>` | the same; `app` is `null` | [inspect-file](../conformance/json/inspect-file.json) |
| `icon <id>` | the picture that the menu shows: `type` and `data`, in base64. `image/png` is the icon of the app, checked; `image/svg+xml` is only the initial that Panpak draws when the app has no icon, or none that can be used: never an SVG of a file or of a package. A front end that does not know a type shows a generic icon | [icon](../conformance/json/icon.json) |
| `sizes <id>` | `app`, `data`, `cache`: what the files of the app (every version that is kept, a file that two of them share counted once; files that other apps have too are counted in each), its settings and data, and what it can make again take on the disk, each with `bytes` and `text`. It reads every folder of the app, so it is apart from `inspect` | |
| `start <id>` | an operation: the app was started on its own, and goes on when the front end is closed. It says nothing about how the start ends | |
| `check <id>` | an operation: a new version is looked for now, also with the automatic updates off, and downloaded; it is never put in place. After it the list has an `updates.offer` when there is one | |
| `update <id> [<offer>]` | an operation: the new version is looked for, downloaded and installed. With an `offer` (`updates.offer` of the list) that version enters and no other, and nothing is asked of the network | |
| `rollback <id>` | an operation: back to the version of `previous`. **It does not ask**: a front end MUST ask the person first | |
| `remove <id>` | an operation: the app goes, its settings and data stay. **It does not ask**: a front end MUST ask the person first | |
| `ask-remove <id>` | an operation: asks the person in a window of the installed Panpak app, always, and removes the app after a yes; whether the data go too is said there. `asked` is the phase after the window appeared, `unanswered` the end of a no. `documents` is true beside a `done` when files of the person stayed and `show-documents` opens their folder | |
| `show-documents <id>` | opens, in the file manager of the desktop, the folder of the files that look like the person's of an app that is not installed: the ones that stayed when it was removed, or of an app that was only opened from its file. Nothing says where it is. An error for an app that is installed or open, when there are no such files, and when there is data of that id in more than one place | |
| `verify <id>` | `ok`, `files`, `bytes`, `modified`, `extra`; the exit status is 1 when `ok` is false | [verify](../conformance/json/verify.json) |
| `protected [<id>]` | `protected` for one app (`null`: not in protected mode; an app that is not here is an error), or `apps` and `unreadable`: the ids whose record cannot be read, so the answer is not known | [protected](../conformance/json/protected.json), [an app in the mode](../conformance/json/protected-app.json) |

### An operation

`start`, `check`, `update`, `rollback`, `remove` and `ask-remove` write one envelope for each line. `data.event` is `progress` or `end`; the last line is an `end` or an `error`, and there is none after it.

```json
{ …, "data": { "event": "progress", "phase": "download", "text": "Downloading it", "done": 1200, "total": 5000, "cancellable": true } }
{ …, "data": { "event": "end", "result": "done", "text": "Audacity was updated to version 3.7.4." } }
```

- `phase` (open list): `check`, `download`, `prepare`, `apply`. `done` and `total` are bytes, only in a download; they never go back. `version` is beside them once the signature was checked, for a version that says one.
- `result` (open list): `started`; `done`; of `check`, `current` (nothing new) and `ready` (the version is here and waits for `update`); `staged` (a copy of the app is open: the version starts the next time that the app is opened); `cancelled` (the installed version stays, and what was downloaded stays for the next time; the exit status is
  0. What Panpak learned of the app meanwhile is kept, such as a serious problem that its author reported in the installed version: read the list again); `unanswered` (the version asks for something that the person did not accept: it waits, and nothing was changed).
- **To cancel**, write the line `cancel` on standard input. It is honoured while `cancellable` is true, and ignored from the point where the new version is put in place; the last line says which. The end of standard input is not a cancel.
- An operation that began goes on when the front end is closed, or does not read. A stream that ends with neither an `end` nor an `error` (the program was killed) says nothing about the result: read the list again.
- An operation asks the person nothing on the terminal. `start` may open a dialog of its own, as from the menu.
- Every `error` of `check`, `update`, `rollback`, `remove` and `ask-remove` has a `title` and a `text` for the person, in their language, except a mistake of the front end itself (the classes `usage` and `contract`). `text` says what happened when Panpak has a sentence for it (the network, a full disk, an open app, and for an update a damaged record of the author's key), and else only which version stays; the message of the command line is in `technical`. A package that was refused (the codes of `updates.refused`; a trouble of this computer can have the same code) has a `detail` too, the explanation behind "Show details". The `title` names the new version only when its
  signature was checked. `retry` says whether trying again makes sense: a front end offers no "Try again" when it is false. It is false too when the error came after another version was already in place, or after the installed one was taken away: the `title` then says so.

### An app

- `name` is the id when the app has no name, or one with nothing to see in it. `apart` is null, or, when another installed app has the same one, whatever the case and the spaces, words that tell this one from the others, for a front end to show below the name. They are the domain that confirms the author, or where the updates come from, or, when these are equal or missing, the day of the install, with the time if the day is equal too, and the seconds if the minute is. The address of the updates is what the package declares: it tells two apps apart and proves nothing about who made one.
- `version` is empty, and `version_text` says "Unknown version", for an app converted from an AppImage that says no version. `updates.ready`, `previous.version`, the `version` of `verify` and `update.version` of `protected` are empty in the same case; the
  texts beside them then name no version.
- There is no icon in it: `icon <id>` has one for every app that has a folder in the store, also one that is not whole. There is never a path: an isolated front end does not see the store.
- `status`: `ok`, `incomplete` (`problems` says why: one sentence for the person when all that is wrong is that parts of the app are missing; else the messages of the command line, for example that it was made with a newer Panpak), `data-only` (only the data of an app that was removed: no version, no lines, and it is not counted in `summary`).
- `lines`: what to show under the name, in order, each with a `key` and a `text`. "Up to date" (`current`) is there only when Panpak checked, and "Manual update" (`by_hand`) when it cannot
  check this app.
- `sound`: for an app that is open and asked for sound without getting it, a sentence to show in its page, not in the list: that there is no sound here now, or that the app has to be closed and opened again to have it. Else `null`.
- `updates`: `state` is `current`, `ready` (it starts the next time the app is opened), `waits_for_you`, `needs_newer_panpak`, `not_checked`, `off`, `older` (a newer version was seen on this computer: the
  person went back to this one, for example), `unknown` (the last checks failed or refused a package, the version cannot be read, or its author reported a problem in it), `none`; `text` says how the
  app is updated, or for `ready` which version is ready (`now`) or starts the next time.
- `updates.offer`: only while a version is `ready`; what `update` takes. It names that version and the installed one: when either changes, `update` refuses it (class `busy`), and the list is read again.
- `updates.now`: whether there is something to press: `update` puts that version in place at once. With a copy of the app open it is false, since the version starts by itself the next time that the app is opened; but true for one that was found by `check` with the automatic updates off, which does not: `update` then ends with `staged`, the open copy is not touched, and the version starts the next time.
- `updates.why`: for an app in protected mode whose update is ready and asks for nothing: why this version has to be updated, and that the app works without the internet meanwhile, only where that is true (never while a copy is open: it may have the internet still). Its line has the key `must_update`. Else empty.
- `updates.refused`: the last check found a package that is not of the author of the app (`PANPAK-E1001`, `E1004`, `E1005`), or that does not continue this version (`PANPAK-E4004`, `E4006`): `code`, `date` (seconds since 1970), `title`, `text`, `detail` (two paragraphs), `why` (the reason alone), `calm` (the sentence that starts the second paragraph: there is nothing to do). `null` after a check that
  ended well. An update that failed because of the network leaves no trace here: only its own `error` says it.
- `updates.changes`: the last change of each kind that the author made since the app was installed on this computer, in rows with a `key` and a `text`: `host` (the updates come from another address), `key` (the key that signs the app).
- `made`: who made the app, as far as Panpak knows (`text`: a site confirmed it at the install, or nobody did), and where its new versions come from (`from`, empty for none).
- `full_access`: only while an app that asks for it has the full access that the person gave: `title` and `text` say so, `without` what changes when it is taken back; else `null`. An app that has it opens
  without the protection of Panpak.
- `previous`: the version that `rollback` would bring back, by the rules of `rollback`, but not whether the app is open now (then `rollback` is refused, `PANPAK-E2002`); `null` when it would refuse, when it would not bring an earlier
  version, or while the app changes its key.
- `own_programs`: whether the app may start the programs that it wrote (PANPAK-FORMAT.md §3.1.8): `"off"` or `"on"` for a converted app (the choice of the person, `panpak allow-own-programs`), `"package"` when
  the package asks for it, `null` for an app that is not converted and does not ask. A choice holds from the next start; in protected mode (`protected` is not `null`), after the update.
- `waiting`: what needs an answer of the person, with the `actions` that there are.

### An action

`{ "label": "Go back to 3.7.3", "run": ["rollback", "org.example.app"] }`. `run` is a command of a closed list (`start`, `update`, `rollback`, `remove`, `fix`) and one app id, never an option. A front end MUST check both and
pass them as separate arguments, never through a shell. An action whose command is not in `features` is not available yet.

### Permissions

`permissions` of `inspect`, for an installed app and for a file:

- `protection`: the protection of the app on this computer. `text` is the state and `note` a line below it, empty when there is nothing more to say. `key`: `on` (`note` says so when the person allowed the
  app to open without it where a computer has none), `limited` (a permission can get around the protection), `partial`, `off`, `asks`, `does_not_open`. The worst that holds.
- `can`: rows, each with `title` (a name in few words; empty for a normal row), `text`, `detail` (the long explanation) and `more` (the words of the link that opens it). First the normal ones, then the warnings; among the warnings first those that say why the protection is `limited`. For an installed app the rows do not say again what the `text` of `limited` in `know` says. An app with X11 always has the row `x11`. For an app that opens without
  the protection on this computer the first row says so.
- `know`: what a person should know of an app that opens protected, empty for most: a line with the `key` `limited` (why a permission can get around the protection: the first reason
  that holds; `detail` has them all) and one with `x11`. `title` is a sentence to show in bold, `text` follows it, `detail` is the long explanation and `more` the words of the link that opens it.
- `cannot`, and `note`, which says what `cannot` holds for; it is empty when `cannot` is.

## What a front end can count on

- Within a version only additions are made: fields, commands, and values of the open lists. A reader ignores what it does not know, and shows the `text` beside a key that is new to it.
- Closed lists (a new value is a new version): `status`, the `level` of a permission (`normal`, `attention`, `high`, `very-high`), the first element of `run`.
- A text that comes from a package (a name, a version, a host) has no control character and none that changes the direction of the text, and has at most 300 characters. It is still text
  of a third party: a front end shows it as plain text, never as markup.
- The home of the person is written `~` in the error texts.

`panpak/tests/json.rs` makes the documents with the real program and compares them with the examples in `conformance/json/`, which a front end can be tested against.
