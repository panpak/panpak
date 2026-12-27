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
            program: "/nowhere/panpak".into(),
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

    // From before the contract, and of a later one that says how it is updated.
    ui.panpak.program = fake.program("exit 1");
    ui.load();
    ui.wait_for(tr("Panpak needs to be updated"));
    link(&ui);
    let mut later = example("version");
    later["panpak_json"] = json!(9);
    later["data"]["json"] = json!({ "min": 8, "max": 9 });
    later["data"]["how_to_update"] = json!("Install the updates of your system.");
    ui.panpak.program = fake.says(&[("version", later)]);
    ui.load();
    ui.wait_for("Install the updates of your system.");

    // No answer: the details only after some tries, and "Try again" is what Enter presses.
    ui.panpak.program = fake.program("echo stuck >&2; exec sleep 60");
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
    ui.panpak.program = fake.says(&[("version", version.clone()), ("list", said)]);
    ui.load();
    ui.wait_for("The app's <b>list</b> & more");

    // No app: a sentence, and no button that does nothing.
    let mut empty = example("list");
    empty["data"]["apps"] = json!([]);
    ui.panpak.program = fake.says(&[("version", version.clone()), ("list", empty)]);
    ui.load();
    ui.wait_for(tr("No apps yet"));
    assert!(ui.button(tr("Try again")).is_none() && ui.button(tr("Close")).is_none());

    // Two apps, one of which waits for an answer and is not whole, and what is left of a third.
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
    let doc = page.clone();
    let one = list["data"]["apps"][0].clone();
    let (mut two, mut gone) = (one.clone(), one.clone());
    two["id"] = json!("org.example.two");
    two["name"] = json!("<b>Two</b>");
    two["version_text"] = json!("9".repeat(300));
    two["problems"] = json!(["its files are missing"]);
    two["waiting"] = json!([{ "kind": "x", "text": "Two asks something", "actions": [] }]);
    gone["status"] = json!("data-only");
    gone["name"] = json!("Gone");
    list["data"]["apps"] = json!([one, two, gone]);
    ui.panpak.program = fake.says(&[
        ("version", version),
        ("list", list),
        ("inspect", page),
        ("icon", example("icon")),
    ]);
    ui.load();
    ui.wait_for("<b>Two</b>");
    let texts = ui.texts();
    for t in [
        tr("Waiting for your answer"),
        "Two asks something",
        tr("Your apps"),
        "Contract",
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

    // The page of an app: every permission of the document with its words.
    let open = |ui: &Ui| {
        let lists: Vec<gtk::ListBox> = ui.of_type();
        let list = lists.last().unwrap();
        list.emit_by_name::<()>("row-activated", &[&list.row_at_index(0).unwrap()]);
    };
    // Two clicks open one page.
    open(&ui);
    open(&ui);
    ui.wait_for(tr("What it can do"));
    std::thread::sleep(Duration::from_millis(300));
    while glib::MainContext::default().iteration(false) {}
    assert_eq!(ui.nav.navigation_stack().n_items(), 2);
    fits(&ui);
    let texts = ui.texts();
    for r in doc["data"]["permissions"]["can"].as_array().unwrap() {
        let s = |k: &str| r[k].as_str().unwrap();
        let drawn =
            |t: &&String| t.contains(s("text")) && t.contains(s("title")) && t.contains(s("more"));
        assert!(texts.iter().any(|t| drawn(&t)), "{}", s("text"));
        // The long explanation is behind its link.
        assert!(s("detail").is_empty() || !texts.iter().any(|t| t == s("detail")));
    }
    let p = &doc["data"]["permissions"]["protection"]["text"];
    assert!(texts.iter().any(|t| t == p.as_str().unwrap()), "{texts:?}");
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
    ui.panpak.program = fake.program(&docs("exec sleep 5"));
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
