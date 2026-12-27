// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Panpak app: the installed apps and the page of each one. It shows what `panpak` says (docs/JSON.md); it reads no file of the store, changes nothing and
//! decides nothing.
mod contract;
mod texts;

use adw::prelude::*;
use contract::{App, Icon, Inspected, List, Panpak, Protection, Row, Trouble};
use gtk::{gdk, gio, glib, pango};
use std::{cell::Cell, rc::Rc};
use texts::tr;

const APP_ID: &str = "org.panpak.Panpak";

/// The page of the site about updating Panpak, as `panpak` writes it in a text: the window makes it a link.
const PAGE: &str = "panpak.org/update";

/// From this try on, the page of a trouble has "Copy the details".
const TRIES: u32 = 3;

/// Runs `work` away from the thread of the window and gives its result to `then` in it.
fn away<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) + 'static,
) {
    glib::spawn_future_local(async move {
        if let Ok(done) = gio::spawn_blocking(work).await {
            then(done);
        }
    });
}

/// A label that shows a text as it is: a text of a package is never read as markup.
fn label(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .use_markup(false)
        .css_classes(classes)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .natural_wrap_mode(gtk::NaturalWrapMode::Word)
        .xalign(0.0)
        .build()
}

fn boxed(orientation: gtk::Orientation, spacing: i32) -> gtk::Box {
    gtk::Box::new(orientation, spacing)
}

fn rows() -> gtk::ListBox {
    gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .overflow(gtk::Overflow::Hidden)
        .build()
}

fn row(child: &gtk::Box, activatable: bool) -> gtk::ListBoxRow {
    gtk::ListBoxRow::builder()
        .child(child)
        .activatable(activatable)
        .css_classes(["flat"])
        .build()
}

/// A picture of the contract, or `None` for a type that the window does not know.
fn picture(icon: &Icon) -> Option<gdk::Texture> {
    if !["image/png", "image/svg+xml"].contains(&icon.kind.as_str()) {
        return None;
    }
    let bytes = glib::base64_decode(&icon.data);
    gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()
}

/// The column of a page: as wide as the approved screens, centred, with its margins.
fn page(title: &str, content: &gtk::Box, bar: &adw::HeaderBar) -> adw::NavigationPage {
    content.set_margin_top(24);
    content.set_margin_bottom(32);
    content.set_margin_start(16);
    content.set_margin_end(16);
    content.set_vexpand(true);
    let clamp = adw::Clamp::builder()
        .maximum_size(712)
        .tightening_threshold(712)
        .child(content)
        .build();
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .build();
    let view = adw::ToolbarView::builder()
        .content(&scrolled)
        .top_bar_style(adw::ToolbarStyle::RaisedBorder)
        .build();
    view.add_top_bar(bar);
    adw::NavigationPage::builder()
        .title(title)
        .child(&view)
        .build()
}

#[derive(Clone)]
struct Ui {
    panpak: Panpak,
    window: adw::ApplicationWindow,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    /// What the first page shows: the list, or a trouble.
    first: gtk::Box,
    tries: Rc<Cell<u32>>,
}

impl Ui {
    fn app_icon(&self, app: &App, size: i32) -> gtk::Image {
        // Always beside the name of the app, so a screen reader does not say it.
        let image = gtk::Image::builder()
            .accessible_role(gtk::AccessibleRole::Presentation)
            .pixel_size(size)
            .icon_name("application-x-executable")
            .build();
        let (panpak, id, shown) = (self.panpak.clone(), app.id.clone(), image.clone());
        away(
            move || panpak.icon(&id),
            move |icon| {
                if let Some(t) = icon.as_ref().and_then(picture) {
                    shown.set_paintable(Some(&t));
                }
            },
        );
        image
    }

    fn load(&self) {
        let (ui, panpak) = (self.clone(), self.panpak.clone());
        away(
            move || panpak.list(),
            move |r| {
                while let Some(c) = ui.first.first_child() {
                    ui.first.remove(&c);
                }
                match r {
                    Ok(list) => {
                        ui.tries.set(0);
                        ui.show_list(&list);
                    }
                    Err(t) => {
                        ui.tries.set(ui.tries.get() + 1);
                        ui.show_trouble(&t);
                    }
                }
            },
        );
    }

    /// The page in the place of the list: one sentence, what to do, "Try again" and "Close".
    fn show_trouble(&self, t: &Trouble) {
        let (title, text, details) = match t {
            Trouble::Missing => (
                tr("The installation of Panpak is incomplete"),
                tr("Install Panpak again: the instructions are at panpak.org/update"),
                "",
            ),
            Trouble::Old(how) => (
                tr("Panpak needs to be updated"),
                if how.is_empty() {
                    tr("Follow the instructions at panpak.org/update")
                } else {
                    how
                },
                "",
            ),
            Trouble::Silent { details } => (
                tr("Panpak is not responding"),
                tr("Your apps have not changed. Wait a moment, then press Try again."),
                details.as_str(),
            ),
            Trouble::Said { text, details } => (text.as_str(), "", details.as_str()),
        };
        let below = boxed(gtk::Orientation::Vertical, 18);
        below.set_halign(gtk::Align::Center);
        if !text.is_empty() {
            below.append(&with_link(text));
        }
        let buttons = boxed(gtk::Orientation::Horizontal, 12);
        buttons.set_halign(gtk::Align::Center);
        buttons.set_homogeneous(true);
        let button = |words: &str, classes: &[&str]| {
            let b = gtk::Button::builder()
                .label(words)
                .css_classes(classes)
                .build();
            buttons.append(&b);
            b
        };
        let window = self.window.clone();
        button(tr("Close"), &["pill"]).connect_clicked(move |_| window.close());
        let again = button(tr("Try again"), &["pill", "suggested-action"]);
        let ui = self.clone();
        again.connect_clicked(move |b| {
            b.set_sensitive(false);
            ui.load();
        });
        below.append(&buttons);
        if !details.is_empty() && self.tries.get() >= TRIES {
            let copy = gtk::Button::builder()
                .label(tr("Copy the details"))
                .css_classes(["flat"])
                .halign(gtk::Align::Center)
                .build();
            let details = details.to_string();
            copy.connect_clicked(move |b| b.clipboard().set_text(&details));
            below.append(&copy);
        }
        self.first.append(
            &adw::StatusPage::builder()
                .icon_name("dialog-warning-symbolic")
                .title(glib::markup_escape_text(title))
                .child(&below)
                .vexpand(true)
                .build(),
        );
        again.grab_focus();
    }

    fn show_list(&self, l: &List) {
        let apps: Vec<&App> = l.apps.iter().filter(|a| a.status != "data-only").collect();
        self.first.append(&band(&l.protection));
        if apps.is_empty() {
            self.first.append(
                &adw::StatusPage::builder()
                    .icon_name(APP_ID)
                    .title(tr("No apps yet"))
                    .vexpand(true)
                    .build(),
            );
            return;
        }
        let waiting: Vec<_> = apps
            .iter()
            .flat_map(|a| a.waiting.iter().map(move |w| (*a, w)))
            .collect();
        if !waiting.is_empty() {
            self.first
                .append(&label(tr("Waiting for your answer"), &["title-3"]));
            let group = rows();
            for (app, w) in waiting {
                let line = boxed(gtk::Orientation::Horizontal, 14);
                line.add_css_class("app-row");
                line.append(&self.app_icon(app, 44));
                let text = label(&w.text, &[]);
                text.set_hexpand(true);
                line.append(&text);
                group.append(&row(&line, false));
            }
            self.first.append(&group);
        }
        let head = boxed(gtk::Orientation::Horizontal, 12);
        let title = label(tr("Your apps"), &["title-2"]);
        title.set_hexpand(true);
        head.append(&title);
        let summary = label(&l.summary, &["secondary"]);
        summary.set_valign(gtk::Align::Center);
        summary.set_natural_wrap_mode(gtk::NaturalWrapMode::None);
        head.append(&summary);
        self.first.append(&head);
        let group = rows();
        for app in &apps {
            group.append(&self.app_row(app));
        }
        let ids: Vec<String> = apps.iter().map(|a| a.id.clone()).collect();
        let ui = self.clone();
        group.connect_row_activated(move |_, r| {
            if let Some(id) = usize::try_from(r.index()).ok().and_then(|i| ids.get(i)) {
                ui.open_app(id);
            }
        });
        self.first.append(&group);
    }

    fn app_row(&self, app: &App) -> gtk::ListBoxRow {
        let line = boxed(gtk::Orientation::Horizontal, 14);
        line.add_css_class("app-row");
        line.append(&self.app_icon(app, 44));
        let names = boxed(gtk::Orientation::Vertical, 2);
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        names.append(&label(&app.name, &["app-name"]));
        // "Up to date" has a place of its own in the row.
        let version = match app.version_text.split_once(", ") {
            Some((v, _)) if app.lines.iter().any(|l| l.key == "current") => v,
            _ => &app.version_text,
        };
        if !version.is_empty() {
            names.append(&label(version, &["secondary"]));
        }
        // An app that is not whole stays in the list, with the reason.
        for p in &app.problems {
            names.append(&label(p, &["warning", "state"]));
        }
        line.append(&names);
        for l in &app.lines {
            let class = match l.key.as_str() {
                "current" => "success",
                // Nothing is wrong: panpak cannot tell whether there is a newer version.
                "by_hand" => "secondary",
                _ => "warning",
            };
            let t = label(&l.text, &[class, "state"]);
            t.set_valign(gtk::Align::Center);
            // On one line when there is room for it.
            t.set_natural_wrap_mode(gtk::NaturalWrapMode::None);
            line.append(&t);
        }
        // Before the arrow that says that the row opens a page.
        let arrow = gtk::Image::from_icon_name("go-next-symbolic");
        arrow.set_accessible_role(gtk::AccessibleRole::Presentation);
        line.append(&arrow);
        row(&line, true)
    }

    fn open_app(&self, id: &str) {
        let (ui, panpak, id) = (self.clone(), self.panpak.clone(), id.to_string());
        away(
            move || panpak.inspect(&id),
            move |r| match r {
                Ok(i) => ui.show_app(&i),
                // The app went away while the list was open, for example: it is said, and the list is read again.
                Err(Trouble::Said { text, .. }) => {
                    let toast = adw::Toast::builder().title(text).use_markup(false).build();
                    ui.toasts.add_toast(toast);
                    ui.load();
                }
                Err(_) => ui.load(),
            },
        );
    }

    fn show_app(&self, i: &Inspected) {
        let Some(app) = &i.app else { return };
        let content = boxed(gtk::Orientation::Vertical, 10);
        let head = boxed(gtk::Orientation::Horizontal, 18);
        head.append(&self.app_icon(app, 72));
        let names = boxed(gtk::Orientation::Vertical, 4);
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        names.append(&label(&app.name, &["app-title"]));
        if !app.version_text.is_empty() {
            names.append(&label(&app.version_text, &["secondary"]));
        }
        head.append(&names);
        content.append(&head);

        // A list, as the permissions below: each line is reached with the keyboard and read whole.
        let facts = rows();
        facts.add_css_class("facts");
        facts.set_margin_top(12);
        let widths = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        let fact = |name: &str, value: &str, note: &str| {
            if value.is_empty() {
                return;
            }
            let line = boxed(gtk::Orientation::Horizontal, 16);
            line.add_css_class("key-row");
            let n = label(name, &["fact-name"]);
            n.set_valign(gtk::Align::Start);
            n.set_wrap(false);
            widths.add_widget(&n);
            line.append(&n);
            let v = boxed(gtk::Orientation::Vertical, 2);
            v.set_hexpand(true);
            v.append(&label(value, &[]));
            let mut whole = format!("{name}: {value}");
            if !note.is_empty() {
                v.append(&label(note, &["secondary"]));
                whole.push_str(&format!(". {note}"));
            }
            line.append(&v);
            let r = row(&line, false);
            r.update_property(&[gtk::accessible::Property::Label(&whole)]);
            facts.append(&r);
        };
        let from = app.updates.host.as_deref().unwrap_or_default();
        fact(tr("Updates from"), from, "");
        fact(tr("Updates"), &app.updates.text, "");
        let p = &i.permissions.protection;
        fact(tr("Protection"), &p.text, &p.note);
        content.append(&facts);

        if !i.permissions.can.is_empty() {
            content.append(&label(tr("What it can do"), &["title-4", "section"]));
            let group = rows();
            for p in &i.permissions.can {
                group.append(&row(&permission(p), false));
            }
            content.append(&group);
        }
        self.nav
            .push(&page(&app.name, &content, &adw::HeaderBar::new()));
    }
}

/// A text with the address of the page as a link. It can be selected, so it can be copied where the link does not open.
fn with_link(text: &str) -> gtk::Label {
    let l = label("", &[]);
    let whole = glib::markup_escape_text(text);
    let link = format!("<a href=\"https://{PAGE}\">{PAGE}</a>");
    l.set_markup(&whole.replace(PAGE, &link));
    l.set_selectable(true);
    l.set_justify(gtk::Justification::Center);
    l.set_xalign(0.5);
    l
}

/// The first sentence in bold and the second not, in the same paragraph: attributes, never markup.
fn band(p: &Protection) -> gtk::Box {
    let full = p.key == "full";
    let band = boxed(gtk::Orientation::Horizontal, 14);
    band.set_css_classes(&["band", if full { "full" } else { "less" }]);
    band.append(&gtk::Image::from_icon_name(if full {
        "security-high-symbolic"
    } else {
        "dialog-warning-symbolic"
    }));
    let text = label(&format!("{} {}", p.title, p.text), &[]);
    let attrs = pango::AttrList::new();
    let mut bold = pango::AttrInt::new_weight(pango::Weight::Bold);
    bold.set_end_index(p.title.len() as u32);
    attrs.insert(bold);
    text.set_attributes(Some(&attrs));
    text.set_hexpand(true);
    band.append(&text);
    band
}

/// A permission: its name in bold and a short text; the long explanation opens below with a link that says what it is about.
fn permission(p: &Row) -> gtk::Box {
    let line = boxed(gtk::Orientation::Horizontal, 14);
    line.add_css_class("permission");
    if p.attention() {
        line.add_css_class("attention");
    }
    let icon = gtk::Image::from_icon_name(match p.icon.as_str() {
        _ if p.attention() => "dialog-warning-symbolic",
        // The theme has the picture of a browser under this name; ours is a globe, as in the approved screens.
        "web-browser-symbolic" => "org.panpak.Panpak-globe-symbolic",
        name => name,
    });
    icon.set_valign(gtk::Align::Start);
    line.append(&icon);
    let words = boxed(gtk::Orientation::Vertical, 2);
    words.set_hexpand(true);
    line.append(&words);
    let text = label("", &[]);
    words.append(&text);
    // Markup only for our own bold and link: the words are escaped, whoever they come from.
    let escaped = |s: &str| glib::markup_escape_text(s).to_string();
    let mut markup = String::new();
    if !p.title.is_empty() {
        markup = format!("<b>{}.</b> ", escaped(&p.title));
    }
    markup.push_str(&escaped(&p.text));
    if p.more.is_empty() || p.detail.is_empty() {
        text.set_markup(&markup);
        return line;
    }
    // GTK gives a screen reader the title of a link, else its address: the title has the words.
    text.set_markup(&format!(
        "{markup} <a href=\"more\" title=\"{0}\">{0}</a>",
        escaped(&p.more)
    ));
    let long = label(&p.detail, &["long"]);
    long.set_visible(false);
    words.append(&long);
    text.connect_activate_link(move |text, _| {
        long.set_visible(!long.is_visible());
        // It opens below, where the focus is not: a screen reader is told.
        if long.is_visible() {
            text.announce(&long.label(), gtk::AccessibleAnnouncementPriority::Medium);
        }
        glib::Propagation::Stop
    });
    line
}

/// Our colours are two sets, one for each scheme: the class `dark` of a window chooses.
fn follow_scheme(window: &adw::ApplicationWindow) {
    let set = |style: &adw::StyleManager, window: &adw::ApplicationWindow| {
        if style.is_dark() {
            window.add_css_class("dark");
        } else {
            window.remove_css_class("dark");
        }
    };
    let style = adw::StyleManager::default();
    set(&style, window);
    let shown = window.downgrade();
    style.connect_dark_notify(move |style| {
        if let Some(window) = shown.upgrade() {
            set(style, &window);
        }
    });
}

fn build(app: &adw::Application, panpak: Panpak) -> Ui {
    let menu = gio::Menu::new();
    menu.append(Some(tr("About Panpak")), Some("app.about"));
    let bar = adw::HeaderBar::new();
    bar.pack_end(
        &gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text(tr("Main menu"))
            .primary(true)
            .menu_model(&menu)
            .build(),
    );
    let first = boxed(gtk::Orientation::Vertical, 18);
    let nav = adw::NavigationView::new();
    nav.add(&page("Panpak", &first, &bar));
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&nav));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Panpak")
        .icon_name(APP_ID)
        .default_width(744)
        .default_height(694)
        .width_request(360)
        .content(&toasts)
        .build();
    let about = gio::ActionEntry::builder("about")
        .activate({
            let window = window.clone();
            move |_: &adw::Application, _, _| {
                adw::AboutDialog::builder()
                    .application_name("Panpak")
                    .application_icon(APP_ID)
                    .version(env!("CARGO_PKG_VERSION"))
                    .license_type(gtk::License::MitX11)
                    .build()
                    .present(Some(&window));
            }
        })
        .build();
    app.add_action_entries([about]);
    follow_scheme(&window);
    let ui = Ui {
        panpak,
        window,
        nav,
        toasts,
        first,
        tries: Rc::default(),
    };
    ui.load();
    ui.window.present();
    ui
}

fn main() -> glib::ExitCode {
    gio::resources_register_include!("panpak.gresource").expect("the resources of the program");
    let app = adw::Application::builder().application_id(APP_ID).build();
    // A second start shows the window that is there.
    app.connect_activate(|app| match app.active_window() {
        Some(w) => w.present(),
        None => {
            build(app, Panpak::of_this_computer());
        }
    });
    app.run()
}

#[cfg(test)]
mod window_tests;
