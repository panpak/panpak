// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Panpak app: the installed apps and the page of each one. It shows what `panpak` says (docs/JSON.md); it reads no file of the store and
//! decides nothing. A click opens an app or puts in an update that is ready: `panpak` checks it again and does it.
mod beside;
mod channel;
mod contract;
mod question;
mod removal;
mod search;
mod texts;

use adw::prelude::*;
use beside::{apart, beside};
use contract::{
    App, End, Failure, FullAccess, Icon, Inspected, Know, List, Panpak, Permissions, Protection,
    Refused, Row, Trouble,
};
use gtk::{gdk, gio, glib, pango};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    time::{Duration, Instant},
};
use texts::tr;

const APP_ID: &str = "org.panpak.Panpak";

/// The page of the site about updating Panpak, as `panpak` writes it in a text: the window makes it a link.
const PAGE: &str = "panpak.org/update";

/// The most that a picture takes, as `panpak` has it.
const ICON_MOST: usize = 256 * 1024;

/// The tag of the first page.
const LIST: &str = "list";

/// A window that comes in front reads the list again, unless it did just now: an app was closed or opened meanwhile.
const FRESH: Duration = Duration::from_secs(2);
/// How often the list is read while an app opens.
const LOOKS_AGAIN: Duration = Duration::from_secs(3);
/// The least width of the window.
const NARROWEST: i32 = 360;
/// How long "Opening…" is said of an app whose window does not come to the front.
const OPENS_WITHIN: Duration = Duration::from_secs(20);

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

/// Has a screen reader say `text`, about `from`. Every announcement of this app goes through here: where the session has no bus of the screen readers, GTK (seen in the one of the
/// package, built on Ubuntu 24.04, and in 4.22) gives a widget a context that cannot announce, and the program ends when one that is in use is asked to. So only the context that
/// was seen to do it is asked, and with any other nothing is said.
fn say(from: &impl IsA<gtk::Widget>, text: &str) {
    use glib::translate::{from_glib_full, ToGlibPtr};
    // SAFETY: a plain getter on a live widget; the binding takes its answer for never null, and it is null where GTK was told to have no accessibility.
    let context: Option<gtk::ATContext> = unsafe {
        let from: &gtk::Accessible = from.upcast_ref::<gtk::Widget>().upcast_ref();
        from_glib_full(gtk::ffi::gtk_accessible_get_at_context(
            from.to_glib_none().0,
        ))
    };
    if context.is_some_and(|c| c.type_().name() == "GtkAtSpiContext") {
        let from: &gtk::Widget = from.upcast_ref();
        from.announce(text, gtk::AccessibleAnnouncementPriority::Medium);
    }
}

/// A label that shows a text as it is: a text of a package is never read as markup.
fn label(text: &str, classes: &[&str]) -> gtk::Label {
    // A long id or name goes on in the next line as it is: a hyphen there would look like a part of it.
    let whole = pango::AttrList::new();
    whole.insert(pango::AttrInt::new_insert_hyphens(false));
    gtk::Label::builder()
        .label(text)
        .attributes(&whole)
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
    let row = gtk::ListBoxRow::builder()
        .child(child)
        .activatable(activatable)
        .css_classes(["flat"])
        .build();
    // Nothing is selected in these lists: else a screen reader begins each row with "not selected".
    row.connect_map(|r| r.reset_state(gtk::AccessibleState::Selected));
    row
}

/// What a screen reader says for a button, in the place of the word that is on it: GTK takes the word as the name as long as the button is said to be labelled by it.
fn named(b: &gtk::Button, about: &str) {
    b.reset_relation(gtk::AccessibleRelation::LabelledBy);
    b.update_property(&[gtk::accessible::Property::Label(about)]);
}

/// A picture of the contract, or `None` for a type that the window does not know, or bytes that are of another. `panpak` checked the PNG; the SVG is its own.
fn picture(icon: &Icon) -> Option<gdk::Texture> {
    let bytes = glib::base64_decode(&icon.data);
    let start: &[u8] = match icon.kind.as_str() {
        "image/png" => b"\x89PNG\r\n\x1a\n",
        "image/svg+xml" => b"<svg ",
        _ => return None,
    };
    if !bytes.starts_with(start) || bytes.len() > ICON_MOST {
        return None;
    }
    gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)).ok()
}

/// The widest that the column of a page is, with the 32 pixels at each side.
const WIDEST: i32 = 744;

fn column(child: &gtk::Box) -> adw::Clamp {
    child.add_css_class("column");
    adw::Clamp::builder()
        .maximum_size(WIDEST)
        .tightening_threshold(WIDEST)
        .child(child)
        .build()
}

/// The words of a band, which does not scroll, are never in less than the width of some letters, which is there in the narrowest window too. Up to 1.5 libadwaita asks for the height that they
/// would have in their least width, one letter in each line, and the window could not be made low.
fn words_have_room(band: &gtk::Box) {
    fn down(w: &gtk::Widget) {
        if w.is::<gtk::Button>() {
            return;
        }
        if let Some(l) = w.downcast_ref::<gtk::Label>() {
            l.set_width_chars(8);
        }
        let next = |c: &gtk::Widget| c.next_sibling();
        std::iter::successors(w.first_child(), next).for_each(|c| down(&c));
    }
    down(band.upcast_ref());
}

/// A page: the title bar and the band below it, always dark blue, and the column with its content.
fn page(
    title: &str,
    band: &gtk::Box,
    content: &gtk::Box,
    bar: &adw::HeaderBar,
) -> adw::NavigationPage {
    content.set_vexpand(true);
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&column(content))
        .build();
    let view = adw::ToolbarView::builder().content(&scrolled).build();
    view.add_top_bar(bar);
    band.add_css_class("head");
    words_have_room(band);
    view.add_top_bar(&column(band));
    adw::NavigationPage::builder()
        .title(title)
        .child(&view)
        .build()
}

/// The picture and the words of a line that says something: a sentence in bold, and what follows it.
fn notice(icon: &str, title: &str, text: &str) -> (gtk::Box, gtk::Box) {
    let line = boxed(gtk::Orientation::Horizontal, 14);
    line.add_css_class("line");
    let image = gtk::Image::builder()
        .icon_name(icon)
        .pixel_size(24)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    line.append(&image);
    let words = boxed(gtk::Orientation::Vertical, 1);
    words.set_hexpand(true);
    words.set_valign(gtk::Align::Center);
    words.append(&label(title, &["strong"]));
    if !text.is_empty() {
        words.append(&label(text, &["secondary"]));
    }
    line.append(&words);
    (line, words)
}

/// A box of its own around a line.
fn alone(line: &gtk::Box, classes: &[&str]) -> gtk::ListBox {
    // A row, so that the Tab key stops on it and a screen reader says it.
    let b = rows();
    b.add_css_class("box");
    for c in classes {
        b.add_css_class(c);
    }
    b.append(&row(line, false));
    b
}

/// The first sentence in bold and the second not, in the same paragraph: attributes, never markup.
fn bold_first(first: &str, rest: &str) -> gtk::Label {
    let text = label(format!("{first} {rest}").trim_end(), &[]);
    let attrs = pango::AttrList::new();
    let mut bold = pango::AttrInt::new_weight(pango::Weight::Semibold);
    bold.set_end_index(first.len() as u32);
    attrs.insert(bold);
    text.set_attributes(Some(&attrs));
    text.set_hexpand(true);
    text
}

/// The round "i" beside a warning. `about`: what a screen reader says.
fn info(about: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .icon_name("org.panpak.Panpak-dialog-information-symbolic")
        .css_classes(["flat", "circular", "info"])
        .valign(gtk::Align::Center)
        .tooltip_text(about)
        .build();
    b.update_property(&[gtk::accessible::Property::Label(about)]);
    b
}

struct Group {
    whole: gtk::Box,
    rows: Vec<(gtk::ListBoxRow, String)>,
}

/// What this window does, or did last, with an app.
#[derive(Clone, Debug, PartialEq)]
enum Work {
    NotOpened {
        text: String,
        details: String,
    },
    /// Its update waits for the one before.
    Waiting,
    Updating,
    /// To this version; empty when nobody said which.
    Updated(String),
    Staged(String),
    Failed(Failure),
    /// "Check for updates": it is asked for, it comes, or it was not possible to know.
    Checking,
    Downloading(contract::Progress),
    NotChecked(Failure),
}

impl Work {
    /// It is over, and it did not go well.
    fn is_trouble(&self) -> bool {
        use Work::*;
        matches!(self, NotOpened { .. } | Failed(_) | NotChecked(_))
    }

    /// What a search that finds nothing new leaves as it was.
    fn is_to_keep(&self) -> bool {
        self.is_trouble() || matches!(self, Work::Updated(_))
    }
}

/// The parts of the row of an app, or of its page, that change with the work.
struct Parts {
    app: App,
    /// The lines below the name; in the page, what comes before the permissions.
    says: gtk::Box,
    /// None for what cannot be opened, this window among it.
    open: Option<gtk::Button>,
    update: gtk::Button,
    /// None for the page.
    row: Option<gtk::ListBoxRow>,
    /// Around the icon of the row, while a new version comes; and how much of it came.
    ring: Option<(gtk::DrawingArea, Rc<Cell<f64>>)>,
    /// The words of a download, while it goes on.
    coming: glib::WeakRef<gtk::Label>,
    /// Only in the page: "Remove…".
    remove: Option<removal::Line>,
}

/// Something that is seen, and since when it is another one than before.
type Since<T> = (T, Option<Instant>);

#[derive(Clone)]
struct Ui {
    panpak: Panpak,
    window: adw::ApplicationWindow,
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    /// What the first page shows: the list, or a trouble.
    first: gtk::Box,
    /// In its band: how many apps there are, and the search.
    summary: gtk::Label,
    search: gtk::SearchEntry,
    /// What the list says when the search finds nothing.
    nothing: gtk::Label,
    /// The groups of the list: each with the names of its rows.
    groups: Rc<RefCell<Vec<Group>>>,
    /// How much of the protection this computer gives, once the list has said it, and the menu item that opens its page.
    computer: Rc<RefCell<Option<Protection>>>,
    protection: gio::SimpleAction,
    /// The troubles since a page of an app last opened.
    tries: Rc<Cell<u32>>,
    /// The number of the last page of an app that was asked for: an answer to an earlier click opens nothing.
    asked: Rc<Cell<u32>>,
    /// The pictures still to ask for, one at a time, each with its app.
    icons: Rc<RefCell<Vec<(String, gtk::Image)>>>,
    /// The pictures that came: a list that is read again shows them at once.
    pictures: Rc<RefCell<HashMap<String, gdk::Texture>>>,
    /// The list that is shown, and when it was read.
    shown: Rc<RefCell<Option<List>>>,
    read: Rc<Cell<Option<Instant>>>,
    rows: Rc<RefCell<HashMap<String, Parts>>>,
    /// The page of an app, when one is open.
    page: Rc<RefCell<Option<Parts>>>,
    works: Rc<RefCell<HashMap<String, Work>>>,
    /// The apps that are being opened: an update of the same app has its own work.
    opening: Rc<RefCell<HashSet<String>>>,
    /// The apps whose window is not seen yet, since when: what stands for it is that this window is no longer in front.
    coming: Rc<RefCell<HashMap<String, Instant>>>,
    /// The removals that were asked for, and how far they are.
    removals: Rc<RefCell<HashMap<String, removal::Removal>>>,
    /// How many sentences wait until the person closes them.
    stays: Rc<Cell<u32>>,
    /// The updates to do, one at a time, and whether one is being done.
    queue: Rc<RefCell<VecDeque<App>>>,
    updating: Rc<Cell<bool>>,
    /// "Update all", when there are two or more.
    all: Rc<RefCell<Option<gtk::Button>>>,
    /// The search for new versions that is being done, and the menu that begins and stops it.
    checking: Rc<RefCell<Option<search::Search>>>,
    /// What the button beside "Open" said last, for each app, and since when it says another thing.
    meant: Rc<RefCell<HashMap<String, Since<String>>>>,
    /// Which rows are where, and since when they are in other places.
    places: Rc<RefCell<Since<Vec<String>>>>,
    /// How long a button that is another one now, in the same place, does nothing.
    settle: Rc<Cell<Duration>>,
    check: gio::SimpleAction,
    menu: gio::Menu,
}

/// A button of a row, or of a notice. `about`: its whole sentence, for a screen reader: a list has many that say "Open".
fn button(text: &str, about: &str, classes: &[&str]) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(text)
        .css_classes(classes)
        .valign(gtk::Align::Center)
        .build();
    named(&b, about);
    b
}

impl Ui {
    fn app_icon(&self, app: &App, size: i32) -> gtk::Image {
        // Always beside the name of the app, so a screen reader does not say it.
        let image = gtk::Image::builder()
            .accessible_role(gtk::AccessibleRole::Presentation)
            .pixel_size(size)
            .icon_name("application-x-executable")
            .build();
        if let Some(t) = self.pictures.borrow().get(&app.id) {
            image.set_paintable(Some(t));
            return image;
        }
        let idle = self.icons.borrow().is_empty();
        self.icons
            .borrow_mut()
            .push((app.id.clone(), image.clone()));
        if idle {
            self.next_icon();
        }
        image
    }

    fn next_icon(&self) {
        let Some((id, _)) = self.icons.borrow().first().cloned() else {
            return;
        };
        let (ui, panpak, of) = (self.clone(), self.panpak.clone(), id.clone());
        away(
            move || panpak.icon(&of),
            move |icon| {
                let t = icon.as_ref().and_then(picture);
                if let Some(t) = &t {
                    ui.pictures.borrow_mut().insert(id.clone(), t.clone());
                }
                // Every image of this app at once, wherever it is.
                ui.icons.borrow_mut().retain(|(i, image)| {
                    if let Some(t) = t.as_ref().filter(|_| *i == id) {
                        image.set_paintable(Some(t));
                    }
                    *i != id
                });
                ui.next_icon();
            },
        );
    }

    /// Takes away what the first page shows.
    fn clear(&self) {
        while let Some(c) = self.first.first_child() {
            self.first.remove(&c);
        }
        self.icons.borrow_mut().truncate(1);
        self.groups.borrow_mut().clear();
        self.rows.borrow_mut().clear();
        self.all.replace(None);
        self.protection.set_enabled(false);
        self.check.set_enabled(false);
        self.summary.set_visible(false);
        self.search.set_visible(false);
    }

    fn load(&self) {
        self.clear();
        self.pictures.borrow_mut().clear();
        self.shown.replace(None);
        let wait = gtk::Spinner::builder()
            .spinning(true)
            .width_request(32)
            .height_request(32)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .vexpand(true)
            .build();
        self.first.append(&wait);
        let (ui, panpak) = (self.clone(), self.panpak.clone());
        away(
            move || panpak.list(),
            move |r| match r {
                Ok(list) => {
                    ui.works.borrow_mut().retain(|id, w| match w {
                        Work::Updated(v) => {
                            let now = list.apps.iter().find(|a| a.id == *id);
                            now.is_some_and(|a| still_updated(a, v))
                        }
                        _ => true,
                    });
                    ui.clear();
                    ui.show_list(&list);
                }
                Err(t) => ui.show_trouble(&t),
            },
        );
    }

    /// Reads the list again and shows what changed, in the place where the person is. Nothing while an update is being done: a row stays where it is until the end.
    fn refresh(&self) {
        if self.updating.get() || self.removing() || self.shown.borrow().is_none() {
            return;
        }
        self.read.set(Some(Instant::now()));
        let (ui, panpak) = (self.clone(), self.panpak.clone());
        away(
            move || panpak.list(),
            move |r| {
                if ui.updating.get() || ui.removing() || ui.shown.borrow().is_none() {
                    return;
                }
                match r {
                    Ok(list) => ui.show_again(&list),
                    Err(
                        t
                        @ (Trouble::Gone { .. } | Trouble::Old { .. } | Trouble::Protected { .. }),
                    ) => ui.lost(&t),
                    // Slow, for example: what is shown stays.
                    Err(_) => {}
                }
            },
        );
    }

    fn show_again(&self, list: &List) {
        let of = |l: &List, id: &str| l.apps.iter().find(|a| a.id == id).cloned();
        let before = self.shown.borrow().clone();
        // A start that failed meanwhile takes the place of "Opening…".
        let fails = |a: &App| a.waiting.iter().any(|w| w.kind == "does_not_start");
        let failed = |id: &str| {
            of(list, id).is_some_and(|a| fails(&a))
                && !before
                    .as_ref()
                    .and_then(|l| of(l, id))
                    .is_some_and(|a| fails(&a))
        };
        self.coming.borrow_mut().retain(|id, _| !failed(id));
        // What was said of an update holds until the app has another version, or can have one. A failure may have taken the offer away: it is still said.
        let works = self.works.borrow().clone();
        self.works.borrow_mut().retain(|id, w| match w {
            Work::NotOpened { .. } => of(list, id).is_some(),
            Work::Failed(_) => of(list, id).is_some_and(|new| {
                let old = before.as_ref().and_then(|l| of(l, id));
                old.is_some_and(|old| {
                    let same = new.updates.now && old.updates.offer == new.updates.offer;
                    // Something new that waits for an answer is more than what did not work before.
                    let asks = !new.waiting.is_empty() && new.waiting != old.waiting;
                    let news = !same && (new.updates.offer.is_some() || asks);
                    old.version_text == new.version_text && !news
                })
            }),
            Work::NotChecked(_) => of(list, id).is_some_and(|new| {
                let old = before.as_ref().and_then(|l| of(l, id));
                old.is_some_and(|old| old.updates == new.updates)
            }),
            Work::Updated(v) => of(list, id).is_some_and(|new| still_updated(&new, v)),
            Work::Waiting
            | Work::Updating
            | Work::Staged(_)
            | Work::Checking
            | Work::Downloading(_) => false,
        });
        let version = |l: Option<&List>, id: &str| Some(of(l?, id)?.version_text);
        self.pictures
            .borrow_mut()
            .retain(|id, _| version(before.as_ref(), id) == version(Some(list), id));
        if before.as_ref() == Some(list) {
            // Only what changed: the rest stays as the person left it.
            for id in works.keys() {
                if !self.works.borrow().contains_key(id) {
                    self.paint(id);
                }
            }
        } else {
            let search = self.search.text();
            let scrolled = self.first.ancestor(gtk::ScrolledWindow::static_type());
            let at = scrolled
                .and_downcast::<gtk::ScrolledWindow>()
                .map(|s| s.vadjustment());
            let (value, had) = (at.as_ref().map(|a| a.value()), self.focused());
            let typing = gtk::prelude::GtkWindowExt::focus(&self.window)
                .is_some_and(|f| f.is_ancestor(&self.search))
                .then(|| self.search.position());
            self.clear();
            self.show_list(list);
            self.search.set_text(&search);
            self.find(&search);
            if let Some(had) = had {
                self.focus(&had);
            }
            if let Some(at) = typing {
                self.search.grab_focus();
                self.search.set_position(at);
            }
            if let (Some(at), Some(value)) = (at, value) {
                glib::idle_add_local_once(move || at.set_value(value));
            }
        }
        let open = self.page.borrow().as_ref().map(|p| p.app.clone());
        match open.map(|a| (of(list, &a.id).filter(|n| n.status != "data-only"), a)) {
            Some((None, app)) => self.no_longer(&app),
            Some((Some(now), app)) if now != app => self.page_again(&app),
            _ => {}
        }
    }

    /// Which app has the focus in the list, and which of its parts: 0 the row or what is said in it, 1 "Open", 2 "Update". No app: "Update all".
    fn focused(&self) -> Option<(String, u8)> {
        let f = gtk::prelude::GtkWindowExt::focus(&self.window)?;
        if self.all.borrow().as_ref().is_some_and(|a| *a == f) {
            return Some((String::new(), 0));
        }
        self.rows.borrow().iter().find_map(|(id, p)| {
            let is = |w: Option<&gtk::Widget>| w == Some(&f);
            let part = if is(p.open.as_ref().map(|b| b.upcast_ref())) {
                1
            } else if is(Some(p.update.upcast_ref())) {
                2
            } else if (p.row.as_ref()).is_some_and(|r| is(Some(r.upcast_ref())) || f.is_ancestor(r))
            {
                0
            } else {
                return None;
            };
            Some((id.clone(), part))
        })
    }

    fn focus(&self, (id, part): &(String, u8)) {
        if id.is_empty() {
            if let Some(all) = self.all.borrow().as_ref() {
                all.grab_focus();
            }
            return;
        }
        let rows = self.rows.borrow();
        let Some(p) = rows.get(id) else { return };
        let done = match part {
            1 => p.open.as_ref().is_some_and(|b| b.grab_focus()),
            2 => p.update.is_visible() && p.update.grab_focus(),
            _ => false,
        };
        if let (false, Some(r)) = (done, &p.row) {
            r.grab_focus();
        }
    }

    /// The way to `panpak` is lost: the first page says it, over whatever is open.
    fn lost(&self, t: &Trouble) {
        self.queue.borrow_mut().clear();
        self.updating.set(false);
        if self.checking.take().is_some() {
            self.name_check();
        }
        self.works.borrow_mut().clear();
        self.opening.borrow_mut().clear();
        self.coming.borrow_mut().clear();
        self.removals.borrow_mut().clear();
        self.shown.replace(None);
        self.nav.pop_to_tag(LIST);
        self.show_trouble(t);
    }

    fn work(&self, id: &str, w: Option<Work>) {
        match w {
            Some(w) => self.works.borrow_mut().insert(id.to_string(), w),
            None => self.works.borrow_mut().remove(id),
        };
        self.paint(id);
        // The line changes where the focus is not: a screen reader is told.
        let told = match self.works.borrow().get(id) {
            Some(Work::Updated(v)) => updated(v),
            Some(Work::Staged(text)) => text.clone(),
            Some(Work::Failed(f) | Work::NotChecked(f)) => f.said().to_string(),
            Some(Work::NotOpened { text, .. }) => text.clone(),
            _ => return,
        };
        if let Some(p) = self.rows.borrow().get(id) {
            let told = format!("{}: {told}", called(&p.app));
            self.tell(&told);
        }
    }

    /// Has a screen reader say something that changed where the focus is not.
    fn tell(&self, text: &str) {
        // Through what is on the screen: a page that is covered says nothing.
        if let Some(page) = self.nav.visible_page() {
            say(&page, text);
        }
    }

    /// Shows the work of an app in its row and in its page.
    fn paint(&self, id: &str) {
        let work = self.works.borrow().get(id).cloned();
        if let Some(p) = self.rows.borrow().get(id) {
            self.paint_parts(p, work.as_ref());
        }
        if let Some(p) = self.page.borrow().as_ref().filter(|p| p.app.id == id) {
            self.paint_parts(p, work.as_ref());
        }
    }

    fn paint_parts(&self, p: &Parts, work: Option<&Work>) {
        let had = p.update.has_focus() || p.open.as_ref().is_some_and(|o| o.has_focus());
        let failed = match work {
            Some(Work::Failed(f) | Work::NotChecked(f)) => Some(f),
            _ => None,
        };
        let coming = match work {
            Some(Work::Downloading(d)) => Some(d.done as f64 / d.total.max(1) as f64),
            _ => None,
        };
        if let Some((area, part)) = &p.ring {
            part.set(coming.unwrap_or(0.0));
            area.set_visible(coming.is_some());
            area.queue_draw();
        }
        if let Some(open) = &p.open {
            open.set_sensitive(!self.opening.borrow().contains(&p.app.id));
        }
        // Only the number changed: a button that was made again would lose the click and the keyboard.
        if let (Some(w @ Work::Downloading(_)), Some(l)) = (work, p.coming.upgrade()) {
            if l.is_ancestor(&p.says) {
                return l.set_text(&search::said(w));
            }
        }
        // The same button stops the download, or looks again.
        let shown = match work {
            Some(Work::Downloading(_)) => true,
            Some(Work::NotChecked(f)) => p.app.updates.now || f.retry,
            Some(Work::Updated(_) | Work::Staged(_) | Work::Checking) => false,
            _ => p.app.updates.now && failed.is_none_or(|f| f.retry),
        };
        p.update.set_visible(shown);
        let (text, about) = match failed {
            // A version that is here enters all the same.
            Some(_) if !(matches!(work, Some(Work::NotChecked(_))) && p.app.updates.now) => (
                tr("Try again"),
                format!("{}: {}", tr("Try again"), called(&p.app)),
            ),
            _ if coming.is_some() => (
                tr("Cancel"),
                format!("{}: {}", tr("Cancel"), called(&p.app)),
            ),
            _ => (
                tr("Update"),
                tr("Update {name}").replace("{name}", &called(&p.app)),
            ),
        };
        p.update.set_label(text);
        if shown {
            let mut meant = self.meant.borrow_mut();
            let was = meant.get(&p.app.id).filter(|m| m.0 != text).is_some();
            if was || !meant.contains_key(&p.app.id) {
                let since = was.then(Instant::now);
                meant.insert(p.app.id.clone(), (text.to_string(), since));
            }
        }
        named(&p.update, &about);
        // It stays while the update is done, so that the row does not move.
        // To look again waits for what is being done.
        let looks = matches!(work, Some(Work::NotChecked(_))) && !p.app.updates.now;
        let works = matches!(work, Some(Work::Updating | Work::Waiting));
        p.update
            .set_sensitive(!works && !(looks && self.updating.get()));
        // The button of a page is in one of the lines that are made again.
        if p.row.is_none() {
            if let Some(line) = p.update.parent().and_downcast::<gtk::Box>() {
                line.remove(&p.update);
            }
        }
        while let Some(c) = p.says.first_child() {
            p.says.remove(&c);
        }
        if p.row.is_some() {
            self.row_says(&p.app, work, &p.says);
        } else {
            self.page_says(p, work);
        }
        if let Some(w @ Work::Downloading(_)) = work {
            let l = search::label_in(p.says.upcast_ref(), &search::said(w));
            p.coming.set(l.as_ref());
        }
        // A button that went away leaves the keyboard where it was. In the list that is the row: a second Enter must not open the app.
        let lost = had || p.row.is_none();
        if lost && gtk::prelude::GtkWindowExt::focus(&self.window).is_none() {
            match (&p.row, &p.open) {
                (Some(row), _) => row.grab_focus(),
                (None, Some(open)) => open.grab_focus(),
                (None, None) => false,
            };
        }
    }

    fn start(&self, app: &App) {
        let id = app.id.clone();
        if !self.opening.borrow_mut().insert(id.clone()) {
            return;
        }
        // What was said of the start before, and of an update that is done: the app is opened now.
        let over = matches!(
            self.works.borrow().get(&id),
            Some(Work::NotOpened { .. } | Work::Updated(_))
        );
        if over {
            self.works.borrow_mut().remove(&id);
        }
        let since = Instant::now();
        self.coming.borrow_mut().insert(id.clone(), since);
        self.paint(&id);
        self.tell(&format!("{}: {}", called(app), tr("Opening…")));
        // An app may have no window, or one that does not come to the front.
        let (ui, of) = (self.clone(), id.clone());
        // One that closes soon after is in the list as an app that does not start: nobody else says it here.
        glib::timeout_add_local(LOOKS_AGAIN, move || {
            if ui.coming.borrow().get(&of) != Some(&since) {
                return glib::ControlFlow::Break;
            }
            if since.elapsed() >= OPENS_WITHIN {
                ui.opened(Some(&of));
            }
            ui.refresh();
            glib::ControlFlow::Continue
        });
        let (ui, panpak, app, of) = (self.clone(), self.panpak.clone(), app.clone(), id.clone());
        away(
            move || panpak.operation(&["start", &of]),
            move |end| {
                ui.opening.borrow_mut().remove(&id);
                if !matches!(end, End::Result(_) | End::Staged(_)) {
                    ui.coming.borrow_mut().remove(&id);
                }
                ui.paint(&id);
                match end {
                    End::Trouble(t) => ui.lost(&t),
                    End::Failed(f) if f.code == "PANPAK-E2004" => ui.no_longer(&app),
                    // Its question may still be on the screen: to wait is not enough.
                    End::Failed(f) if f.class == "opening" => ui.toast(
                        &tr("{name} is already opening.").replace("{name}", &short(&app.name)),
                    ),
                    // Said, and gone: it is over in a few seconds.
                    End::Failed(f) if f.class == "busy" => ui.toast(&f.text),
                    End::Failed(f) => {
                        let text = tr("It did not start").to_string();
                        if ui.works.borrow().contains_key(&id) {
                            // The line is of its update.
                            return ui.toast(&format!("{}: {text}", short(&app.name)));
                        }
                        let details = f.detail;
                        ui.work(&id, Some(Work::NotOpened { text, details }));
                    }
                    // Now a copy is open.
                    End::Result(_) | End::Staged(_) => ui.refresh(),
                }
            },
        );
    }

    /// Nothing more is said of the opening of `id`, or of any app.
    fn opened(&self, id: Option<&str>) {
        let all: Vec<String> = self.coming.borrow().keys().cloned().collect();
        for of in all.iter().filter(|a| id.is_none_or(|id| id == *a)) {
            self.coming.borrow_mut().remove(of);
            self.paint(of);
        }
    }

    /// The app went away while the window was open: it is said, and the list is read again.
    fn no_longer(&self, app: &App) {
        let text = tr("{name} is no longer installed.").replace("{name}", &short(&app.name));
        self.toast(&text);
        // The page of another app stays.
        if (self.page.borrow().as_ref()).is_none_or(|p| p.app.id == app.id) {
            self.nav.pop_to_tag(LIST);
        }
        self.work(&app.id, None);
        self.refresh();
    }

    /// Said for a few seconds, before what still waits: one that stays until it is closed (`say_removed`) comes back after it.
    fn toast(&self, text: &str) {
        let toast = message(&self.toasts, text);
        self.tell(text);
        self.toasts.add_toast(toast);
    }

    /// Puts the updates in the queue. `panpak` does one at a time for each person.
    fn update(&self, apps: &[App]) {
        for app in apps.iter().filter(|a| a.updates.now) {
            let work = self.works.borrow().get(&app.id).cloned();
            // What is being looked for has its own end.
            if work.is_none_or(|w| w.is_trouble()) {
                self.queue.borrow_mut().push_back(app.clone());
                self.work(&app.id, Some(Work::Waiting));
            }
        }
        if !self.updating.get() {
            self.next_update();
        }
    }

    fn next_update(&self) {
        let next = self.queue.borrow_mut().pop_front();
        self.updating.set(next.is_some());
        self.check.set_enabled(next.is_none());
        self.others_wait(next.is_some());
        let Some(app) = next else {
            return self.refresh();
        };
        let (id, offer) = (app.id.clone(), app.updates.offer.clone());
        let version = app.updates.ready.clone().unwrap_or_default();
        self.work(&id, Some(Work::Updating));
        let (ui, panpak, of) = (self.clone(), self.panpak.clone(), id.clone());
        away(
            move || panpak.operation(&["update", &of, &offer.unwrap_or_default()]),
            move |end| {
                let work = match end {
                    End::Trouble(t) => return ui.lost(&t),
                    End::Failed(f) if f.code == "PANPAK-E2004" => None,
                    End::Failed(f) => Some(Work::Failed(f)),
                    End::Result(r) if r == "done" => Some(Work::Updated(version)),
                    // The list says the same, when the others are done too.
                    End::Staged(text) => Some(Work::Staged(text)),
                    // The app was opened meanwhile, the offer changed, or nobody knows: the list says it.
                    End::Result(_) => None,
                };
                ui.work(&id, work);
                // One that did not work does not stop the others.
                ui.next_update();
            },
        );
    }

    /// The page in the place of the list: one sentence, what to do, "Try again" and "Close".
    fn show_trouble(&self, t: &Trouble) {
        self.clear();
        self.shown.replace(None);
        self.tries.set(self.tries.get() + 1);
        let (title, text, details) = match t {
            Trouble::Missing { details } => (
                tr("The installation of Panpak is incomplete"),
                tr("Install Panpak again: the instructions are at panpak.org/update"),
                details.as_str(),
            ),
            Trouble::Old { how, details } => (
                tr("Panpak needs to be updated"),
                if how.is_empty() {
                    tr("Follow the instructions at panpak.org/update")
                } else {
                    how
                },
                details.as_str(),
            ),
            Trouble::Protected { by_hand } => (
                tr("Panpak needs to be updated"),
                if *by_hand {
                    tr("Automatic updates are off. To update Panpak: panpak update org.panpak.Panpak")
                } else {
                    tr("Close Panpak and open it again in a few minutes.")
                },
                "",
            ),
            Trouble::Silent { details } => (
                tr("Panpak is not responding"),
                tr("Your apps have not changed. Wait a moment, then press Try again."),
                details.as_str(),
            ),
            Trouble::Gone { details } => (
                tr("Panpak is not responding"),
                tr("Close Panpak and open it again. If it happens again, restart the computer."),
                details.as_str(),
            ),
            Trouble::Copy => (
                tr("This copy of Panpak cannot manage apps"),
                tr("Open Panpak from the app menu."),
                "",
            ),
            Trouble::Said { text, details } => (text.as_str(), "", details.as_str()),
        };
        let below = boxed(gtk::Orientation::Vertical, 18);
        below.set_halign(gtk::Align::Center);
        if !text.is_empty() {
            let link = with_link(text);
            let panpak = self.panpak.clone();
            link.connect_activate_link(move |_, _| panpak.link("update").into());
            below.append(&link);
        }
        if matches!(t, Trouble::Protected { by_hand: false }) {
            // No link: in protected mode nothing opens an address. It is there to be copied.
            let page = centred(tr("If it happens again: panpak.org/update"));
            page.add_css_class("dim");
            below.append(&page);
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
        let close = button(tr("Close"), &["pill"]);
        close.connect_clicked(move |_| window.close());
        // Trying again would find the same.
        let first = if matches!(
            t,
            Trouble::Gone { .. } | Trouble::Copy | Trouble::Protected { .. }
        ) {
            close.add_css_class("suggested-action");
            close
        } else {
            let again = button(tr("Try again"), &["pill", "suggested-action"]);
            let ui = self.clone();
            again.connect_clicked(move |_| ui.load());
            again
        };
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
                .icon_name("org.panpak.Panpak-dialog-warning-symbolic")
                .title(title)
                .child(&below)
                .vexpand(true)
                .build(),
        );
        first.grab_focus();
    }

    fn show_list(&self, l: &List) {
        let apps: Vec<&App> = l.apps.iter().filter(|a| a.status != "data-only").collect();
        self.shown.replace(Some(l.clone()));
        self.read.set(Some(Instant::now()));
        let less = Some(&l.protection).filter(|p| p.key != "full");
        self.computer.replace(Some(l.protection.clone()));
        self.protection.set_enabled(true);
        self.check
            .set_enabled(!self.updating.get() || self.checking.borrow().is_some());
        if let Some(p) = less {
            let classes: &[&str] = if p.key == "none" { &["bad"] } else { &["warn"] };
            let line = boxed(gtk::Orientation::Horizontal, 0);
            line.add_css_class("line");
            line.append(&bold_first(&p.title, &p.text));
            self.first.append(&alone(&line, classes));
        }
        self.summary.set_visible(true);
        if apps.is_empty() {
            self.summary.set_label(tr("No apps installed"));
            return;
        }
        self.summary.set_label(&l.summary);
        self.search.set_text("");
        self.search.set_visible(true);
        let changing = |a: &App| {
            let failed = matches!(self.works.borrow().get(&a.id), Some(Work::Failed(_)));
            failed
                || a.updates.refused.is_some()
                || ["ready", "needs_newer_panpak"].contains(&a.updates.state.as_str())
        };
        let (waiting, rest): (Vec<&App>, Vec<&App>) =
            apps.into_iter().partition(|a| !a.waiting.is_empty());
        let (updates, others): (Vec<&App>, Vec<&App>) = rest.into_iter().partition(|a| changing(a));
        // One group alone needs no title.
        let titled = !waiting.is_empty() || !updates.is_empty();
        // "Update all" is one, for all of them, beside the title of the updates when there are any.
        let now: Vec<App> = (l.apps.iter().filter(|a| a.updates.now).cloned()).collect();
        let mut now = Some(now).filter(|n| n.len() > 1);
        let place = if updates.is_empty() {
            tr("Waiting for your answer")
        } else {
            tr("Updates")
        };
        let groups = [
            (tr("Waiting for your answer"), waiting),
            (tr("Updates"), updates),
            (tr("Other apps"), others),
        ];
        // The line on the protection of the computer is above all of them.
        let above = less.map(|p| p.key.clone()).into_iter();
        let ids = |(t, apps): &(&str, Vec<&App>)| {
            let title = apps.first().map(|_| t.to_string());
            title
                .into_iter()
                .chain(apps.iter().map(|a| a.id.clone()))
                .collect::<Vec<_>>()
        };
        let places: Vec<String> = above.chain(groups.iter().flat_map(ids)).collect();
        let was = self.places.borrow().0.clone();
        if was != places {
            let since = (!was.is_empty()).then(Instant::now);
            self.places.replace((places, since));
        }
        for (title, apps) in groups {
            if !apps.is_empty() {
                let all = if title == place { now.take() } else { None };
                self.group(titled.then_some(title), &apps, all);
            }
        }
        self.nothing.set_visible(false);
        self.first.append(&self.nothing);
    }

    fn group(&self, title: Option<&str>, apps: &[&App], now: Option<Vec<App>>) {
        let whole = boxed(gtk::Orientation::Vertical, 12);
        if let Some(t) = title {
            if let Some(now) = now {
                let line = boxed(gtk::Orientation::Horizontal, 12);
                let title = heading(t);
                title.set_hexpand(true);
                line.append(&title);
                let text = tr("Update all");
                let all = button(text, text, &["suggested-action", "small"]);
                let ui = self.clone();
                self.on_press(&all, "", move || ui.update(&now));
                line.append(&all);
                whole.append(&line);
                self.all.replace(Some(all));
            } else {
                whole.append(&heading(t));
            }
        }
        let list = rows();
        if let Some(t) = title {
            list.update_property(&[gtk::accessible::Property::Label(t)]);
        }
        let mut names = Vec::new();
        for app in apps {
            let r = self.app_row(app);
            list.append(&r);
            names.push((r, called(app).to_lowercase()));
        }
        let ids: Vec<String> = apps.iter().map(|a| a.id.clone()).collect();
        let ui = self.clone();
        list.connect_row_activated(move |_, r| {
            if let Some(id) = usize::try_from(r.index()).ok().and_then(|i| ids.get(i)) {
                ui.open_app(id);
            }
        });
        whole.append(&list);
        self.first.append(&whole);
        self.groups.borrow_mut().push(Group { whole, rows: names });
    }

    /// Leaves in the list the apps with these letters in their name.
    fn find(&self, letters: &str) {
        let letters = letters.trim().to_lowercase();
        let mut found_one = false;
        for g in self.groups.borrow().iter() {
            let mut any = false;
            for (row, name) in &g.rows {
                let found = name.contains(&letters);
                row.set_visible(found);
                any |= found;
            }
            g.whole.set_visible(any);
            found_one |= any;
        }
        self.nothing
            .set_visible(!found_one && !self.groups.borrow().is_empty());
    }

    fn app_row(&self, app: &App) -> gtk::ListBoxRow {
        let line = boxed(gtk::Orientation::Horizontal, 16);
        line.add_css_class("app-row");
        let part = Rc::new(Cell::new(0.0));
        let ring = search::ring(part.clone());
        let icon = gtk::Overlay::builder()
            .child(&self.app_icon(app, 46))
            .valign(gtk::Align::Center)
            .build();
        icon.add_overlay(&ring);
        line.append(&icon);
        let names = boxed(gtk::Orientation::Vertical, 2);
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        let name = label(&app.name, &["app-name"]);
        match &app.full_access {
            None => names.append(&name),
            // The warning goes below the name where there is no room beside it.
            Some(full) => {
                let mark = boxed(gtk::Orientation::Horizontal, 5);
                mark.add_css_class("mark");
                mark.set_valign(gtk::Align::Center);
                mark.append(&warning_icon());
                mark.append(&label(tr("Panpak protection not applied"), &[]));
                let i = info(tr("About the protection"));
                let (ui, of, full) = (self.clone(), app.clone(), full.clone());
                i.connect_clicked(move |_| ui.why_not_protected(&of, &full));
                let both = boxed(gtk::Orientation::Horizontal, 2);
                both.append(&mark);
                both.append(&i);
                name.set_margin_end(10);
                names.append(&beside(&name, &both));
            }
        }
        if let Some(apart) = &app.apart {
            names.append(&label(apart, &["secondary"]));
        }
        let says = boxed(gtk::Orientation::Vertical, 2);
        names.append(&says);
        let buttons = boxed(gtk::Orientation::Horizontal, 10);
        buttons.add_css_class("buttons");
        let (open, update) = self.buttons(app, "small");
        buttons.append(&update);
        if let Some(open) = &open {
            buttons.append(open);
        }
        line.append(&apart(&names, &buttons));
        // It says that the row opens a page.
        let arrow = gtk::Image::from_icon_name("org.panpak.Panpak-go-next-symbolic");
        arrow.set_accessible_role(gtk::AccessibleRole::Presentation);
        line.append(&arrow);
        let row = row(&line, true);
        let parts = Parts {
            app: app.clone(),
            says,
            open,
            update,
            row: Some(row.clone()),
            ring: Some((ring, part)),
            coming: glib::WeakRef::new(),
            remove: None,
        };
        self.paint_parts(&parts, self.works.borrow().get(&app.id));
        self.rows.borrow_mut().insert(app.id.clone(), parts);
        row
    }

    /// The click, or Enter, on a button of an app. The pointer and the keyboard stay where they were when the button under them becomes another one ("Cancel" that is "Update" now, the row of
    /// another app): for a moment it does nothing, since who pressed it meant the one of before. `id`: of the app whose button can say another thing.
    fn on_press(&self, b: &gtk::Button, id: &str, f: impl Fn() + 'static) {
        let (ui, id) = (self.clone(), id.to_string());
        b.connect_clicked(move |_| {
            let new = |t: Option<Instant>| t.is_some_and(|t| t.elapsed() < ui.settle.get());
            let of_app = ui.meant.borrow().get(&id).and_then(|m| m.1);
            if !new(of_app) && !new(ui.places.borrow().1) {
                f();
            }
        });
    }

    /// "Open" and "Update" of an app. This window does not open itself, and what is not whole does not open.
    fn buttons(&self, app: &App, class: &str) -> (Option<gtk::Button>, gtk::Button) {
        let about = |t: &str| t.replace("{name}", &called(app));
        let open = (app.status == "ok" && app.id != APP_ID).then(|| {
            let b = button(tr("Open"), &about(tr("Open {name}")), &[class]);
            let (ui, of) = (self.clone(), app.clone());
            self.on_press(&b, "", move || ui.start(&of));
            b
        });
        let update = button(tr("Update"), &about(tr("Update {name}")), &["small"]);
        let (ui, of) = (self.clone(), app.clone());
        self.on_press(&update, &app.id, move || {
            let work = ui.works.borrow().get(&of.id).cloned();
            match work {
                Some(Work::Downloading(_)) => ui.panpak.cancel(),
                Some(Work::NotChecked(_)) if !of.updates.now => ui.check(vec![of.clone()], true),
                _ => ui.update(std::slice::from_ref(&of)),
            }
        });
        (open, update)
    }

    /// The "i" of an app in protected mode: why it has to be updated.
    fn why_update(&self, app: &App) -> gtk::Button {
        let i = info(tr("About this problem"));
        let (ui, of) = (self.clone(), app.clone());
        i.connect_clicked(move |_| {
            let title = tr("{name} needs to be updated.").replace("{name}", &of.name);
            ui.explain(&of, &title, &[label(&of.updates.why, &[])], None);
        });
        i
    }

    /// The lines below the name of an app in the list.
    fn row_says(&self, app: &App, work: Option<&Work>, names: &gtk::Box) {
        let below = |text: &str, bad: bool| {
            let l = boxed(gtk::Orientation::Horizontal, 6);
            if bad {
                l.add_css_class("error-line");
                l.append(&warning_icon());
            }
            l.append(&label(text, &["secondary"]));
            names.append(&l);
            l
        };
        if self.coming.borrow().contains_key(&app.id) {
            below(tr("Opening…"), false);
            return;
        }
        match work {
            Some(Work::Updating) => {
                below(&updating(app), false);
                return;
            }
            Some(Work::Waiting) => {
                below(tr("Waiting"), false);
                return;
            }
            Some(Work::Updated(v)) => {
                below(&updated(v), false);
                return;
            }
            Some(Work::Staged(text)) => {
                below(text, false);
                return;
            }
            Some(w @ (Work::Checking | Work::Downloading(_))) => {
                below(&search::said(w), false);
                return;
            }
            Some(Work::Failed(f)) => {
                below(f.said(), true);
            }
            Some(Work::NotChecked(f)) => {
                let i = info(tr("About this problem"));
                let (ui, of, f) = (self.clone(), app.clone(), f.clone());
                below(f.said(), true).append(&i);
                i.connect_clicked(move |_| {
                    let words = [label(&f.text, &[]), label(&f.detail, &["secondary"])];
                    ui.explain(&of, f.said(), &words, Some(f.detail.clone()));
                });
            }
            Some(Work::NotOpened { text, details }) => {
                let l = below(text, true);
                if !details.is_empty() {
                    let i = info(tr("About this problem"));
                    let (ui, of, title, details) =
                        (self.clone(), app.clone(), text.clone(), details.clone());
                    i.connect_clicked(move |_| {
                        let words = [label(&details, &[])];
                        ui.explain(&of, &title, &words, Some(details.clone()));
                    });
                    l.append(&i);
                }
            }
            None => {}
        }
        for w in &app.waiting {
            below(&w.text, false);
        }
        if let Some(r) = &app.updates.refused {
            let line = app.lines.iter().find(|l| l.key == "refused");
            let l = below(line.map_or(&r.title, |l| &l.text), true);
            let i = info(tr("About the refused update"));
            let (ui, of, r) = (self.clone(), app.clone(), r.clone());
            i.connect_clicked(move |_| ui.why_refused(&of, &r));
            l.append(&i);
        } else if !app.waiting.is_empty()
            || must_update(app).is_some()
            || matches!(work, Some(Work::Failed(_)))
        {
        } else if app.updates.state == "ready" {
            below(&app.updates.text, false);
        } else if app.updates.state == "needs_newer_panpak" {
            below(tr("Panpak needs to be updated"), false);
        } else if !app.version_text.is_empty() {
            below(&app.version_text, false);
        }
        // Whatever else is said of the app.
        if let Some(l) = must_update(app) {
            below(&l.text, true).append(&self.why_update(app));
        }
        // What has no other place: protected mode, an app that is not whole.
        for l in others(app) {
            below(&l.text, true);
        }
        for p in &app.problems {
            below(p, true);
        }
    }

    /// A small window that explains a warning. `copy`: the details for a report, behind a link.
    fn explain(&self, app: &App, title: &str, words: &[gtk::Label], copy: Option<String>) {
        let dialog = adw::Dialog::builder()
            .title(title)
            .content_width(544)
            .build();
        let head = boxed(gtk::Orientation::Horizontal, 20);
        head.set_css_classes(&["head", "compact"]);
        head.append(&self.app_icon(app, 64));
        let t = short_title(title, &["explain-title"]);
        t.set_hexpand(true);
        head.append(&t);
        let body = boxed(gtk::Orientation::Vertical, 16);
        body.add_css_class("explain");
        for w in words {
            body.append(w);
        }
        let buttons = boxed(gtk::Orientation::Horizontal, 12);
        buttons.set_homogeneous(true);
        buttons.set_margin_top(12);
        let done = gtk::Button::builder()
            .label(tr("Got it"))
            .css_classes(["suggested-action", "big"])
            .hexpand(true)
            .build();
        if let Some(details) = copy {
            let copy = gtk::Button::builder()
                .label(tr("Copy the details"))
                .css_classes(["flat", "link"])
                .halign(gtk::Align::Start)
                .build();
            copy.connect_clicked(move |b| b.clipboard().set_text(&details));
            buttons.append(&copy);
        }
        buttons.append(&done);
        body.append(&buttons);
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&body)
            .build();
        let view = adw::ToolbarView::builder().content(&scrolled).build();
        let bar = adw::HeaderBar::builder()
            .title_widget(&adw::WindowTitle::new("Panpak", ""))
            .build();
        view.add_top_bar(&bar);
        view.add_top_bar(&head);
        dialog.set_child(Some(&view));
        dialog.set_default_widget(Some(&done));
        dialog.set_focus(Some(&done));
        // A screen reader says what has the focus, and what describes it: the explanation.
        let said: Vec<&gtk::Accessible> = words.iter().map(|w| w.upcast_ref()).collect();
        done.update_relation(&[gtk::accessible::Relation::DescribedBy(&said)]);
        let d = dialog.clone();
        done.connect_clicked(move |_| {
            d.close();
        });
        dialog.present(Some(&self.window));
    }

    /// The page of the protection of this computer. What a person can do about it comes with its own step.
    fn show_protection(&self) {
        const TAG: &str = "protection";
        let open = self.nav.visible_page().and_then(|p| p.tag());
        let computer = self.computer.borrow();
        let Some(p) = computer.as_ref().filter(|_| open.as_deref() != Some(TAG)) else {
            return;
        };
        // An app that was asked for before does not open over this page.
        self.asked.set(self.asked.get().wrapping_add(1));
        self.window.set_cursor(None);
        let head = boxed(gtk::Orientation::Horizontal, 20);
        head.append(&logo(80));
        let names = boxed(gtk::Orientation::Vertical, 5);
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        let title = label(tr("Protection of this computer"), &["list-title"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        names.append(&title);
        if p.key == "none" {
            names.append(&not_applied("bad"));
        }
        head.append(&names);
        let content = boxed(gtk::Orientation::Vertical, 20);
        if p.key == "full" {
            let (line, _) = notice(
                "org.panpak.Panpak-security-high-symbolic",
                &p.title,
                &p.text,
            );
            content.append(&alone(&line, &["good"]));
        } else {
            content.append(&label(&p.title, &["plain"]));
            content.append(&label(&p.text, &["plain"]));
        }
        let page = page("Panpak", &head, &content, &adw::HeaderBar::new());
        page.set_tag(Some(TAG));
        self.nav.push(&page);
    }

    fn why_not_protected(&self, app: &App, full: &FullAccess) {
        let words = [
            bold_first(&full.title, &full.text),
            label(&full.without, &[]),
        ];
        let title = tr("Panpak protection not applied to {name}").replace("{name}", &app.name);
        self.explain(app, &title, &words, None);
    }

    fn why_refused(&self, app: &App, r: &Refused) {
        let (cause, rest) = r.detail.split_once("\n\n").unwrap_or((&r.detail, ""));
        // What the person reads first of the second paragraph: that there is nothing to do.
        let rest = match rest.strip_prefix(&r.calm) {
            Some(more) => bold_first(&r.calm, more.trim_start()),
            None => label(rest, &[]),
        };
        let words = [label(&format!("{} {cause}", r.why), &[]), rest];
        let details = format!(
            "{} ({})\n{}: {}\n{}",
            app.name, app.id, r.code, r.title, r.text
        );
        self.explain(
            app,
            &tr("Update of {name} refused").replace("{name}", &app.name),
            &words,
            Some(details),
        );
    }

    fn open_app(&self, id: &str) {
        // A click on the list while a page comes in front of it.
        if self.nav.navigation_stack().n_items() > 1 {
            return;
        }
        let (ui, panpak, id) = (self.clone(), self.panpak.clone(), id.to_string());
        let this = self.asked.get().wrapping_add(1);
        self.asked.set(this);
        self.window.set_cursor_from_name(Some("progress"));
        away(
            move || panpak.inspect(&id),
            move |r| {
                if ui.asked.get() != this {
                    return;
                }
                ui.window.set_cursor(None);
                match r {
                    Ok(Inspected {
                        app: Some(app),
                        permissions,
                    }) => {
                        ui.tries.set(0);
                        ui.show_app(&app, &permissions);
                    }
                    // The app went away while the list was open, for example: it is said, and the list is read again.
                    Err(Trouble::Said { text, .. }) => {
                        ui.toast(&text);
                        ui.refresh();
                    }
                    Err(t) => ui.show_trouble(&t),
                    // The document of a file, which was not asked for.
                    Ok(_) => ui.show_trouble(&Trouble::Silent {
                        details: "panpak inspect: a document without the app".into(),
                    }),
                }
            },
        );
    }

    fn show_app(&self, app: &App, permissions: &Permissions) {
        let page = self.app_page(app, permissions);
        self.nav.push(&page);
    }

    /// The page that is open, made again for an app that changed.
    fn page_again(&self, app: &App) {
        let (ui, panpak, id, old) = (
            self.clone(),
            self.panpak.clone(),
            app.id.clone(),
            app.clone(),
        );
        away(
            move || panpak.inspect(&id),
            move |r| {
                let same = ui
                    .page
                    .borrow()
                    .as_ref()
                    .is_some_and(|p| p.app.id == old.id);
                if !same {
                    return;
                }
                let (app, permissions) = match r {
                    Ok(Inspected {
                        app: Some(app),
                        permissions,
                    }) if app.status != "data-only" => (app, permissions),
                    Ok(_) => return ui.no_longer(&old),
                    Err(t @ Trouble::Gone { .. }) => return ui.lost(&t),
                    // Slow, for example: what is shown stays.
                    Err(_) => return,
                };
                let scrolled = |ui: &Ui| {
                    let page = ui.page.borrow();
                    let says = page.as_ref().map(|p| p.says.clone())?;
                    let s = says.ancestor(gtk::ScrolledWindow::static_type());
                    Some(s.and_downcast::<gtk::ScrolledWindow>()?.vadjustment())
                };
                let value = scrolled(&ui).map(|a| a.value());
                let first = ui.nav.navigation_stack().item(0).and_downcast();
                let Some(first) = first else { return };
                let page = ui.app_page(&app, &permissions);
                ui.nav.replace(&[first, page]);
                if let Some(open) = ui.page.borrow().as_ref().and_then(|p| p.open.clone()) {
                    open.grab_focus();
                }
                if let (Some(at), Some(value)) = (scrolled(&ui), value) {
                    glib::idle_add_local_once(move || at.set_value(value));
                }
            },
        );
    }

    fn app_page(&self, app: &App, permissions: &Permissions) -> adw::NavigationPage {
        let head = boxed(gtk::Orientation::Horizontal, 20);
        head.append(&self.app_icon(app, 80));
        let names = boxed(gtk::Orientation::Vertical, 3);
        names.set_hexpand(true);
        names.set_valign(gtk::Align::Center);
        let title = short_title(&app.name, &["app-title"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        names.append(&title);
        let version = plain_version(app);
        let size = label(version, &["head-text"]);
        size.set_visible(!version.is_empty());
        names.append(&size);
        if let Some(apart) = &app.apart {
            names.append(&label(apart, &["head-text"]));
        }
        let p = &permissions.protection;
        let open = ["off", "asks", "does_not_open"].contains(&p.key.as_str());
        if open {
            let level = if app.full_access.is_some() {
                "warn"
            } else {
                "bad"
            };
            names.append(&not_applied(level));
        }
        let (open_it, update) = self.buttons(app, "main");
        let button = boxed(gtk::Orientation::Horizontal, 0);
        button.add_css_class("buttons");
        if let Some(b) = &open_it {
            button.append(b);
        }
        head.append(&apart(&names, &button));
        // Counting reads every folder of the app: the page does not wait for it.
        let (panpak, id, version) = (self.panpak.clone(), app.id.clone(), version.to_string());
        away(
            move || panpak.sizes(&id),
            move |s| {
                if let Some(s) = s {
                    let both = [version.as_str(), s.app.text.as_str()];
                    let both: Vec<&str> = both.into_iter().filter(|t| !t.is_empty()).collect();
                    size.set_label(&both.join(", "));
                    size.set_visible(true);
                }
            },
        );

        let content = boxed(gtk::Orientation::Vertical, 18);
        let says = boxed(gtk::Orientation::Vertical, 18);
        content.append(&says);
        let parts = Parts {
            app: app.clone(),
            says,
            open: open_it,
            update,
            row: None,
            ring: None,
            coming: glib::WeakRef::new(),
            remove: (app.id != APP_ID).then(|| self.remove_line(app)),
        };
        self.paint_parts(&parts, self.works.borrow().get(&app.id));
        let remove = parts.remove.as_ref().map(|r| r.row.clone());
        self.page.replace(Some(parts));
        self.paint_removal();
        if let Some(f) = &app.full_access {
            let line = boxed(gtk::Orientation::Horizontal, 0);
            line.add_css_class("line");
            line.append(&bold_first(&f.title, &f.text));
            content.append(&alone(&line, &["warn"]));
        } else if open {
            let line = boxed(gtk::Orientation::Horizontal, 0);
            line.add_css_class("line");
            let less = self.computer.borrow();
            let less = less.as_ref().filter(|c| c.key != "full");
            let title = less.map_or(p.text.as_str(), |l| l.title.as_str());
            let works = tr("{name} works without limits.").replace("{name}", &app.name);
            let rest = if p.key == "off" { &works } else { &p.note };
            line.append(&bold_first(title, rest));
            content.append(&alone(&line, &["bad"]));
        }

        // With no protection every permission is there, asked for or not.
        let known = |r: &&Row| permissions.know.iter().any(|k| k.key == r.id);
        let asked: Vec<&Row> = (permissions.can.iter())
            .filter(|r| {
                !["windows", "files-chosen", "no-view"].contains(&r.id.as_str()) && !known(r)
            })
            .collect();
        if !open && !asked.is_empty() {
            let group = rows();
            for r in asked {
                group.append(&row(&permission(r), false));
            }
            content.append(&section(tr("Permissions"), &group));
        }
        // Nothing is said of a protection that is whole. The rest is: a part of it, the yes to open without it, and a state that this window does not know.
        let whole = p.key == "on" && p.note.is_empty();
        let state = !open && !whole && p.key != "limited";
        if state || !permissions.know.is_empty() {
            let group = rows();
            if state {
                let title = tr("Protection: {state}").replace("{state}", &p.text);
                let (line, _) = notice("org.panpak.Panpak-security-low-symbolic", &title, &p.note);
                line.add_css_class("know");
                group.append(&row(&line, false));
            }
            for k in &permissions.know {
                group.append(&row(&good_to_know(k), false));
            }
            content.append(&section(tr("Good to know"), &group));
        }
        let last = rows();
        if !app.made.text.is_empty() {
            let (line, words) = notice(
                "org.panpak.Panpak-avatar-default-symbolic",
                tr("Who made it"),
                &app.made.text,
            );
            for text in
                std::iter::once(&app.made.from).chain(app.updates.changes.iter().map(|c| &c.text))
            {
                if !text.is_empty() {
                    words.append(&label(text, &["secondary"]));
                }
            }
            // For who asks for help: nothing here has to be understood.
            let id = tr("Id: {id}").replace("{id}", &app.id);
            expander(&words, tr("Show details"), &id).add_css_class("secondary");
            last.append(&row(&line, false));
        }
        if let Some(r) = &remove {
            last.append(r);
        }
        if last.first_child().is_some() {
            content.append(&last);
        }
        page(&app.name, &head, &content, &adw::HeaderBar::new())
    }

    /// What a page says before the permissions: what waits, what went wrong, the update.
    fn page_says(&self, p: &Parts, work: Option<&Work>) {
        let (app, content) = (&p.app, &p.says);
        let warning = "org.panpak.Panpak-dialog-warning-symbolic";
        let bad = |title: &str, text: &str, detail: &str| {
            let (line, words) = notice(warning, title, text);
            if !detail.is_empty() {
                expander(&words, tr("Show details"), detail).add_css_class("secondary");
            }
            content.append(&alone(&line, &["refused"]));
            line
        };
        match work {
            Some(Work::Failed(f) | Work::NotChecked(f)) => {
                bad(f.said(), &f.text, &f.detail).append(&p.update)
            }
            Some(Work::NotOpened { text, details }) => {
                bad(text, "", details);
            }
            _ => {}
        }
        if let Some(r) = &app.updates.refused {
            let (line, words) = notice(
                "org.panpak.Panpak-dialog-warning-symbolic",
                &r.title,
                &r.text,
            );
            let more = expander(&words, tr("Show details"), &r.detail);
            more.add_css_class("secondary");
            content.append(&alone(&line, &["refused"]));
        }
        // What waits for an answer is said here too: the list does not follow the person.
        for w in &app.waiting {
            let icon = if w.kind == "does_not_start" {
                warning
            } else {
                "org.panpak.Panpak-folder-download-symbolic"
            };
            let (line, words) = notice(icon, &w.text, "");
            // Until the window can ask it, the terminal does.
            if w.kind == "new_permissions" {
                let command = label(&format!("panpak update {}", app.id), &["secondary"]);
                command.set_selectable(true);
                words.append(&command);
            }
            content.append(&alone(&line, &[]));
        }
        let coming = self.coming.borrow().contains_key(&app.id);
        let going = match work {
            _ if coming => Some(tr("Opening…").to_string()),
            Some(Work::Updating) => Some(updating(app)),
            Some(Work::Waiting) => Some(tr("Waiting").to_string()),
            Some(Work::Updated(v)) => Some(updated(v)),
            Some(Work::Staged(text)) => Some(text.clone()),
            Some(w @ (Work::Checking | Work::Downloading(_))) => Some(search::said(w)),
            _ => None,
        };
        // The button of an update that did not work is beside the reason.
        let failed = matches!(work, Some(Work::Failed(_) | Work::NotChecked(_)));
        let must = must_update(app).filter(|_| going.is_none());
        let text = match (&going, must, app.updates.state.as_str()) {
            (Some(text), ..) => text.as_str(),
            (None, Some(l), _) => l.text.as_str(),
            (None, None, "ready") if !failed => app.updates.text.as_str(),
            (None, None, "needs_newer_panpak") => tr("Panpak needs to be updated"),
            _ => "",
        };
        if !text.is_empty() {
            let (icon, classes): (_, &[&str]) = match must {
                Some(_) => (warning, &["refused"]),
                None => ("org.panpak.Panpak-folder-download-symbolic", &[]),
            };
            let (line, _) = notice(icon, text, "");
            if must.is_some() {
                line.append(&self.why_update(app));
            }
            if !failed {
                line.append(&p.update);
            }
            content.append(&alone(&line, classes));
        }
        for text in others(app).map(|l| &l.text).chain(&app.problems) {
            let (line, _) = notice("org.panpak.Panpak-dialog-warning-symbolic", text, "");
            content.append(&alone(&line, &["refused"]));
        }
        content.set_visible(content.first_child().is_some());
    }
}

/// A message at the bottom of `over`. Its text goes on in the next lines: the title of a toast is one line, and is cut.
fn message(over: &adw::ToastOverlay, text: &str) -> adw::Toast {
    let words = label(text, &["message"]);
    words.set_natural_wrap_mode(gtk::NaturalWrapMode::Inherit);
    // For some frames after it appears and after each new width of the window: the widgets have their size only then.
    let over = over.downgrade();
    let soon = move |w: &gtk::Label| {
        let (over, left) = (over.clone(), Cell::new(10));
        w.add_tick_callback(move |w, _| {
            if let Some(over) = over.upgrade() {
                fit(&over, w);
            }
            left.set(left.get() - 1);
            glib::ControlFlow::from(left.get() > 0)
        });
    };
    words.connect_map(move |w| {
        soon(w);
        let (soon, at, was) = (soon.clone(), w.downgrade(), RefCell::new(None));
        let surface = w.native().and_then(|n| n.surface());
        was.replace(surface.as_ref().map(|s| {
            s.connect_width_notify(move |_| {
                if let Some(w) = at.upgrade() {
                    soon(&w);
                }
            })
        }));
        w.connect_unmap(move |_| {
            if let (Some(s), Some(h)) = (&surface, was.take()) {
                s.disconnect(h);
            }
        });
    });
    // (the title is for what reads the toast without drawing it)
    adw::Toast::builder()
        .title(text.replace('\n', " "))
        .use_markup(false)
        .custom_title(&words)
        .priority(adw::ToastPriority::High)
        .build()
}

/// The library makes a message as high as its text is in the width that it would like, also where there is less. So the text likes what is left beside the buttons.
fn fit(over: &adw::ToastOverlay, words: &gtk::Label) {
    let wants = |w: &gtk::Widget| w.measure(gtk::Orientation::Horizontal, -1).1;
    let up = std::iter::successors(words.parent(), |w| w.parent());
    let Some(toast) = up.into_iter().find(|w| w.css_name() == "toast") else {
        return;
    };
    let others = wants(&toast) - wants(words.upcast_ref());
    let m = words.pango_context().metrics(None, None);
    let one = m.approximate_char_width().max(m.approximate_digit_width()) / pango::SCALE;
    // (the margins around a message)
    let chars = |window: i32| ((window - 24 - others) / one.max(1)).clamp(8, 44);
    words.set_max_width_chars(chars(over.width()));
    // Never narrower than in the narrowest window: a library of before 1.6 makes the window as high as the text would be in its least width.
    words.set_width_chars(chars(NARROWEST));
    // While a message stays until it is closed, a page can be scrolled so far that nothing is below it.
    thread_local!(static ROOM: (gtk::CssProvider, Cell<i32>) = {
        let p = gtk::CssProvider::new();
        let display = gtk::gdk::Display::default().expect("a display");
        gtk::style_context_add_provider_for_display(&display, &p, gtk::STYLE_PROVIDER_PRIORITY_USER);
        (p, Cell::new(0))
    });
    let width = wants(&toast).min(over.width() - 24);
    let height = toast.measure(gtk::Orientation::Vertical, width).1;
    ROOM.with(|(p, was)| {
        if was.replace(height) != height {
            let css = ".said .column:not(.head) { padding-bottom: ";
            p.load_from_string(&format!("{css}{}px; }}", height + 48));
        }
    });
}

/// "Updated to version 2.0" is said until the window is closed or the app is opened, unless the app is at another version or there is something else to say of it.
fn still_updated(app: &App, version: &str) -> bool {
    (version.is_empty() || version == app.version)
        && !app.updates.now
        && !["ready", "needs_newer_panpak"].contains(&app.updates.state.as_str())
        && app.updates.refused.is_none()
        && app.waiting.is_empty()
        && app.status == "ok"
        && app.problems.is_empty()
        && must_update(app).is_none()
        && others(app).next().is_none()
}

/// A name in a message: one with no end is cut, not the sentence.
fn short(name: &str) -> String {
    const MOST: usize = 40;
    if name.chars().count() <= MOST {
        return name.to_string();
    }
    let cut: String = name.chars().take(MOST - 1).collect();
    format!("{}…", cut.trim_end())
}

fn updated(version: &str) -> String {
    if version.is_empty() {
        return tr("Updated").to_string();
    }
    tr("Updated to version {version}").replace("{version}", version)
}

/// How an app is named where nothing else tells it from another one: for a screen reader, which hears one thing at a time.
fn called(app: &App) -> String {
    match &app.apart {
        Some(a) => format!("{}, {a}", app.name),
        None => app.name.clone(),
    }
}

/// A title in a band, which does not scroll: a very long one is cut, so that the page keeps its room.
fn short_title(text: &str, classes: &[&str]) -> gtk::Label {
    let l = label(text, classes);
    l.set_lines(3);
    l.set_ellipsize(pango::EllipsizeMode::End);
    l
}

/// The triangle beside words that say it all.
fn warning_icon() -> gtk::Image {
    let i = gtk::Image::from_icon_name("org.panpak.Panpak-dialog-warning-symbolic");
    i.set_accessible_role(gtk::AccessibleRole::Presentation);
    i
}

/// The warning in the band of a page.
fn not_applied(level: &str) -> gtk::Box {
    let mark = boxed(gtk::Orientation::Horizontal, 7);
    mark.set_css_classes(&["head-mark", level]);
    mark.append(&warning_icon());
    mark.append(&label(tr("Panpak protection not applied"), &[]));
    mark
}

/// Our logo.
fn logo(side: i32) -> gtk::Image {
    gtk::Image::builder()
        .accessible_role(gtk::AccessibleRole::Presentation)
        .icon_name(APP_ID)
        .pixel_size(side)
        .valign(gtk::Align::Center)
        .build()
}

fn heading(text: &str) -> gtk::Label {
    let l = label(text, &["section"]);
    l.set_accessible_role(gtk::AccessibleRole::Heading);
    l
}

fn section(title: &str, group: &gtk::ListBox) -> gtk::Box {
    let b = boxed(gtk::Orientation::Vertical, 12);
    b.append(&heading(title));
    b.append(group);
    b
}

/// The version without what follows it in the list.
fn plain_version(app: &App) -> &str {
    let more = ["current", "none"].contains(&app.updates.state.as_str());
    match app.version_text.rsplit_once(", ") {
        Some((v, _)) if more => v,
        _ => &app.version_text,
    }
}

/// The line of an app in protected mode for which the update is all that it takes.
fn must_update(app: &App) -> Option<&contract::Keyed> {
    app.lines.iter().find(|l| l.key == "must_update")
}

/// What is said while the update of an app is done.
fn updating(app: &App) -> String {
    match app.updates.ready.as_deref().filter(|v| !v.is_empty()) {
        Some(v) => tr("Updating to {version}").replace("{version}", v),
        None => tr("Updating").to_string(),
    }
}

/// The lines of an app that no other place of the window says.
fn others(app: &App) -> impl Iterator<Item = &contract::Keyed> {
    let said = |k: &str| ["current", "by_hand", "refused", "must_update"].contains(&k);
    // An app that does not start waits for an answer, which says it.
    app.lines
        .iter()
        .filter(move |l| !said(&l.key) && !(l.key == "does_not_start" && !app.waiting.is_empty()))
}

/// A text with the address of the page as a link. It can be selected, so it can be copied where the link does not open.
fn with_link(text: &str) -> gtk::Label {
    let l = centred("");
    let whole = glib::markup_escape_text(text);
    let link = format!("<a href=\"https://{PAGE}\">{PAGE}</a>");
    l.set_markup(&whole.replace(PAGE, &link));
    l
}

fn centred(text: &str) -> gtk::Label {
    let l = label(text, &[]);
    l.set_selectable(true);
    l.set_justify(gtk::Justification::Center);
    l.set_xalign(0.5);
    l
}

/// A link that opens a longer explanation below it. The words of a package are never markup: only the link is ours.
fn expander(words: &gtk::Box, link: &str, detail: &str) -> gtk::Label {
    let text = label("", &[]);
    let escaped = glib::markup_escape_text(link);
    // GTK gives a screen reader the title of a link, else its address: the title has the words.
    text.set_markup(&format!(
        "<a href=\"more\" title=\"{escaped}\">{escaped}</a>"
    ));
    words.append(&text);
    let long = label(detail, &["long"]);
    long.set_visible(false);
    words.append(&long);
    text.connect_activate_link(move |text, _| {
        long.set_visible(!long.is_visible());
        // It opens below, where the focus is not: a screen reader is told.
        if long.is_visible() {
            say(text, &long.label());
        }
        glib::Propagation::Stop
    });
    text
}

/// A permission: its name in bold and a short text.
fn permission(p: &Row) -> gtk::Box {
    let theme = gtk::IconTheme::for_display(&gdk::Display::default().expect("a display"));
    // The document names icons of the theme. Ours are outlines, the same on every desktop; one that nobody has is no picture of a mistake.
    // Only a name that ends so takes the colour of the text.
    let name = p.icon.strip_suffix("-symbolic").unwrap_or(&p.icon);
    let ours = format!("org.panpak.Panpak-{name}-symbolic");
    let icon = [ours.as_str(), p.icon.as_str()]
        .into_iter()
        .find(|name| theme.has_icon(name))
        .unwrap_or("org.panpak.Panpak-dialog-information-symbolic");
    let folders = match p.subjects.as_slice() {
        [first @ .., last] if !first.is_empty() => tr("{first} and {last}")
            .replace("{last}", last)
            .replace("{first}", &first.join(", ")),
        names => names.concat(),
    };
    let named = |text: &str| text.replace("{folders}", &folders);
    let writes = named(tr("It can read, change and delete the files in {folders}."));
    let reads = named(tr("It can read the files in {folders}."));
    let (title, text) = match p.id.as_str() {
        "folder-write" if !folders.is_empty() => (tr("Your folders"), writes.as_str()),
        "folder-read" if !folders.is_empty() => (tr("Your folders"), reads.as_str()),
        "network-any" => (tr("Internet access"), tr("Sites and network services")),
        "printing" => (tr("Print"), ""),
        "notifications" => (tr("Notifications"), ""),
        _ if p.title.is_empty() => (p.text.as_str(), ""),
        _ => (p.title.as_str(), p.text.as_str()),
    };
    let (line, words) = notice(icon, title, text);
    if !p.more.is_empty() && !p.detail.is_empty() {
        expander(&words, &p.more, &p.detail).add_css_class("secondary");
    }
    line
}

/// A line of "Good to know": yellow and round, a sentence in bold and what follows it.
fn good_to_know(k: &Know) -> gtk::Box {
    let icon = if k.key == "x11" {
        "org.panpak.Panpak-windows-symbolic"
    } else {
        "org.panpak.Panpak-security-low-symbolic"
    };
    let (line, words) = notice(icon, &k.title, &k.text);
    line.add_css_class("know");
    // Round, however long the words are.
    if let Some(icon) = line.first_child() {
        icon.set_valign(gtk::Align::Center);
    }
    expander(&words, &k.more, &k.detail).add_css_class("secondary");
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
    menu.append(Some(tr("Check for updates")), Some("app.check"));
    menu.append(
        Some(tr("Protection of this computer")),
        Some("app.protection"),
    );
    menu.append(Some(tr("About Panpak")), Some("app.about"));
    let bar = adw::HeaderBar::new();
    let band = boxed(gtk::Orientation::Horizontal, 18);
    let titles = boxed(gtk::Orientation::Vertical, 3);
    titles.set_hexpand(true);
    titles.set_valign(gtk::Align::Center);
    let summary = label("", &["head-text"]);
    let title = label(tr("Your apps"), &["list-title"]);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    titles.append(&title);
    titles.append(&summary);
    let left = boxed(gtk::Orientation::Horizontal, 18);
    left.set_hexpand(true);
    left.append(&logo(60));
    left.append(&titles);
    let search = gtk::SearchEntry::builder()
        .placeholder_text(tr("Search your apps"))
        .valign(gtk::Align::Center)
        .width_request(272)
        .build();
    search.update_property(&[gtk::accessible::Property::Label(tr("Search your apps"))]);
    band.append(&left);
    band.append(&search);
    bar.pack_end(
        &gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text(tr("Main menu"))
            .primary(true)
            .menu_model(&menu)
            .build(),
    );
    let first = boxed(gtk::Orientation::Vertical, 26);
    let nav = adw::NavigationView::new();
    let list = page("Panpak", &band, &first, &bar);
    list.add_css_class("list");
    list.set_tag(Some(LIST));
    nav.add(&list);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&nav));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Panpak")
        .icon_name(APP_ID)
        .default_width(744)
        .default_height(694)
        .width_request(NARROWEST)
        .height_request(360)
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
                    .license_type(gtk::License::Custom)
                    .license("Apache-2.0 OR MIT")
                    .build()
                    .present(Some(&window));
            }
        })
        .build();
    app.add_action_entries([about]);
    let protection = gio::SimpleAction::new("protection", None);
    protection.set_enabled(false);
    app.add_action(&protection);
    let check = gio::SimpleAction::new("check", None);
    follow_scheme(&window);
    // Where they do not fit side by side, the search goes below the title.
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        620.0,
        adw::LengthUnit::Px,
    ));
    narrow.add_setter(
        &band,
        "orientation",
        Some(&gtk::Orientation::Vertical.to_value()),
    );
    // (the class only takes less room at the sides)
    let w = window.clone();
    narrow.connect_apply(move |_| w.add_css_class("narrow"));
    let w = window.clone();
    narrow.connect_unapply(move |_| w.remove_css_class("narrow"));
    window.add_breakpoint(narrow);
    let ui = Ui {
        panpak,
        window,
        nav,
        toasts,
        first,
        summary,
        search,
        nothing: label(tr("No app with this name"), &["plain"]),
        groups: Rc::default(),
        computer: Rc::default(),
        protection,
        tries: Rc::default(),
        asked: Rc::default(),
        icons: Rc::default(),
        pictures: Rc::default(),
        shown: Rc::default(),
        read: Rc::default(),
        rows: Rc::default(),
        page: Rc::default(),
        works: Rc::default(),
        opening: Rc::default(),
        coming: Rc::default(),
        removals: Rc::default(),
        stays: Rc::default(),
        queue: Rc::default(),
        updating: Rc::default(),
        all: Rc::default(),
        checking: Rc::default(),
        meant: Rc::default(),
        places: Rc::default(),
        settle: Rc::new(Cell::new(Duration::from_secs(1))),
        check: check.clone(),
        menu,
    };
    let of = ui.clone();
    check.connect_activate(move |_, _| of.check_or_stop());
    app.add_action(&check);
    let of = ui.clone();
    ui.window.connect_is_active_notify(move |w| {
        if !w.is_active() {
            // Another window is in front: that of the app, or a question about it.
            of.opened(None);
        }
        if w.is_active() && of.read.get().is_some_and(|t| t.elapsed() > FRESH) {
            of.refresh();
        }
    });
    let of = ui.clone();
    // Nobody shows its work any more.
    ui.nav.connect_popped(move |_, _| of.page_left());
    let of = ui.clone();
    ui.search
        .connect_search_changed(move |s| of.find(&s.text()));
    let of = ui.clone();
    ui.protection
        .connect_activate(move |_, _| of.show_protection());
    ui.load();
    ui.window.present();
    ui
}

/// With a `GTK_THEME` libadwaita leaves its own style out. The person may have set one, and a runtime from before gave it on a dark desktop. This window follows the desktop by itself. Called before any thread is started.
fn own_style() {
    std::env::remove_var("GTK_THEME");
}

fn main() -> glib::ExitCode {
    own_style();
    // Before any other thread or program: none may see the channel.
    let given = channel::given();
    gio::resources_register_include!("panpak.gresource").expect("the resources of the program");
    // The desktop finds the menu entry, and the icon, by this name. GTK takes the one of the program when there is no bus.
    glib::set_prgname(Some(APP_ID));
    let panpak = match given {
        channel::Given::Question(panpak) => return question::run(panpak),
        given => Panpak::of_this_computer(given),
    };
    let app = adw::Application::builder().application_id(APP_ID).build();
    // A second start shows the window that is there.
    app.connect_activate(move |app| match app.active_window() {
        Some(w) => w.present(),
        None => {
            build(app, panpak.clone());
        }
    });
    app.run()
}

#[cfg(test)]
#[path = "../../testsupport/testtmp.rs"]
mod testtmp;
#[cfg(test)]
mod window_tests;
