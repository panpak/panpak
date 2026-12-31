// SPDX-License-Identifier: MIT OR Apache-2.0
//! `panpak update --all`: every installed app, one after the other. An error on one app does not stop the others; a version that asks for new
//! permissions is staged and waits for the person, who accepts it one app at a time (`panpak update <id>`). One line per app, then a summary.

use crate::{cmd_update, installed_manifest, store_dir, UpdateOutcome};
use anyhow::Result;
use panpak_core::i18n::{fill, tr, tr_in, Catalog};
use panpak_core::messages as m;
use panpak_core::ErrorCode;

/// What happened to one app, for the summary.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Line {
    Updated,
    Ready,
    UpToDate,
    NeedsOk {
        name: String,
        id: String,
        old: String,
        new: String,
    },
    NeedsNewer {
        name: String,
    },
    NoUpdates,
    Error {
        id: String,
    },
}

/// The counts and the lists that the summary says.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Summary {
    pub updated: usize,
    pub up_to_date: usize,
    pub needs_ok: Vec<(String, String, String, String)>,
    pub needs_newer: Vec<String>,
    pub errors: Vec<String>,
}

impl Summary {
    pub fn add(&mut self, l: Line) {
        match l {
            Line::Updated | Line::Ready => self.updated += 1,
            Line::UpToDate => self.up_to_date += 1,
            Line::NeedsOk { name, id, old, new } => self.needs_ok.push((name, id, old, new)),
            Line::NeedsNewer { name } => self.needs_newer.push(name),
            Line::NoUpdates => {}
            Line::Error { id } => self.errors.push(id),
        }
    }

    /// The lines printed at the end, in the language of `cat` (`None`: English).
    pub fn render(&self, cat: Option<&Catalog>) -> Vec<String> {
        let tr = |id: &'static str| tr_in(cat, id);
        let n = |v: usize| v.to_string();
        let mut out = vec![fill(
            &tr(m::UPDATE_ALL_SUMMARY),
            &[
                ("u", n(self.updated)),
                ("c", n(self.up_to_date)),
                ("w", n(self.needs_ok.len())),
                ("e", n(self.errors.len())),
            ],
        )];
        if !self.needs_ok.is_empty() {
            out.push(tr(m::UPDATE_ALL_PERMISSIONS).into_owned());
            for (name, id, old, new) in &self.needs_ok {
                out.push(fill(
                    &tr(m::UPDATE_ALL_PERMISSIONS_LINE),
                    &[
                        ("name", name.clone()),
                        ("id", id.clone()),
                        ("old", old.clone()),
                        ("new", new.clone()),
                    ],
                ));
            }
        }
        if !self.needs_newer.is_empty() {
            out.push(fill(
                &tr(m::UPDATE_ALL_NEWER),
                &[
                    ("names", self.needs_newer.join(", ")),
                    ("how", tr(m::how_to_update()).into_owned()),
                ],
            ));
        }
        for id in &self.errors {
            out.push(fill(&tr(m::UPDATE_ALL_RETRY), &[("id", id.clone())]));
        }
        out
    }
}

/// Text from a manifest or an error, on one line and without control characters.
fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c == '\n' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect()
}

/// A version for "old → new": "Unknown version" when it is empty (`panpak_core::version_said`).
fn label(version: &str) -> String {
    if version.is_empty() {
        tr(m::FRONT_VERSION_UNKNOWN).into_owned()
    } else {
        one_line(version)
    }
}

/// `panpak update --all [--stage] ...`: the options are those of `update`, for every app; `--accept-new-permissions` is refused before (main.rs).
/// The exit status is 1 when the update of an app failed, 0 otherwise (an app that waits for the person is not a failure).
pub(crate) fn cmd_update_all(
    yes: bool,
    allow: panpak_core::release::Allow,
    allow_insecure: bool,
    timeout_secs: u64,
    stage_only: bool,
) -> Result<bool> {
    let store = store_dir()?;
    let ids = crate::protected::installed_ids();
    println!(
        "{}",
        fill(&tr(m::UPDATE_ALL_START), &[("n", ids.len().to_string())])
    );
    let mut sum = Summary::default();
    for id in ids {
        let appdir = store.join("apps").join(&id);
        let manifest = installed_manifest(&appdir);
        let name = manifest
            .as_ref()
            .map(|m| one_line(&m.app.name))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.clone());
        let has_url = manifest
            .as_ref()
            .is_some_and(|m| m.update.as_ref().is_some_and(|u| u.url.is_some()));
        let line = if manifest.is_some() && !has_url {
            println!(
                "{}",
                fill(&tr(m::UPDATE_ALL_NO_UPDATES), &[("name", name.clone())])
            );
            Line::NoUpdates
        } else {
            let job = crate::background::wait_job(&store, &id);
            match job.and_then(|_job| {
                cmd_update(
                    &id,
                    yes,
                    false,
                    allow,
                    allow_insecure,
                    timeout_secs,
                    stage_only,
                    true,
                )
            }) {
                Ok(UpdateOutcome::UpToDate { version }) => {
                    println!(
                        "{}",
                        fill(
                            &tr(m::UPDATE_ALL_UP_TO_DATE),
                            &[("name", name.clone()), ("version", one_line(&version))]
                        )
                    );
                    Line::UpToDate
                }
                Ok(UpdateOutcome::Updated { old, new }) => {
                    println!(
                        "{}",
                        fill(
                            &tr(m::UPDATE_ALL_UPDATED),
                            &[
                                ("name", name.clone()),
                                ("old", label(&old)),
                                ("new", label(&new))
                            ]
                        )
                    );
                    Line::Updated
                }
                Ok(UpdateOutcome::Ready { new, .. }) => {
                    println!(
                        "{}",
                        fill(
                            &tr(m::for_version(m::UPDATE_ALL_READY, &new)),
                            &[("name", name.clone()), ("new", one_line(&new))]
                        )
                    );
                    Line::Ready
                }
                Ok(UpdateOutcome::NeedsOk { old, new }) => {
                    let (old, new) = (one_line(&old), one_line(&new));
                    println!(
                        "{}",
                        fill(
                            &tr(m::for_version(m::UPDATE_ALL_NEEDS_OK, &new)),
                            &[("name", name.clone()), ("new", new.clone())]
                        )
                    );
                    Line::NeedsOk {
                        name: name.clone(),
                        id: id.clone(),
                        old: label(&old),
                        new: label(&new),
                    }
                }
                Err(e) => match panpak_core::needs_newer(&e) {
                    Some(n) => {
                        println!(
                            "{}",
                            fill(
                                &tr(m::for_version(m::UPDATE_ALL_NEEDS_NEWER, n.said())),
                                &[("name", name.clone()), ("new", one_line(&n.version))]
                            )
                        );
                        Line::NeedsNewer { name: name.clone() }
                    }
                    None => {
                        let reason = one_line(&panpak_core::render(&e, ErrorCode::E4000));
                        println!(
                            "{}",
                            fill(
                                &tr(m::UPDATE_ALL_ERROR),
                                &[("name", name.clone()), ("reason", reason)]
                            )
                        );
                        Line::Error { id: id.clone() }
                    }
                },
            }
        };
        sum.add(line);
    }
    for l in sum.render(panpak_core::i18n::current()) {
        println!("{l}");
    }
    Ok(sum.errors.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_counts_each_kind_and_says_what_to_do() {
        let mut s = Summary::default();
        for l in [
            Line::Updated,
            Line::Ready,
            Line::UpToDate,
            Line::NoUpdates,
            Line::NeedsOk {
                name: "Notes".into(),
                id: "org.example.Notes".into(),
                old: "1.0".into(),
                new: "2.0".into(),
            },
            Line::NeedsNewer {
                name: "Paint".into(),
            },
            Line::NeedsNewer {
                name: "Maps".into(),
            },
            Line::Error {
                id: "org.example.Mail".into(),
            },
        ] {
            s.add(l);
        }
        let out = s.render(None);
        assert_eq!(
            out[0],
            "Updated: 2. Up to date: 1. Need your OK: 1. Errors: 1."
        );
        assert_eq!(
            out[1],
            "The new versions of these apps can do more: they need your yes. Check them one at a time with:"
        );
        assert_eq!(out[2], "  Notes 1.0 → 2.0: panpak update org.example.Notes");
        assert!(
            out[3].starts_with("These apps need a newer Panpak: Paint, Maps. Update Panpak: "),
            "{}",
            out[3]
        );
        assert_eq!(
            out[4],
            "Try these again later: panpak update org.example.Mail"
        );
        assert_eq!(out.len(), 5);
    }

    #[test]
    fn nothing_to_do_is_one_line() {
        let s = Summary {
            up_to_date: 3,
            ..Default::default()
        };
        let out = s.render(None);
        assert_eq!(
            out,
            vec!["Updated: 0. Up to date: 3. Need your OK: 0. Errors: 0.".to_string()]
        );
    }

    #[test]
    fn the_summary_is_translated() {
        let it = panpak_core::i18n::pick(&["it_IT.UTF-8"], panpak_core::i18n::catalogs());
        assert!(it.is_some(), "no Italian catalog");
        let s = Summary {
            updated: 1,
            up_to_date: 2,
            needs_ok: vec![(
                "Note".into(),
                "org.example.Note".into(),
                "1".into(),
                "2".into(),
            )],
            ..Default::default()
        };
        let out = s.render(it);
        let counts = [
            ("u", "1".to_string()),
            ("c", "2".to_string()),
            ("w", "1".to_string()),
            ("e", "0".to_string()),
        ];
        assert_eq!(out[0], fill(&tr_in(it, m::UPDATE_ALL_SUMMARY), &counts));
        assert_ne!(
            out[0],
            fill(m::UPDATE_ALL_SUMMARY, &counts),
            "the summary is not translated"
        );
        assert_eq!(out[1], tr_in(it, m::UPDATE_ALL_PERMISSIONS));
        assert_ne!(out[1], m::UPDATE_ALL_PERMISSIONS);
        assert_eq!(out[2], "  Note 1 → 2: panpak update org.example.Note");
    }

    #[test]
    fn text_from_a_manifest_stays_on_one_line() {
        assert_eq!(one_line("Bad\nname\u{1b}[31m"), "Bad name[31m");
    }
}
