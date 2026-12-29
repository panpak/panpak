# 0012. Outside the isolation, phase A: a knob in the format, decided by the person at the first start

- Status: accepted (2026-12-15)
- Date: 2026-12-10 and 2026-12-14 (decisions of the maintainer); 2026-12-15 (levels, folders of `host_files`, sentences)
- Pull requests: the format in the first pull request (this record); the runtime in the pull requests after it

## Context

Some programs need more of the computer than an isolated app has: a file manager, a system monitor, a shell, a terminal, a development
environment. Flatpak gives them `--filesystem=host` and `flatpak-spawn --host`, Snap gives them `classic` confinement. Without a way to
run such programs, Panpak would lose what those formats can do, which principle 3 of `docs/PRINCIPLES.md` forbids ("Security is never
bought by removing features that other formats provide").

## Decision

**A knob, `permissions.host`, with the values `"never"` (the default), `"always"` and `"on-request"`** (PANPAK-FORMAT.md §3.1.14). With `"always"` the
app asks to run with full access to the computer, like a program installed by the system. The author asks, the person decides: at the first
start a question, whose default answer is No; with No the app starts isolated, in the wide view (the whole home folder, with start-up places
read-only and places of keys hidden). With `"on-request"` the app can have the same, and nobody is asked: it starts isolated, and
the person gives it by a command (an editor); with a yes the desktop no longer hands it files. The list of values
is closed, and a value of the right form that a Reader does not implement is "update panpak" (`PANPAK-E0002`), so that a newer value never
runs as an older one.

**Four fields for the access that such programs need inside the view:** `home` (`"ro"` or `"rw"`, the wide view), `processes` (the
programs of the person, their command lines, and the right to end them), `host_files` (`"ro"`: `/mnt`, `/media`, `/run/media`, `/srv`;
`"rw"` reserved) and `ssh_agent` (the SSH agent, not the keys). All five fields are critical: a Reader that does not know them refuses the
package with "update panpak".

**A fourth level, Very high risk (`[!!!]`), above High risk.** `host = "always"` is at this level, and so is the bus of the whole desktop in
`sockets_allow`, which can start programs outside the view. On a system where apps start, the first line of the summary then says
"Protection: Limited", and no sentence says what the app cannot do. `home`,
`processes` and `ssh_agent` are High risk; `host_files` is Attention.

**The order of the work:** the format first, then the runtime in small steps (the wide view and `home`, a build image with an older glibc
for the programs that start outside the view, the question at the first start, the start outside the view, the other fields, the check of
the domain of the key at each update of an app on "always"). Until a step is in, a package that declares a field starts as one that does
not, with less access, never with more.

## Alternatives that were not chosen

- Booleans instead of strings for `host`: an older Reader could not tell a newer value from an error of the author.
- The bus of the whole desktop at High risk, as before: through it an app can start programs outside its view, which is what Very high risk means.
- `/var` in `host_files`: it holds the caches and logs of other programs; left out of this phase.
- A question with Yes as the default answer: the person must choose the wider access, not accept it by pressing Enter.

## Consequences

- An app with `host = "always"` that the person allows runs with the rights of the person, like a program of the system: the isolation no
  longer protects the person from it, and the trust is in the signed key and its domain.
- Only packages whose programs need nothing of the view can start outside it: none under `/t`, no browser, no variables of their own; and, but for `"on-request"`, no file type or address of their own. A start outside gets no file or address from the desktop. The others
  stay in the view.
- Outside the view the app sees the translations of the system only.
- `inspect --json` has a new value of `isolation`, `none`, and a new level, `very-high` ("Very high risk").

## Changes

- 2026-12-28 (maintainer): the start outside the view comes before the question at the first start; until then the person answers with `panpak allow` and `panpak deny`. The answer
  is bound to the key and ends with another file; a no is remembered. The request alone no longer makes the protection "Limited": the app opens protected.
- 2026-12-29: the question at the first start is there. No is chosen, a closed window is no answer and the question comes back; a no is remembered.
- 2026-12-29: `convert` writes `host = "always"` for a terminal, known by the category `TerminalEmulator`; before, it wrote none of the five fields. An app with web pages can start outside the view where the system lets
  them be protected there, which is tried before the start; one that `convert` knows as a browser, or a built package with `inner_sandbox`, does not.

## Sources

- PANPAK-FORMAT.md §3.1.9 (closed lists of values), §3.1.13 (`inner_sandbox`), §3.1.14 (this record), §9.2 (`sockets_allow`).
- THREAT-MODEL.md §2.2 (the summary) and the note on the bus of the whole desktop.
- docs/PRINCIPLES.md, principle 3.
