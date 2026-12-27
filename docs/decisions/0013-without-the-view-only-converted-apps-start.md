# 0013. Without the isolated view only converted apps start, not isolated and with consent

- Status: accepted (2026-12-15)
- Date: 2026-12-15 (decisions of the maintainer)
- Pull requests: the one after #222

## Context

Without the isolated view an app ran with Landlock and the seccomp filter alone, and Panpak said "Reduced isolation". The measures of
2026-12-15 showed that the sentences of that state did not hold: below Landlock V9 any app reaches the session bus and through it the
systemd of the person; on V9 it reaches the X server and the session manager in the shared /tmp, and a client of the session manager of
Plasma got a command started outside the sandbox at the next login (THREAT-MODEL.md KL-4). Each kernel gave a different set of warnings
to keep true. The view works wherever bubblewrap can make a user namespace, and on Ubuntu it is planned through Panpak's system package. A converted app, on the other
hand, comes from an AppImage, which runs with no isolation at all: refusing it where the view is missing would make it worse off than its
original file (principle 3 of `docs/PRINCIPLES.md`).

## Decision

**The view is the normal way, everywhere. Without it, one rule on every system:** a package that is not converted (built, or packed by
hand) and an app with `inner_sandbox` do not start (`PANPAK-E2009`); a package whose signed manifest has `[origin]` starts, at the level
Very high risk, only after the person allowed it (PANPAK-FORMAT.md §7.9). *Since 2026-12-24* a converted app with `inner_sandbox` that is no browser
starts there too, without its own sandbox and after the same yes (PANPAK-FORMAT.md §3.1.13).

**One concept of an app that is not isolated.** A converted app without the view is shown and asked like an app with `host = "always"` (decision 0012):
the same level, the first line "No isolation", a question with No as the default answer. The consent is kept per app, holds while the
view is missing, and is taken away with `panpak deny`.

**Without the view the level says everything.** The technical lines say what Panpak does there ("not filtered"), not what the kernel
blocks. What Landlock still does without the view is written in THREAT-MODEL.md as a fact, not shown as a promise; the one sentence
under a converted app rests on a measure ("Panpak still limits direct access to your home folder, but the app can reach other programs
on this computer.").

**`pack` refuses `[origin]`.** Only `convert` writes it. This is not a barrier against a modified tool, and need not be: a signer that
writes `[origin]` gets only a start without isolation after the same question.

## Alternatives that were not chosen

- Keep "Reduced isolation" with a warning for each kernel: the warnings depended on the kernel, the address of the bus and the
  permissions, and each new measure removed a sentence.
- A filtered `/run` and a `/tmp` without path sockets for the start without the view (the design of 2026-12-15): it would make a part of
  the sentences true again, at the cost of a second sandbox to keep. Suspended; the measures stay as reference.
- Refuse every package without the view, converted ones too: a converted app would be worse off than its AppImage.
- Start converted apps without the view with no question: the person must choose to run an app without isolation.

## Consequences

- On a system without the view (Ubuntu 24.04 as installed, before Panpak's system package; user namespaces off), only converted apps
  start, and only without isolation.
- A converted package whose programs name the tree at `/t` does not start without the view: an exception to principle 3, only where the
  view is missing.
- A start from the menu with no consent is refused with a notification; the question asks on a terminal only.
- `inspect --json` gives `none` for a converted app without the view and `unavailable` for the others.
- Phase A (decision 0012) reuses this question for `host = "always"`.

## Sources

- PANPAK-FORMAT.md §7.4, §7.9, §9.2, §9.5.
- THREAT-MODEL.md §2.2, KL-4, KL-5.
- `docs/bench-data/noview-converted-2026-12-15/`, `docs/bench-data/v9-bus-without-view-2026-12-15/`.
- docs/PRINCIPLES.md, principle 3.
