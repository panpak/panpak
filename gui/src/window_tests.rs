// SPDX-License-Identifier: MIT OR Apache-2.0
//! The window on a display (tests/window.sh gives it a headless one), with a `panpak` made of the examples of the contract: what a person reads on each page.
use super::*;
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    time::{Duration, Instant},
};

struct Fake {
    dir: PathBuf,
}

impl Fake {
    fn new() -> Fake {
        let dir = std::env::temp_dir().join(format!("panpak-window-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Fake { dir }
    }

    /// A program that answers each command with the document of that name, when there is one.
    fn says(&self, docs: &[(&str, Value)]) -> PathBuf {
        for (name, doc) in docs {
            fs::write(self.dir.join(name), doc.to_string()).unwrap();
        }
        self.program(&format!("cat '{}'/$1", self.dir.display()))
    }

    fn program(&self, text: &str) -> PathBuf {
        let p = self.dir.join("panpak");
        // Another file each time: a program that runs cannot be written.
        let _ = fs::remove_file(&p);
        fs::write(&p, format!("#!/bin/sh\n{text}\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }
}

fn example(name: &str) -> Value {
    let p = contract::examples().join(format!("{name}.json"));
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}

/// Every widget below `w` that is on the page, in order.
fn all(w: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
    if !w.is_visible() {
        return;
    }
    out.push(w.clone());
    let mut next = w.first_child();
    while let Some(c) = next {
        all(&c, out);
        next = c.next_sibling();
    }
}

impl Ui {
    fn of_type<T: IsA<gtk::Widget>>(&self) -> Vec<T> {
        let mut out = Vec::new();
        let page = self.nav.visible_page().unwrap();
        all(page.upcast_ref(), &mut out);
        out.into_iter().filter_map(|w| w.downcast().ok()).collect()
    }

    fn texts(&self) -> Vec<String> {
        let l: Vec<gtk::Label> = self.of_type();
        l.iter().map(|l| l.text().to_string()).collect()
    }

    fn button(&self, words: &str) -> Option<gtk::Button> {
        let b: Vec<gtk::Button> = self.of_type();
        b.into_iter().find(|b| b.label().as_deref() == Some(words))
    }

    /// Lets the window work until its page has this text.
    fn wait_for(&self, text: &str) {
        self.wait(text, || self.texts().iter().any(|t| t == text));
    }

    fn wait(&self, what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < end, "{what}: {:?}", self.texts());
            while glib::MainContext::default().iteration(false) {}
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn a_picture_is_of_a_known_type_and_has_its_bytes() {
    let of = |kind: &str, bytes: &[u8]| {
        picture(&Icon {
            kind: kind.into(),
            data: glib::base64_encode(bytes).into(),
        })
        .is_some()
    };
    let png = include_bytes!("../../panpak-icon/tests/data/ok-48-rgba.png");
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"/>";
    assert!(of("image/png", png) && of("image/svg+xml", svg));
    assert!(!of("image/webp", png) && !of("image/png", svg) && !of("image/svg+xml", png));
    assert!(!of("image/png", &png[..40]) && !of("image/png", b""));
    let mut large = png.to_vec();
    large.resize(ICON_MOST + 1, 0);
    assert!(!of("image/png", &large));
}

/// `tr` for a text that is not written in its call.
fn pairs_of(text: &'static str) -> &'static str {
    tr(text)
}

/// One test: GTK stays in the thread that started it.
#[test]
#[ignore = "needs a display: tests/window.sh"]
fn every_page() {
    gio::resources_register_include!("panpak.gresource").unwrap();
    let fake = Fake::new();
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    // In the narrowest window that the app allows, when asked: nothing on a page wants more.
    let narrow = std::env::var_os("PANPAK_TEST_NARROW").is_some();
    let mut ui = build(
        &app,
        Panpak {
            way: contract::Way::Program("/nowhere/panpak".into()),
            patience: Duration::from_secs(1),
        },
    );

    if narrow {
        ui.window.set_default_size(360, 694);
    }
    let fits = |ui: &Ui| {
        assert!(
            !narrow || ui.window.width() == 360,
            "{} px",
            ui.window.width()
        );
    };

    // No program at all.
    ui.wait_for(tr("The installation of Panpak is incomplete"));
    ui.wait_for(tr(
        "Install Panpak again: the instructions are at panpak.org/update",
    ));
    assert!(ui.button(tr("Close")).is_some() && ui.button(tr("Copy the details")).is_none());
    let link = |ui: &Ui| {
        let l: Vec<gtk::Label> = ui.of_type();
        let l = l.into_iter().find(|l| l.text().contains(PAGE)).unwrap();
        assert!(l.is_selectable() && l.is_focusable());
        assert!(l
            .label()
            .contains("<a href=\"https://panpak.org/update\">panpak.org/update</a>"));
    };
    link(&ui);
    fits(&ui);

    // In the view, with no channel or one that ends: the reason, and nothing to try again.
    ui.panpak.way = contract::Way::None(contract::Trouble::Copy);
    ui.load();
    ui.wait_for(tr("This copy of Panpak cannot manage apps"));
    ui.wait_for(tr("Open Panpak from the app menu."));
    assert!(ui.button(tr("Close")).is_some() && ui.button(tr("Try again")).is_none());
    fits(&ui);
    let (mine, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    ui.panpak.way = contract::Way::Channel(channel::Channel::of(mine).unwrap());
    // One that is stopped, and then one that ended: only opening the window again helps.
    let gone = |ui: &Ui| {
        ui.wait_for(tr(
            "Close Panpak and open it again. If it happens again, restart the computer.",
        ));
        assert!(ui.button(tr("Close")).is_some() && ui.button(tr("Try again")).is_none());
        fits(ui);
    };
    ui.load();
    gone(&ui);
    drop(theirs);
    let (mine, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    drop(theirs);
    ui.panpak.way = contract::Way::Channel(channel::Channel::of(mine).unwrap());
    ui.load();
    gone(&ui);

    // From before the contract, and of a later one that says how it is updated.
    ui.panpak.way = contract::Way::Program(fake.program("exit 1"));
    ui.load();
    ui.wait_for(tr("Panpak needs to be updated"));
    link(&ui);
    let mut later = example("version");
    later["panpak_json"] = json!(9);
    later["data"]["json"] = json!({ "min": 8, "max": 9 });
    later["data"]["how_to_update"] = json!("Install the updates of your system.");
    ui.panpak.way = contract::Way::Program(fake.says(&[("version", later)]));
    ui.load();
    ui.wait_for("Install the updates of your system.");

    // No answer: the details only after some tries, and "Try again" is what Enter presses.
    ui.panpak.way = contract::Way::Program(fake.program("echo stuck >&2; exec sleep 60"));
    ui.tries.set(TRIES - 2);
    ui.load();
    ui.wait_for(tr("Panpak is not responding"));
    assert!(ui.button(tr("Copy the details")).is_none());
    let again = ui.button(tr("Try again")).unwrap();
    assert_eq!(
        gtk::prelude::GtkWindowExt::focus(&ui.window),
        Some(again.clone().upcast())
    );
    again.emit_clicked();
    ui.wait("the details", || {
        ui.button(tr("Copy the details")).is_some()
    });

    // An error of panpak, in its words as they are: a title is not markup.
    let mut said = example("error-not-installed");
    said["error"]["text"] = json!("The app's <b>list</b> & more");
    let version = example("version");
    ui.panpak.way =
        contract::Way::Program(fake.says(&[("version", version.clone()), ("list", said)]));
    ui.load();
    ui.wait_for("The app's <b>list</b> & more");

    // No app: a sentence, no search, and no button that does nothing.
    let mut empty = example("list");
    empty["data"]["apps"] = json!([]);
    ui.panpak.way =
        contract::Way::Program(fake.says(&[("version", version.clone()), ("list", empty)]));
    ui.load();
    ui.wait_for(tr("No apps installed"));
    assert!(!ui.search.is_visible());
    assert!(ui.button(tr("Try again")).is_none() && ui.button(tr("Close")).is_none());

    // Three apps: one waits for an answer and is not whole, one has full access and an update that was refused; and what is left of a fourth.
    let mut list = example("list");
    let mut page = example("inspect-permissions");
    page["data"]["app"] = list["data"]["apps"][0].clone();
    page["data"]["app"]["name"] = json!("A name without end ".repeat(16));
    // What a package can write into a permission, at its worst.
    let evil = "<a href=\"https://example.org\">x</a> & panpak.org/update";
    let rows = page["data"]["permissions"]["can"].as_array_mut().unwrap();
    let mut row = rows.last().unwrap().clone();
    for k in ["title", "text", "more", "detail"] {
        row[k] = json!(format!("{k} {evil}"));
    }
    row["icon"] = json!("no-such-icon-symbolic");
    row["level"]["key"] = json!("normal");
    rows.push(row);
    // What waits is said on the page too, and a state of the protection that this window does not know.
    page["data"]["app"]["waiting"] =
        json!([{ "kind": "does_not_start", "text": "It doesn't start", "actions": [] }]);
    page["data"]["permissions"]["protection"] =
        json!({ "key": "new", "text": "Another", "note": "Since today" });
    let doc = page.clone();
    let mut one = list["data"]["apps"][0].clone();
    let (mut two, mut three, mut gone) = (one.clone(), one.clone(), one.clone());
    two["id"] = json!("org.example.two");
    two["name"] = json!("<b>Two</b>");
    two["version_text"] = json!("9".repeat(300));
    two["problems"] = json!(["its files are missing"]);
    two["waiting"] = json!([{ "kind": "x", "text": "Two asks something", "actions": [] }]);
    one["updates"]["state"] = json!("needs_newer_panpak");
    one["waiting"] = json!([]);
    three["waiting"] = json!([{ "kind": "x", "text": "Three asks too", "actions": [] }]);
    three["id"] = json!("org.example.three");
    three["name"] = json!("Three");
    let full =
        json!({ "title": "It has <i>all</i>.", "text": "For its work.", "without": "Else less." });
    three["full_access"] = full;
    three["lines"] = json!([{ "key": "refused", "text": "It was refused" }]);
    three["updates"]["refused"] = json!({
        "code": "PANPAK-E1001", "date": 1, "title": "Refused", "text": "Not signed. It stays.", "detail": "A mistake.\n\nDo nothing. Go on.", "why": "Not signed.", "calm": "Do nothing."
    });
    gone["status"] = json!("data-only");
    gone["name"] = json!("Gone");
    list["data"]["apps"] = json!([one, two, three, gone]);
    ui.panpak.way = contract::Way::Program(fake.says(&[
        ("version", version),
        ("list", list),
        ("inspect", page),
        ("icon", example("icon")),
    ]));
    ui.load();
    ui.wait_for("<b>Two</b>");
    let texts = ui.texts();
    for t in [
        tr("Waiting for your answer"),
        "Two asks something",
        tr("Panpak needs to be updated"),
        "Three asks too",
        "It was refused",
        tr("Your apps"),
        tr("Updates"),
        tr("Updates"),
        "Contract",
        tr("Panpak protection not applied"),
        "It was refused",
        "its files are missing",
    ] {
        assert!(texts.iter().any(|x| x == t), "{t}: {texts:?}");
    }
    assert!(!texts.iter().any(|t| t == "Gone"), "{texts:?}");
    let drawn = |ui: &Ui, n: usize| {
        let i: Vec<gtk::Image> = ui.of_type();
        i.iter().filter(|i| i.paintable().is_some()).count() == n
    };
    ui.wait("the pictures of the apps", || drawn(&ui, 3));
    fits(&ui);

    // Each "i" opens the explanation of its warning, and not the page of the app.
    for (about, words) in [
        (
            "About the protection",
            ["It has <i>all</i>. For its work.", "Else less."],
        ),
        (
            "About the refused update",
            ["Not signed. A mistake.", "Do nothing. Go on."],
        ),
    ] {
        let about = pairs_of(about);
        let b: Vec<gtk::Button> = ui.of_type();
        let i = b
            .iter()
            .find(|b| b.tooltip_text().as_deref() == Some(about));
        i.unwrap().emit_clicked();
        let shown = |ui: &Ui| {
            let mut w = Vec::new();
            if let Some(d) = ui.window.visible_dialog() {
                all(d.upcast_ref(), &mut w);
            }
            w
        };
        let has = |ui: &Ui, t: &str| {
            let w = shown(ui);
            let mut l = w.iter().filter_map(|w| w.downcast_ref::<gtk::Label>());
            l.any(|l| l.text() == t)
        };
        ui.wait(about, || words.iter().all(|t| has(&ui, t)));
        let done = shown(&ui)
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Button>().ok());
        let done = done.filter(|b| b.label().as_deref() == Some(tr("Got it")));
        // libadwaita 1.5 does not close a dialog that is asked to in the instant in which it opens, before it is drawn. No person is that fast.
        let frames = Rc::new(std::cell::Cell::new(0));
        let count = frames.clone();
        ui.window.add_tick_callback(move |_, _| {
            count.set(count.get() + 1);
            glib::ControlFlow::from(count.get() < 10)
        });
        ui.wait("ten frames", || frames.get() >= 10);
        done.last().unwrap().emit_clicked();
        ui.wait("the list again", || ui.window.visible_dialog().is_none());
        assert_eq!(ui.nav.navigation_stack().n_items(), 1);
    }

    // Inside a row the Tab key stops once on each "i", and then leaves it. (The rows themselves want a keyboard, which this display does not have.)
    let rows: Vec<gtk::ListBoxRow> = ui.of_type();
    let mut stops = Vec::new();
    for line in rows.iter().filter_map(|r| r.child()) {
        gtk::prelude::GtkWindowExt::set_focus(&ui.window, None::<&gtk::Widget>);
        let mut n = 0;
        while line.child_focus(gtk::DirectionType::TabForward) {
            let on = gtk::prelude::GtkWindowExt::focus(&ui.window);
            let on = on.expect("a row holds the Tab key");
            assert!(on.has_css_class("info"), "{on:?}");
            n += 1;
            assert!(n < 5, "a row holds the Tab key");
        }
        stops.push(n);
    }
    assert_eq!(stops, [0, 2, 0]);

    // The search leaves the apps with these letters, and their groups.
    ui.search.set_text(" THREE");
    ui.wait("the search", || {
        let t = ui.texts();
        t.iter().any(|t| t == "Three") && !t.iter().any(|t| t == "Contract" || t == tr("Updates"))
    });
    ui.search.set_text("zzz");
    ui.wait_for(tr("No app with this name"));
    ui.search.set_text("");
    ui.wait_for("Contract");

    // The page of an app: every permission of the document with its words.
    let open = |ui: &Ui| {
        let lists: Vec<gtk::ListBox> = ui.of_type();
        let list = lists.last().unwrap();
        list.emit_by_name::<()>("row-activated", &[&list.row_at_index(0).unwrap()]);
    };
    // Two clicks open one page.
    open(&ui);
    open(&ui);
    ui.wait_for(tr("Permissions"));
    std::thread::sleep(Duration::from_millis(300));
    while glib::MainContext::default().iteration(false) {}
    assert_eq!(ui.nav.navigation_stack().n_items(), 2);
    fits(&ui);
    let texts = ui.texts();
    let has = |t: &str| texts.iter().any(|x| x == t);
    let state = tr("Protection: {state}").replace("{state}", "Another");
    assert!(has("It doesn't start") && has(&state) && has("Since today"));
    let known: Vec<&str> = (doc["data"]["permissions"]["know"]
        .as_array()
        .unwrap()
        .iter())
    .map(|k| {
        for part in ["title", "text", "more"] {
            assert!(has(k[part].as_str().unwrap()), "{k}");
        }
        k["key"].as_str().unwrap()
    })
    .collect();
    assert_eq!(known, ["limited", "x11"]);
    for r in doc["data"]["permissions"]["can"].as_array().unwrap() {
        let s = |k: &str| r[k].as_str().unwrap();
        match s("id") {
            // Every app has these two, and "Good to know" has the third.
            "windows" | "files-chosen" | "x11" => continue,
            "network-any" => assert!(has(tr("Internet access"))),
            "folder-write" | "folder-read" => {
                let names = r["subjects"].as_array().unwrap();
                let named = |t: &&String| names.iter().all(|n| t.contains(n.as_str().unwrap()));
                // Who can write says so, and is never shown as less than who can only read.
                let says = [
                    ["It can read the files", "Può leggere i file"],
                    [
                        "It can read, change and delete",
                        "Può leggere, modificare ed eliminare",
                    ],
                ][usize::from(s("id") == "folder-write")];
                let told = |t: &&String| says.iter().any(|w| t.starts_with(w));
                assert!(texts.iter().any(|t| named(&t) && told(&t)), "{names:?}");
            }
            _ => {
                for part in ["title", "text", "more"] {
                    assert!(s(part).is_empty() || has(s(part)), "{}", s(part));
                }
            }
        }
        // The long explanation is behind its link.
        assert!(s("detail").is_empty() || !has(s("detail")));
    }
    assert!(
        has(doc["data"]["app"]["made"]["text"].as_str().unwrap()),
        "{texts:?}"
    );
    let labels: Vec<gtk::Label> = ui.of_type();
    // Nothing of a package is a link: the only one of a permission is ours.
    for l in labels.iter().filter(|l| l.uses_markup()) {
        assert!(l.label().matches("<a ").count() <= 1, "{}", l.label());
        assert!(!l.label().contains("<a href=\"http"), "{}", l.label());
    }
    let more = labels
        .iter()
        .find(|l| l.label().contains("href=\"more\""))
        .unwrap();
    let before = labels.len();
    assert!(more.emit_by_name::<bool>("activate-link", &[&"more"]));
    assert_eq!(ui.of_type::<gtk::Label>().len(), before + 1);

    // An app that went away meanwhile: the person stays in the list.
    ui.nav.pop();
    ui.wait("the list again", || {
        ui.nav.visible_page().unwrap().title() == "Panpak"
    });
    ui.wait_for("<b>Two</b>");
    fs::write(
        fake.dir.join("inspect"),
        example("error-not-installed").to_string(),
    )
    .unwrap();
    open(&ui);
    let said = || {
        let mut w = Vec::new();
        all(ui.toasts.upcast_ref(), &mut w);
        w.iter()
            .filter_map(|w| w.downcast_ref::<gtk::Label>())
            .any(|l| l.text().contains("is not installed"))
    };
    ui.wait("what panpak says", said);
    ui.wait_for("<b>Two</b>");
    assert_eq!(ui.nav.visible_page().unwrap().title(), "Panpak");

    // An app whose page does not come: the person reads why, and is not left with the list as it was.
    // The details come at the third time, also when the list is good each time.
    let docs = |c: &str| format!("[ $1 = inspect ] && {c}\ncat '{}'/$1", fake.dir.display());
    ui.panpak.way = contract::Way::Program(fake.program(&docs("exec sleep 5")));
    for n in 1..=TRIES {
        open(&ui);
        ui.wait_for(tr("Panpak is not responding"));
        assert_eq!(ui.button(tr("Copy the details")).is_some(), n == TRIES);
        ui.button(tr("Try again")).unwrap().emit_clicked();
        ui.wait_for("<b>Two</b>");
    }
    ui.window.close();
    let _ = fs::remove_dir_all(&fake.dir);
}

/// A permission without a picture of ours would have the one of the theme, which is not the same on every desktop.
#[test]
fn every_permission_has_an_icon_of_ours() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let table = fs::read_to_string(root.join("../panpak-core/src/permissions.rs")).unwrap();
    let list = fs::read_to_string(root.join("data/resources.xml")).unwrap();
    // (the link of an address is the one name that does not end as the others)
    let names = table
        .split('"')
        .filter(|w| !w.contains(' ') && (w.ends_with("-symbolic") || *w == "emblem-symbolic-link"));
    let mut seen = 0;
    for n in names {
        let n = n.strip_suffix("-symbolic").unwrap_or(n);
        assert!(
            list.contains(&format!(">org.panpak.Panpak-{n}-symbolic.svg<")),
            "{n}"
        );
        seen += 1;
    }
    assert!(seen > 20, "{seen}");
}
