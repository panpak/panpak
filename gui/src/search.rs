// SPDX-License-Identifier: MIT OR Apache-2.0
//! "Check for updates": one app after the other, `panpak check` looks for a new version and downloads it. Nothing enters here: at the end the list has "Update" on the apps that have one.
use super::*;
use crate::contract::Progress;
use std::sync::{Arc, Mutex};

/// How many servers may give no answer, one after the other, before the connection is what does not work.
const SILENT: usize = 3;

#[derive(Default)]
pub struct Search {
    left: VecDeque<App>,
    /// The person stopped it: the app that is being done ends, and no other begins.
    stopped: bool,
    /// The search of one app, again: the result is on its line.
    one: bool,
    /// The servers that answered. One that then fails for an app has a trouble with that app.
    good: Vec<String>,
    /// What was said of an app that was looked for less than a minute ago.
    soon: Option<String>,
    /// The servers that gave no answer, with what was said of it, and the apps that were asked of them while nobody had answered yet: it may be the connection.
    silent: Vec<(String, Failure)>,
    held: Vec<(String, Failure)>,
    /// What was said before of the app that is being looked for.
    before: Option<Work>,
    /// A server answered.
    answered: bool,
    /// Something is there for the person: a new version, or an app that did not work.
    news: bool,
    /// Apps whose new versions the person gets by hand.
    by_hand: bool,
}

impl Ui {
    /// The item of the menu: it begins the search, and stops it.
    pub fn check_or_stop(&self) {
        if self.checking.borrow().is_none() {
            let apps = self.shown.borrow().as_ref().map(|l| l.apps.clone());
            return self.check(apps.unwrap_or_default(), false);
        }
        if let Some(s) = self.checking.borrow_mut().as_mut() {
            s.stopped = true;
        }
        self.panpak.cancel();
    }

    /// Looks for the new versions of `apps`; of all of them, or of one whose search did not work.
    pub fn check(&self, apps: Vec<App>, one: bool) {
        if self.updating.get() || self.checking.borrow().is_some() {
            return;
        }
        let here = apps.into_iter().filter(|a| a.status != "data-only");
        let (left, others): (Vec<App>, Vec<App>) = here.partition(|a| a.updates.host.is_some());
        if left.is_empty() {
            return self.say_now(tr("No app updates itself."));
        }
        self.updating.set(true);
        self.others_wait(true);
        let by_hand = !others.is_empty();
        self.checking.replace(Some(Search {
            left: left.into(),
            by_hand,
            one,
            ..Search::default()
        }));
        self.name_check();
        self.next_check();
    }

    /// "Update all" and "Try again" do nothing while something is being done, and show it.
    pub fn others_wait(&self, wait: bool) {
        if let Some(all) = self.all.borrow().as_ref() {
            all.set_sensitive(!wait);
        }
        let red = |(id, w): (&String, &Work)| matches!(w, Work::NotChecked(_)).then(|| id.clone());
        let ids: Vec<_> = self.works.borrow().iter().filter_map(red).collect();
        ids.iter().for_each(|id| self.paint(id));
    }

    /// The menu says what a click does now.
    pub fn name_check(&self) {
        let text = if self.checking.borrow().is_some() {
            tr("Stop checking")
        } else {
            tr("Check for updates")
        };
        self.menu.remove(0);
        self.menu.insert(0, Some(text), Some("app.check"));
    }

    /// The answer to what the person just asked: before what still waits to be said.
    fn say_now(&self, text: &str) {
        let toast = adw::Toast::builder()
            .title(text)
            .use_markup(false)
            .priority(adw::ToastPriority::High)
            .build();
        self.toasts.add_toast(toast);
    }

    fn next_check(&self) {
        let next = {
            let mut s = self.checking.borrow_mut();
            let Some(s) = s.as_mut() else { return };
            // A server that gave no answer is not asked again: its other apps have the same trouble.
            let of_silent = |a: &App| {
                s.silent
                    .iter()
                    .any(|(h, _)| Some(h) == a.updates.host.as_ref())
            };
            // An app whose update waits for the end of the search has its new version.
            let works = self.works.borrow();
            let waits = |a: &App| works.get(&a.id) == Some(&Work::Waiting);
            let before = s.left.len();
            s.left.retain(|a| !waits(a));
            s.news |= s.left.len() < before;
            let at = s.left.iter().position(|a| !of_silent(a));
            if s.stopped {
                s.left.clear();
            }
            at.and_then(|i| s.left.remove(i))
        };
        let Some(app) = next else {
            return self.end_check(None);
        };
        let id = app.id.clone();
        if let Some(s) = self.checking.borrow_mut().as_mut() {
            let works = self.works.borrow();
            s.before = works.get(&id).filter(|w| w.is_trouble()).cloned();
        }
        self.work(&id, Some(Work::Checking));
        let told = Arc::new(Mutex::new(None::<Progress>));
        let (ui, seen, of) = (self.clone(), Arc::downgrade(&told), id.clone());
        glib::timeout_add_local(Duration::from_millis(150), move || {
            // Gone when the operation ended.
            let Some(seen) = seen.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if let Some(p) = seen.lock().unwrap().take() {
                ui.work(&of, Some(Work::Downloading(p)));
            }
            glib::ControlFlow::Continue
        });
        let (ui, panpak, of) = (self.clone(), self.panpak.clone(), id.clone());
        away(
            move || {
                panpak.follow(&["check", &of], |p| {
                    *told.lock().unwrap() = Some(p);
                })
            },
            move |end| ui.checked(&app, end),
        );
    }

    fn checked(&self, app: &App, end: End) {
        let host = app.updates.host.clone().unwrap_or_default();
        let came = matches!(self.works.borrow().get(&app.id), Some(Work::Downloading(_)));
        self.work(&app.id, None);
        let mut shown = Vec::new();
        let (mut again, mut newer) = (None, false);
        let (mut over, mut gone) = (None, None);
        {
            let mut s = self.checking.borrow_mut();
            let Some(s) = s.as_mut() else { return };
            match end {
                End::Trouble(t) => {
                    gone = Some(t);
                }
                End::Failed(f) if f.class == "offline" => {
                    over = Some(tr("No internet connection.").to_string());
                    again = s.before.take();
                }
                // Another command works on it, so nobody asked for it.
                End::Failed(f) if f.class == "busy" && !f.title.is_empty() => {
                    shown.push((app.id.clone(), f))
                }
                End::Failed(f) if f.class == "busy" => {
                    // Nothing is known that was not: what was said of it stays.
                    s.soon = Some(f.text);
                    again = s.before.take();
                }
                End::Failed(f) if f.class == "network" && !came && !s.good.contains(&host) => {
                    s.silent.push((host, f.clone()));
                    s.held.push((app.id.clone(), f));
                    if s.answered {
                        shown.append(&mut s.held);
                    } else if s.silent.len() >= SILENT {
                        over = Some(tr("No internet connection.").to_string());
                    }
                }
                other => {
                    s.answered = true;
                    s.good.push(host);
                    shown.append(&mut s.held);
                    match other {
                        // No room for this one: there is none for the others.
                        End::Failed(f) if f.class == "space" => {
                            over = Some(f.text.clone());
                            shown.push((app.id.clone(), f));
                        }
                        // It went away meanwhile: the list says it.
                        End::Failed(f) if f.code == "PANPAK-E2004" => {}
                        End::Failed(f) => shown.push((app.id.clone(), f)),
                        End::Result(r) if r == "current" => {
                            let of_start = |w: &Work| matches!(w, Work::NotOpened { .. });
                            again = s.before.take().filter(of_start);
                        }
                        End::Result(_) => {
                            s.news = true;
                            newer = app.updates.now;
                        }
                        End::Trouble(_) => unreachable!("seen above"),
                    }
                }
            }
            s.news |= !shown.is_empty();
        }
        if let Some(t) = gone {
            return self.lost(&t);
        }
        if again.is_some() {
            self.work(&app.id, again);
        }
        if newer {
            // "Update" was for the version of before: the list, at the end, has the one that is here now.
            self.work(&app.id, Some(Work::Checking));
        }
        for (id, f) in shown {
            self.work(&id, Some(Work::NotChecked(f)));
        }
        if over.is_some() {
            self.end_check(over);
        } else {
            self.next_check();
        }
    }

    /// `over`: what is said in the place of the result.
    fn end_check(&self, over: Option<String>) {
        let Some(mut s) = self.checking.take() else {
            return;
        };
        let mut said = over;
        if said.is_none() {
            // More than one server, and no answer from any: it is the connection. From one alone nobody can tell.
            if !s.answered && s.silent.len() > 1 {
                said = Some(tr("No internet connection.").to_string());
            } else {
                // The apps of a server that gave no answer have its trouble.
                let why = |a: App| {
                    let of = s
                        .silent
                        .iter()
                        .find(|(h, _)| Some(h) == a.updates.host.as_ref());
                    Some((a.id, of?.1.clone()))
                };
                let rest = s.left.drain(..).filter_map(why);
                let all: Vec<_> = s.held.drain(..).chain(rest).collect();
                s.news |= !all.is_empty();
                for (id, f) in all {
                    self.work(&id, Some(Work::NotChecked(f)));
                }
            }
        }
        self.updating.set(false);
        self.name_check();
        let soon = s.soon.take();
        if said.is_none() && !s.news && !s.stopped && (!s.one || soon.is_some()) {
            said = Some(soon.unwrap_or_else(|| {
                let fine = if s.by_hand {
                    tr("The apps that update themselves are up to date.")
                } else {
                    tr("All apps are up to date.")
                };
                fine.to_string()
            }));
        }
        if let Some(text) = said {
            self.say_now(&text);
        }
        // The updates that were asked for meanwhile, and then the list again.
        self.next_update();
    }
}

/// The label with these words inside a widget.
pub fn label_in(w: &gtk::Widget, text: &str) -> Option<gtk::Label> {
    if let Some(l) = w.downcast_ref::<gtk::Label>().filter(|l| l.text() == text) {
        return Some(l.clone());
    }
    let next = |c: &gtk::Widget| c.next_sibling();
    std::iter::successors(w.first_child(), next).find_map(|c| label_in(&c, text))
}

/// What the line of an app says meanwhile.
pub fn said(work: &Work) -> String {
    match work {
        Work::Downloading(p) => match p.version.as_deref().filter(|v| !v.is_empty()) {
            Some(v) => tr("Downloading {version}, {n}%")
                .replace("{n}", &(p.done * 100 / p.total.max(1)).min(100).to_string())
                .replace("{version}", v),
            None => tr("Downloading").to_string(),
        },
        _ => tr("Checking").to_string(),
    }
}

/// The ring around the icon of an app whose new version is coming. `part`: from 0 to 1.
pub fn ring(part: Rc<Cell<f64>>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .accessible_role(gtk::AccessibleRole::Presentation)
        .can_target(false)
        .visible(false)
        .build();
    area.set_draw_func(move |_, c, w, h| {
        let (w, h, wide) = (f64::from(w), f64::from(h), 3.0);
        let (l, t, r, b) = (wide / 2.0, wide / 2.0, w - wide / 2.0, h - wide / 2.0);
        let (round, q) = (13.0_f64.min(w / 2.0), std::f64::consts::FRAC_PI_2);
        let path = || {
            c.new_path();
            c.move_to(w / 2.0, t);
            c.arc(r - round, t + round, round, -q, 0.0);
            c.arc(r - round, b - round, round, 0.0, q);
            c.arc(l + round, b - round, round, q, 2.0 * q);
            c.arc(l + round, t + round, round, 2.0 * q, 3.0 * q);
            c.close_path();
        };
        let long = 2.0 * (r - l - 2.0 * round) + 2.0 * (b - t - 2.0 * round) + 4.0 * q * round;
        c.set_line_width(wide);
        path();
        c.set_source_rgba(0.5, 0.55, 0.62, 0.35);
        let _ = c.stroke();
        path();
        c.set_dash(&[long * part.get().clamp(0.0, 1.0), long], 0.0);
        c.set_source_rgb(0.12, 0.47, 1.0);
        let _ = c.stroke();
    });
    area
}
