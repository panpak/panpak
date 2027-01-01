// SPDX-License-Identifier: MIT OR Apache-2.0
//! "Remove…" in the page of an app. The window only has `panpak` ask the person, in a window of its own; it shows that the question is being opened, and how the removal ended.
use super::*;
use crate::contract::{Removed, Step};
use std::sync::{Arc, Mutex};

/// After this time without the question on the screen, the line says that it is being opened.
pub const SLOW: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub enum Removal {
    /// Asked for; the question is on the screen, or will be in a moment.
    Asked,
    /// The question is late, in the words of `panpak`.
    Opens(String),
    Failed(Failure),
}

/// The last line of the page, and its parts that change.
pub struct Line {
    pub row: gtk::ListBoxRow,
    says: gtk::Box,
    button: gtk::Button,
    /// Since when it can be pressed again.
    again: Cell<Option<Instant>>,
}

/// A failure in one line.
fn said(f: &Failure) -> String {
    if f.title.is_empty() {
        f.text.clone()
    } else {
        format!("{}. {}", f.title, f.text)
    }
}

impl Ui {
    /// Whether a removal goes on. The list is not read meanwhile: the end of the removal says what became of the app.
    pub fn removing(&self) -> bool {
        let all = self.removals.borrow();
        all.values().any(|r| !matches!(r, Removal::Failed(_)))
    }

    pub fn remove_line(&self, app: &App) -> Line {
        let line = boxed(gtk::Orientation::Horizontal, 14);
        line.add_css_class("line");
        line.append(
            &gtk::Image::builder()
                .icon_name("org.panpak.Panpak-user-trash-symbolic")
                .pixel_size(24)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        let says = boxed(gtk::Orientation::Vertical, 1);
        says.set_hexpand(true);
        says.set_valign(gtk::Align::Center);
        line.append(&says);
        let about = tr("Remove {name}").replace("{name}", &called(app));
        let button = button(tr("Remove…"), &about, &["small", "removes"]);
        let (ui, of) = (self.clone(), app.clone());
        self.on_press(&button, "", move || ui.remove(&of));
        line.append(&button);
        Line {
            row: row(&line, false),
            says,
            button,
            again: Cell::default(),
        }
    }

    /// Shows in the page that is open how far the removal of its app is. While one goes on no other can be asked for.
    pub fn paint_removal(&self) {
        let page = self.page.borrow();
        let Some((p, l)) = page.as_ref().and_then(|p| Some((p, p.remove.as_ref()?))) else {
            return;
        };
        while let Some(c) = l.says.first_child() {
            l.says.remove(&c);
        }
        let removal = self.removals.borrow().get(&p.app.id).cloned();
        let title = tr("No longer need {name}?").replace("{name}", &p.app.name);
        let (title, text, detail) = match &removal {
            Some(Removal::Failed(f)) => (f.said(), f.text.as_str(), f.detail.as_str()),
            Some(Removal::Opens(text)) => (title.as_str(), text.as_str(), ""),
            _ => (title.as_str(), tr("You can keep its settings"), ""),
        };
        l.says.append(&label(title, &["strong"]));
        if text != title {
            l.says.append(&label(text, &["secondary"]));
        }
        if !detail.is_empty() {
            expander(&l.says, tr("Show details"), detail).add_css_class("secondary");
        }
        let again = matches!(&removal, Some(Removal::Failed(f)) if f.retry);
        let (text, about) = if again {
            let text = tr("Try again");
            (text, format!("{text}: {}", called(&p.app)))
        } else {
            let about = tr("Remove {name}").replace("{name}", &called(&p.app));
            (tr("Remove…"), about)
        };
        l.button.set_label(text);
        named(&l.button, &about);
        let wait = self.removing();
        let could = l.button.is_sensitive();
        l.button.set_sensitive(!wait);
        if !could && !wait {
            l.again.set(Some(Instant::now()));
            // A button that cannot be pressed loses the keyboard: it gets it back, unless the person moved it meanwhile.
            if gtk::prelude::GtkWindowExt::focus(&self.window).is_none() {
                l.button.grab_focus();
            }
        }
    }

    fn removal(&self, id: &str, r: Option<Removal>) {
        let told = match &r {
            Some(Removal::Opens(text)) => Some(text.clone()),
            Some(Removal::Failed(f)) => Some(said(f)),
            _ => None,
        };
        match r {
            Some(r) => self.removals.borrow_mut().insert(id.to_string(), r),
            None => self.removals.borrow_mut().remove(id),
        };
        self.paint_removal();
        // The line changes where the focus is not: a screen reader is told.
        if let Some(told) = told {
            self.tell(&told);
        }
    }

    fn remove(&self, app: &App) {
        // An Enter too many, which was meant for the question, does not ask again.
        let soon = |l: &Line| {
            l.again
                .get()
                .is_some_and(|t| t.elapsed() < self.settle.get())
        };
        let page = self.page.borrow();
        let soon = (page.as_ref()).is_some_and(|p| p.remove.as_ref().is_some_and(soon));
        drop(page);
        if self.removing() || soon {
            return;
        }
        let id = app.id.clone();
        self.removal(&id, Some(Removal::Asked));
        let step = Arc::new(Mutex::new(None::<Step>));
        let (ui, of, seen, began) = (
            self.clone(),
            id.clone(),
            Arc::downgrade(&step),
            Instant::now(),
        );
        glib::timeout_add_local(Duration::from_millis(100), move || {
            // Gone when the operation ended.
            let Some(seen) = seen.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let now = match &*seen.lock().unwrap() {
                Some(Step::Opens(text)) if began.elapsed() >= SLOW => Removal::Opens(text.clone()),
                Some(Step::Opens(_)) | None => return glib::ControlFlow::Continue,
                Some(Step::Asked) => Removal::Asked,
            };
            let was = ui.removals.borrow().get(&of).cloned();
            // (The end may have come between two looks.)
            if was.is_some_and(|w| w != now && !matches!(w, Removal::Failed(_))) {
                ui.removal(&of, Some(now));
            }
            glib::ControlFlow::Continue
        });
        let (ui, panpak, app) = (self.clone(), self.panpak.clone(), app.clone());
        away(
            move || panpak.remove(&id, |s| *step.lock().unwrap() = Some(s)),
            move |(end, removed)| ui.removal_ended(&app, end, removed),
        );
    }

    fn removal_ended(&self, app: &App, end: End, removed: Removed) {
        self.removal(&app.id, None);
        match end {
            End::Trouble(t) => return self.lost(&t),
            End::Failed(f) if f.code == "PANPAK-E2004" => return self.no_longer(app),
            // The page says it. The app may be gone all the same (some files were left): the list is read again when the person goes back.
            End::Failed(f) if self.shows(&app.id) => {
                return self.removal(&app.id, Some(Removal::Failed(f)));
            }
            End::Failed(f) => self.toast(&said(&f)),
            End::Result(r) if r == "done" => {
                if self.shows(&app.id) {
                    self.nav.pop_to_tag(LIST);
                }
                self.work(&app.id, None);
                self.say_removed(&app.id, &removed);
            }
            End::Result(r) if r == "unanswered" => {}
            // Nobody knows how it ended: the list says what is there.
            End::Result(_) | End::Staged(_) => self.toast(tr("Panpak is not responding")),
        }
        self.refresh();
    }

    fn shows(&self, id: &str) -> bool {
        (self.page.borrow().as_ref()).is_some_and(|p| p.app.id == id)
    }

    /// The person left the page of an app: a removal that did not work was said there, and may have changed the list.
    pub fn page_left(&self) {
        let left = self.page.take().map(|p| p.app.id);
        let failed = |r: &Removal| matches!(r, Removal::Failed(_));
        if left.is_some_and(|id| {
            let mut all = self.removals.borrow_mut();
            all.get(&id).is_some_and(failed) && all.remove(&id).is_some()
        }) {
            self.refresh();
        }
    }

    /// What is left is said until the person closes it: there is no other place that shows those files.
    fn say_removed(&self, id: &str, removed: &Removed) {
        if !removed.documents {
            return self.toast(&removed.text);
        }
        let toast = adw::Toast::builder()
            .title(&removed.text)
            .use_markup(false)
            .button_label(tr("Show them"))
            .priority(adw::ToastPriority::High)
            .timeout(0)
            .build();
        self.tell(&removed.text);
        // It covers the end of a page, where "Remove…" of another app is: there is room to scroll it away from there.
        self.window.add_css_class("said");
        self.stays.set(self.stays.get() + 1);
        let ui = self.clone();
        toast.connect_dismissed(move |_| {
            ui.stays.set(ui.stays.get().saturating_sub(1));
            if ui.stays.get() == 0 {
                ui.window.remove_css_class("said");
            }
        });
        let (ui, id, removed) = (self.clone(), id.to_string(), removed.clone());
        toast.connect_button_clicked(move |_| {
            let (ui, panpak) = (ui.clone(), ui.panpak.clone());
            let (id, of, removed) = (id.clone(), id.clone(), removed.clone());
            away(
                move || panpak.show_documents(&of),
                move |r| {
                    let Err(text) = r else { return };
                    // The click took the sentence away: it comes back after the reason.
                    ui.say_removed(&id, &removed);
                    ui.toast(if text.is_empty() {
                        tr("Panpak is not responding")
                    } else {
                        &text
                    });
                },
            );
        });
        self.toasts.add_toast(toast);
    }
}
