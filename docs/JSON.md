# The JSON contract of `panpak`

For a front end, such as the Panpak app, and for scripts. A front end reads these documents and shows them; it does not read the store, it puts no sentence together, and it does not
give a meaning to a key that it does not know. Status: version 1, before the first beta. Until the beta one version is spoken at a time; from the beta on, the last two.

## Asking

- `panpak <command> --json=1 …`. `--json` alone asks for the version that this panpak speaks.
- Standard output has one document, on one line, and nothing else. Standard error has the text for people, as without the option; it is not part of the contract.
- The exit status is the one of [ERRORS.md](ERRORS.md): 0 when the command did what was asked, 1 with an error.
- The texts are in the language of the environment (`lang` says which one). Keys and field names never change with the language. Not translated yet: some error texts and the `problems` of an app.
- A file name goes after `--`; without it the argument is the id of an app, also when a file has that name.
- **No option that answers in the place of the person goes with `--json`** (`--yes`, `--trust-first-key`, `--accept-new-permissions`, …). The rule is a list of what is allowed, so an option added
  later is refused too (`PANPAK-E5012`).

## The envelope

```json
{ "panpak_json": 1, "panpak": "0.1.0", "lang": "it", "data": { } }
{ "panpak_json": 1, "panpak": "0.1.0", "lang": "it", "error": { "code": "PANPAK-E2004", "class": "not_installed", "text": "…", "technical": "PANPAK-E2004: …", "retry": false } }
```

`class` says what kind of trouble it is: `file`, `trust`, `system`, `network`, `busy`, `space`, `not_installed`, `version`, `newer_panpak`, `not_confirmed`, `usage`, `contract`, `not_available`, `internal`.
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
| `start <id>` | `started`: the app was started on its own, and goes on when the front end is closed. It says nothing about how the start ends | |
| `verify <id>` | `ok`, `files`, `bytes`, `modified`, `extra`; the exit status is 1 when `ok` is false | [verify](../conformance/json/verify.json) |
| `protected [<id>]` | `protected` for one app (`null`: not in protected mode; an app that is not here is an error), or `apps` and `unreadable`: the ids whose record cannot be read, so the answer is not known | [protected](../conformance/json/protected.json), [an app in the mode](../conformance/json/protected-app.json) |

### An app

- `name` is the id when the app has no name, or one with nothing to see in it.
- `version` is empty, and `version_text` says "Unknown version", for an app converted from an AppImage that says no version. `updates.ready`, `previous.version`, the `version` of `verify` and `update.version` of `protected` are empty in the same case; the
  texts beside them then name no version.
- There is no icon in it: `icon <id>` has one for every app that has a folder in the store, also one that is not whole. There is never a path: an isolated front end does not see the store.
- `status`: `ok`, `incomplete` (`problems` says why: for example its files are missing, or it was made with a newer Panpak), `data-only` (only the data of an app that was removed: no version, no lines, and it is not counted in `summary`).
- `lines`: what to show under the name, in order, each with a `key` and a `text`. "Up to date" (`current`) is there only when Panpak checked, and "Manual update" (`by_hand`) when it cannot
  check this app.
- `updates`: `state` is `current`, `ready` (it starts the next time the app is opened), `waits_for_you`, `needs_newer_panpak`, `not_checked`, `off`, `older` (a newer version was seen on this computer: the
  person went back to this one, for example), `unknown` (the last checks failed, the version cannot be read, or its author reported a problem in it), `none`; `text` says how the
  app is updated.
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
- `can`: rows, each with `title` (a name in few words; empty for a normal row), `text`, `detail` (the long explanation) and `more` (the words of the link that opens it). First the normal ones, then the warnings; among the warnings first those that say why the protection is `limited`. An app with X11 always has the row `x11`. For an app that opens without
  the protection on this computer the first row says so.
- `cannot`, and `note`, which says what `cannot` holds for; it is empty when `cannot` is.

## What a front end can count on

- Within a version only additions are made: fields, commands, and values of the open lists. A reader ignores what it does not know, and shows the `text` beside a key that is new to it.
- Closed lists (a new value is a new version): `status`, the `level` of a permission (`normal`, `attention`, `high`, `very-high`), the first element of `run`.
- A text that comes from a package (a name, a version, a host) has no control character and none that changes the direction of the text, and has at most 300 characters. It is still text
  of a third party: a front end shows it as plain text, never as markup.
- The home of the person is written `~` in the error texts.

`panpak/tests/json.rs` makes the documents with the real program and compares them with the examples in `conformance/json/`, which a front end can be tested against.
