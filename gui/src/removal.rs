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
        let about = tr("Remove {name}").replace("{name}", &app.name);
        let button = button(tr("Remove…"), &about, &["small", "removes"]);
        let (ui, of) = (self.clone(), app.clone());
        self.on_press(&button, "", move || ui.remove(&of));
        line.append(&button);
        Line {
            row: row(&line, false),
            says,
            button,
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
        let failed = matches!(removal, Some(Removal::Failed(_)));
        l.button.set_label(if failed {
            tr("Try again")
        } else {
            tr("Remove…")
        });
        l.button.set_sensitive(!self.removing());
    }

    fn removal(&self, id: &str, r: Option<Removal>) {
        let told = match &r {
            Some(Removal::Opens(text)) => Some(text.clone()),
            Some(Removal::Failed(f)) if f.title.is_empty() => Some(f.text.clone()),
            Some(Removal::Failed(f)) => Some(format!("{}. {}", f.title, f.text)),
            _ => None,
        };
        match r {
            Some(r) => self.removals.borrow_mut().insert(id.to_string(), r),
            None => self.removals.borrow_mut().remove(id),
        };
        self.paint_removal();
        // The line changes where the focus is not: a screen reader is told.
        if let Some(told) = told {
            self.summary
                .announce(&told, gtk::AccessibleAnnouncementPriority::Medium);
        }
    }

    fn remove(&self, app: &App) {
        if self.removing() {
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
            // The app may be gone all the same (some files were left): the list says it when the person goes back.
            End::Failed(f) => return self.removal(&app.id, Some(Removal::Failed(f))),
            End::Result(r) if r == "done" => {
                if (self.page.borrow().as_ref()).is_some_and(|p| p.app.id == app.id) {
                    self.nav.pop_to_tag(LIST);
                }
                self.work(&app.id, None);
                self.say_removed(&app.id, &removed);
            }
            // A no, or nobody knows: the list says it.
            End::Result(_) | End::Staged(_) => {}
        }
        self.refresh();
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
        let (ui, id) = (self.clone(), id.to_string());
        toast.connect_button_clicked(move |_| {
            let (ui, panpak, id) = (ui.clone(), ui.panpak.clone(), id.clone());
            away(
                move || panpak.show_documents(&id),
                move |r| {
                    if let Some(text) = r.err().filter(|t| !t.is_empty()) {
                        ui.toast(&text);
                    }
                },
            );
        });
        self.toasts.add_toast(toast);
    }
}
