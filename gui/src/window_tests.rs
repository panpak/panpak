// SPDX-License-Identifier: MIT OR Apache-2.0
//! The window on a display (tests/window.sh gives it a headless one), with a `panpak` made of the examples of the contract: what a person reads on each page.
use super::*;
use serde_json::{json, Value};
use std::{
    fs,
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
        contract::program_file(&p, text);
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

/// Two pictures of the window, light and dark, in the folder `PANPAK_TEST_PICTURES`, when they are asked for.
fn shot(w: &adw::ApplicationWindow, name: &str) {
    let Some(dir) = std::env::var_os("PANPAK_TEST_PICTURES") else {
        return;
    };
    let n = SHOTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let style = adw::StyleManager::default();
    for (how, scheme) in [
        ("light", adw::ColorScheme::ForceLight),
        ("dark", adw::ColorScheme::ForceDark),
    ] {
        style.set_color_scheme(scheme);
        // After what moves has stopped.
        spin(700);
        let of = gtk::WidgetPaintable::new(Some(w));
        let s = gtk::Snapshot::new();
        of.snapshot(&s, w.width() as f64, w.height() as f64);
        let node = s.to_node().unwrap();
        let t = w.renderer().unwrap().render_texture(node, None);
        let file = format!("{how}-{name}-{}-{n}.png", w.width());
        t.save_to_png(PathBuf::from(&dir).join(file)).unwrap();
    }
    style.set_color_scheme(adw::ColorScheme::Default);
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

    // Here the buttons are pressed as soon as they are there; the moment in which they do nothing has its own steps.
    ui.settle.set(Duration::ZERO);
    if narrow {
        ui.window.set_default_size(360, 694);
    }
    let fits = |ui: &Ui| {
        assert!(
            !narrow || ui.window.width() == 360,
            "{} px",
            ui.window.width()
        );
        low(ui);
    };

    messages_at_the_bottom(&app, narrow, &fake);
    the_question(&app, narrow);
    the_process_of_a_question();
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
    // In protected mode: only opening it again helps, or the command where nothing looks for the update. No link, because none would open.
    for (by_hand, said) in [
        (
            false,
            &[
                "Close Panpak and open it again in a few minutes.",
                "If it happens again: panpak.org/update",
            ][..],
        ),
        (
            true,
            &["Automatic updates are off. To update Panpak: panpak update org.panpak.Panpak"],
        ),
    ] {
        ui.panpak.way = contract::Way::None(contract::Trouble::Protected { by_hand });
        ui.load();
        ui.wait_for(tr("Panpak needs to be updated"));
        for s in said {
            ui.wait_for(tr(s));
        }
        assert!(ui.button(tr("Close")).is_some() && ui.button(tr("Try again")).is_none());
        let l: Vec<gtk::Label> = ui.of_type();
        assert!(l.iter().all(|l| !l.label().contains("<a ")));
        assert_eq!(l.iter().filter(|l| l.is_selectable()).count(), said.len());
        fits(&ui);
    }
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

    // Inside a row the Tab key stops once on each "i" and on each button, and then leaves it. (The rows themselves want a keyboard, which this display does not have.)
    let rows: Vec<gtk::ListBoxRow> = ui.of_type();
    let mut stops = Vec::new();
    for line in rows.iter().filter_map(|r| r.child()) {
        gtk::prelude::GtkWindowExt::set_focus(&ui.window, None::<&gtk::Widget>);
        let mut n = 0;
        while line.child_focus(gtk::DirectionType::TabForward) {
            let on = gtk::prelude::GtkWindowExt::focus(&ui.window);
            let on = on.expect("a row holds the Tab key");
            assert!(
                on.has_css_class("info") || on.has_css_class("small"),
                "{on:?}"
            );
            n += 1;
            assert!(n < 5, "a row holds the Tab key");
        }
        stops.push(n);
    }
    assert_eq!(stops, [1, 3, 1]);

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
            "printing" => assert!(has(tr("Print"))),
            "notifications" => assert!(has(tr("Notifications"))),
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
                let and = tr("{first} and {last}")
                    .replace("{first}", "")
                    .replace("{last}", "");
                let last = |t: &&String| names.len() < 2 || t.contains(&and);
                let found = texts.iter().any(|t| named(&t) && told(&t) && last(&t));
                assert!(found, "{names:?}");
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
    open_and_update(&mut ui, &fake, &fits);
    ui.window.close();
    removals(&app, narrow, &fake, &fits);
    let _ = fs::remove_dir_all(&fake.dir);
}

/// "Remove…": with a `panpak` that asks when the test lets it, and ends as the test says.
fn removals(app: &adw::Application, narrow: bool, fake: &Fake, fits: &dyn Fn(&Ui)) {
    let gtk_app = app;
    let file = |name: &str, text: &str| fs::write(fake.dir.join(name), text).unwrap();
    let gone = |name: &str| fs::remove_file(fake.dir.join(name)).unwrap();
    let line = |data: Value| json!({ "panpak_json": 1, "data": data }).to_string() + "\n";
    let app = |id: &str| {
        let mut a = example("list")["data"]["apps"][0].clone();
        a["id"] = json!(id);
        a["name"] = json!(format!("<b>{id}</b>"));
        a["waiting"] = json!([]);
        a
    };
    let list = |apps: &[Value]| {
        let mut l = example("list");
        l["data"]["apps"] = json!(apps);
        l.to_string()
    };
    let page = |a: &Value| {
        let mut p = example("inspect-app");
        p["data"]["app"] = a.clone();
        p.to_string()
    };
    let (a, b, own) = (app("org.example.a"), app("org.example.b"), app(APP_ID));
    file("list", &list(&[a.clone(), b.clone(), own.clone()]));
    file("inspect", &page(&a));
    file("asked", "");
    file(
        "ask",
        &line(json!({ "event": "progress", "phase": "ask", "text": "It is being opened" })),
    );
    file(
        "ask-2",
        &line(json!({ "event": "progress", "phase": "asked", "text": "" })),
    );
    let d = fake.dir.display();
    let program = fake.program(&format!(
        "case $1 in ask-remove)\n echo \"$@\" >> '{d}/asked'\n cat '{d}/ask'\n while [ -e '{d}/late' ]; do sleep 0.05; done\n cat '{d}/ask-2'\n while [ -e '{d}/reads' ]; do sleep 0.05; done\n cat '{d}/end' ;;\nshow-documents) echo \"$@\" >> '{d}/asked'\n cat '{d}/shown' ;;\n*) cat '{d}/'$1 ;; esac"
    ));
    // A window of its own: what it does by itself when a page is left asks this program too.
    let patience = Duration::from_secs(5);
    let way = contract::Way::Program(program);
    let ui = &build(gtk_app, Panpak { way, patience });
    ui.settle.set(Duration::ZERO);
    if narrow {
        ui.window.set_default_size(360, 694);
    }
    ui.wait_for("<b>org.example.b</b>");
    let question = tr("No longer need {name}?").replace("{name}", "<b>org.example.a</b>");
    let asked = || fs::read_to_string(fake.dir.join("asked")).unwrap();
    let has = |ui: &Ui, t: &str| ui.texts().iter().any(|x| x == t);
    let remove = |ui: &Ui| ui.button(tr("Remove…")).expect("no button");

    let toast = |ui: &Ui| {
        let mut w = Vec::new();
        all(ui.toasts.upcast_ref(), &mut w);
        w
    };
    let says = |ui: &Ui, t: &str| {
        let w = toast(ui);
        let mut l = w.iter().filter_map(|w| w.downcast_ref::<gtk::Label>());
        l.any(|l| l.text() == t)
    };

    // Two apps with one name: what tells them apart is below it, whole, in the list and in the page; the others have none.
    let long = "da codeberg.org/una-persona-con-un-nome-lungo-e-un-progetto-ancora-piu-lungo";
    let short = "da github.com/autore";
    let (mut c, mut d) = (app("org.example.twin"), app("org.example.other"));
    for (x, apart) in [(&mut c, short), (&mut d, long)] {
        x["name"] = json!("Twin");
        x["apart"] = json!(apart);
    }
    file(
        "list",
        &list(&[a.clone(), c.clone(), d.clone(), own.clone()]),
    );
    ui.load();
    ui.wait_for(long);
    assert!(has(ui, short) && !has(ui, "org.example.twin"));
    fits(ui);
    shot(&ui.window, "twins");
    // The search finds what is shown.
    ui.search.set_text("codeberg");
    ui.wait("the search", || has(ui, long) && !has(ui, short));
    ui.search.set_text("");
    ui.wait_for(short);
    file("inspect", &page(&d));
    ui.open_app("org.example.other");
    ui.wait("the page of a twin", || ui.page.borrow().is_some());
    assert!(has(ui, long));
    fits(ui);
    shot(&ui.window, "twin-page");
    let of = |v: &Value| called(&serde_json::from_value::<App>(v.clone()).unwrap());
    assert_eq!(of(&d), format!("Twin, {long}"));
    assert_eq!(of(&a), "<b>org.example.a</b>");
    ui.nav.pop();
    ui.wait("the list", || ui.page.borrow().is_none());
    file("list", &list(&[a.clone(), b.clone(), own.clone()]));
    ui.load();
    ui.wait_for("<b>org.example.b</b>");

    // This app does not take itself away.
    file("inspect", &page(&own));
    ui.open_app(APP_ID);
    ui.wait("its page", || ui.page.borrow().is_some());
    assert!(ui.button(tr("Remove…")).is_none());
    ui.nav.pop();
    ui.wait("the list", || ui.page.borrow().is_none());

    // The question comes at once: nothing is said of it, and the button waits. Then a no: everything as before.
    file("inspect", &page(&a));
    file("reads", "");
    file(
        "end",
        &line(json!({ "event": "end", "result": "unanswered", "text": "" })),
    );
    ui.open_app("org.example.a");
    ui.wait_for(&question);
    assert!(has(ui, tr("You can keep its settings")));
    fits(ui);
    // For a screen reader its name has the app: GTK uses it only when the word on the button is not the label too.
    let name = gtk::AccessibleRelation::LabelledBy;
    let buttons: Vec<gtk::Button> = ui.of_type();
    for b in buttons.iter().filter(|b| b.label().is_some()) {
        assert!(!gtk::test_accessible_has_relation(b, name), "{b:?}");
    }
    remove(ui).grab_focus();
    remove(ui).emit_clicked();
    remove(ui).emit_clicked();
    let began = Instant::now();
    ui.wait("more than two seconds", || {
        assert!(!has(ui, "It is being opened") && !remove(ui).is_sensitive());
        began.elapsed() > removal::SLOW + Duration::from_millis(500)
    });
    assert_eq!(asked(), "ask-remove --json=1 org.example.a\n");
    // The list is not read while the person answers.
    file("list", &list(&[]));
    ui.refresh();
    std::thread::sleep(Duration::from_millis(300));
    while glib::MainContext::default().iteration(false) {}
    assert!(ui.page.borrow().is_some());
    file("list", &list(&[a.clone(), b.clone(), own.clone()]));
    gone("reads");
    ui.wait("the no", || remove(ui).is_sensitive());
    let on = gtk::prelude::GtkWindowExt::focus(&ui.window);
    assert_eq!(on, Some(remove(ui).upcast()), "the keyboard is elsewhere");
    // A second Enter that comes late asks nothing; and who moved to another button stays there.
    let times = || asked().lines().count();
    let before = times();
    ui.settle.set(Duration::from_secs(1));
    remove(ui).emit_clicked();
    assert!(remove(ui).is_sensitive() && times() == before);
    std::thread::sleep(Duration::from_millis(1100));
    file("reads", "");
    remove(ui).emit_clicked();
    assert!(!remove(ui).is_sensitive());
    ui.settle.set(Duration::ZERO);
    let open = ui.button(tr("Open")).unwrap();
    open.grab_focus();
    gone("reads");
    ui.wait("the second no", || remove(ui).is_sensitive());
    let on = gtk::prelude::GtkWindowExt::focus(&ui.window);
    assert_eq!(on, Some(open.upcast()), "the keyboard was taken away");
    assert!(has(ui, &question) && has(ui, tr("You can keep its settings")));

    // It is late: it is said after two seconds, and no more once it is there. Then it did not work, and may be tried again.
    file("late", "");
    file("reads", "");
    file(
        "end",
        &(json!({ "panpak_json": 1, "error": { "code": "PANPAK-E5004", "class": "internal", "title": "<b>A</b> was not removed", "text": "It did not open.", "technical": "late", "retry": true } }).to_string() + "\n"),
    );
    let began = Instant::now();
    remove(ui).emit_clicked();
    ui.wait_for("It is being opened");
    assert!(began.elapsed() >= removal::SLOW);
    fits(ui);
    gone("late");
    ui.wait("the question", || !has(ui, "It is being opened"));
    gone("reads");
    ui.wait_for("It did not open.");
    assert!(has(ui, "<b>A</b> was not removed"));
    fits(ui);

    // Going back reads the list again: the app may be gone although not all went well.
    let missing = |ui: &Ui| {
        let shown = ui.shown.borrow();
        !shown
            .iter()
            .any(|l| l.apps.iter().any(|x| x.id == "org.example.a"))
    };
    file("list", &list(&[b.clone(), own.clone()]));
    ui.nav.pop();
    ui.wait("the list after the failure", || missing(ui));
    // The person went back before it failed: it is said over the list.
    file("list", &list(&[a.clone(), b.clone(), own.clone()]));
    ui.refresh();
    ui.wait("the app again", || !missing(ui));
    file("reads", "");
    ui.open_app("org.example.a");
    ui.wait_for(&question);
    assert!(!has(ui, "It did not open."));
    remove(ui).emit_clicked();
    ui.nav.pop();
    ui.wait("the list", || ui.page.borrow().is_none());
    gone("reads");
    ui.wait("the failure over the list", || {
        says(ui, "<b>A</b> was not removed. It did not open.")
    });
    ui.open_app("org.example.a");
    ui.wait_for(&question);

    // A yes, with files that stay: the page closes, and the sentence has its button until it is closed.
    file(
        "end",
        &line(
            json!({ "event": "end", "result": "done", "text": "<b>A</b> was removed. 2 files stay.", "documents": true }),
        ),
    );
    file("list", &list(&[b.clone(), own.clone()]));
    file(
        "shown",
        &json!({ "panpak_json": 1, "data": {} }).to_string(),
    );
    remove(ui).emit_clicked();
    ui.wait("the list without it", || {
        ui.page.borrow().is_none() && !ui.rows.borrow().contains_key("org.example.a")
    });
    ui.wait("what stays", || {
        says(ui, "<b>A</b> was removed. 2 files stay.")
    });
    assert!(ui.window.has_css_class("said"));

    // Another one, of which nothing stays.
    file("inspect", &page(&b));
    file(
        "end",
        &line(json!({ "event": "end", "result": "done", "text": "B is gone" })),
    );
    file("list", &list(std::slice::from_ref(&own)));
    ui.open_app("org.example.b");
    ui.wait("the page", || ui.page.borrow().is_some());
    remove(ui).emit_clicked();
    ui.wait("the end", || says(ui, "B is gone"));
    let shows = |ui: &Ui| {
        let mut b = toast(ui)
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Button>().ok());
        b.find(|b| b.label().as_deref() == Some(tr("Show")))
    };
    // It is said before the one that stays, which comes back.
    ui.wait("the other sentence again", || {
        shows(ui).is_some() && !says(ui, "B is gone")
    });
    // The folder does not open, with a reason and with none: the way to the files comes back each time.
    for (answer, said) in [
        (
            json!({ "panpak_json": 1, "error": { "code": "", "class": "busy", "text": "Wait a moment.", "technical": "", "retry": true } }).to_string(),
            "Wait a moment.",
        ),
        (String::new(), tr("Panpak is not responding")),
    ] {
        file("shown", &answer);
        shows(ui).unwrap().emit_clicked();
        ui.wait(said, || says(ui, said));
        ui.wait("the button again", || shows(ui).is_some() && !says(ui, said));
    }
    file(
        "shown",
        &json!({ "panpak_json": 1, "data": {} }).to_string(),
    );
    shows(ui).unwrap().emit_clicked();
    ui.wait("the folder", || {
        asked().ends_with("show-documents --json=1 org.example.a\n")
    });
    ui.wait("no sentence left", || {
        !says(ui, "<b>A</b> was removed. 2 files stay.") && !ui.window.has_css_class("said")
    });
    ui.window.close();
}

/// The window can be made as low as it says: no page asks for more height.
fn low(ui: &Ui) {
    let way = gtk::Orientation::Vertical;
    let asks = ui.toasts.measure(way, -1).0;
    assert!(asks <= 360, "the page asks for {asks} px");
}

/// The messages at the bottom are read whole, over a long list wherever it was scrolled, in the smallest window and with larger text; their button can be pressed and the last app reached.
fn messages_at_the_bottom(app: &adw::Application, narrow: bool, fake: &Fake) {
    let mut l = example("list");
    let base = l["data"]["apps"][0].clone();
    let apps: Vec<Value> = (10..60)
        .map(|n| {
            let mut a = base.clone();
            a["id"] = json!(format!("org.example.n{n}"));
            a["name"] = json!(format!("App {n}"));
            a["waiting"] = json!([]);
            a
        })
        .collect();
    l["data"]["apps"] = json!(apps);
    let way = contract::Way::Program(fake.says(&[("version", example("version")), ("list", l)]));
    let patience = Duration::from_secs(5);
    let ui = &build(app, Panpak { way, patience });
    let settings = gtk::Settings::default().unwrap();
    let dpi = settings.gtk_xft_dpi();
    ui.wait_for("App 59");
    let says = |ui: &Ui, text: &str| {
        let mut w = Vec::new();
        all(ui.toasts.upcast_ref(), &mut w);
        let mut l = w
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Label>().ok());
        l.any(|l| l.text() == text && l.is_mapped())
    };
    // The button that closes a message.
    let close = |ui: &Ui| {
        let mut w = Vec::new();
        all(ui.toasts.upcast_ref(), &mut w);
        let mut b = w
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Button>().ok());
        let b = b.find(|b| b.is_mapped() && b.has_css_class("circular"));
        b.expect("no button to close").emit_clicked();
    };
    let long = "W".repeat(39) + "…";
    let texts = [
        format!("Hai rimosso {long} e i suoi dati.\nI file che hai salvato sono stati mantenuti."),
        format!("Hai rimosso {long}. I suoi dati restano su questo computer."),
    ];
    for (size, height) in [(1, 694), (1, 360), (2, 360)] {
        // (half as large again)
        settings.set_gtk_xft_dpi(if size == 2 {
            dpi.max(96 * 1024) * 3 / 2
        } else {
            dpi
        });
        ui.window
            .set_default_size(if narrow { 360 } else { 744 }, height);
        spin(300);
        for text in &texts {
            let documents = text.contains('\n');
            let removed = contract::Removed {
                text: text.clone(),
                documents,
            };
            ui.say_removed("org.example.gone", &removed);
            let words = |ui: &Ui| {
                let mut w = Vec::new();
                all(ui.toasts.upcast_ref(), &mut w);
                let mut l = w
                    .into_iter()
                    .filter_map(|w| w.downcast::<gtk::Label>().ok());
                l.find(|l| l.text() == text.as_str() && l.is_mapped())
            };
            let within = |w: &gtk::Widget| {
                let r = w.compute_bounds(&ui.window)?;
                let (right, down) = (r.x() + r.width(), r.y() + r.height());
                let (width, height) = (ui.window.width(), ui.window.height());
                let fits = r.x() >= 0.0 && r.y() >= 0.0;
                (fits && right <= width as f32 && down <= height as f32).then_some(r)
            };
            let whole = |l: &gtk::Label| {
                let needs = l.measure(gtk::Orientation::Vertical, l.width()).1;
                l.height() >= needs && !l.layout().is_ellipsized()
            };
            // Its frames may come late: it has the time in which the test waits for anything.
            ui.wait("the whole message in the window", || {
                spin(50);
                words(ui).is_some_and(|l| within(l.upcast_ref()).is_some() && whole(&l))
            });
            spin(300);
            let l = words(ui).unwrap();
            shot(&ui.window, &format!("message-{size}-{height}-{documents}"));
            low(ui);
            let at = within(l.upcast_ref()).unwrap();
            assert!(whole(&l), "{text}");
            let list = ui.groups.borrow()[0].whole.clone();
            let scroll = list
                .ancestor(gtk::ScrolledWindow::static_type())
                .and_downcast::<gtk::ScrolledWindow>()
                .unwrap()
                .vadjustment();
            for part in [0.0, 0.5, 1.0] {
                scroll.set_value((scroll.upper() - scroll.page_size()) * part);
                spin(50);
                let name = format!(
                    "message-{size}-{height}-{documents}-{}",
                    (part * 10.0) as i32
                );
                if part == 1.0 {
                    shot(&ui.window, &name);
                }
            }
            if documents {
                // The last app is above the message when the list is at its end.
                let row = ui.rows.borrow()["org.example.n59"].row.clone().unwrap();
                ui.wait("the last app above the message", || {
                    scroll.set_value(scroll.upper());
                    let r = row.compute_bounds(&ui.window).unwrap();
                    r.y() + r.height() <= at.y()
                });
                let mut w = Vec::new();
                all(ui.toasts.upcast_ref(), &mut w);
                let mut b = w
                    .into_iter()
                    .filter_map(|w| w.downcast::<gtk::Button>().ok());
                let b = b
                    .find(|b| b.label().as_deref() == Some(tr("Show")))
                    .unwrap();
                assert!(within(b.upcast_ref()).is_some(), "the button is out");
            }
            close(ui);
            ui.wait("no message", || words(ui).is_none());
            spin(300);
        }
    }
    settings.set_gtk_xft_dpi(dpi);
    // A window that gets narrow while a message is there.
    if !narrow {
        ui.window.set_default_size(744, 694);
        spin(300);
        let removed = contract::Removed {
            text: texts[0].clone(),
            documents: true,
        };
        ui.say_removed("org.example.gone", &removed);
        ui.wait("the message", || says(ui, &texts[0]));
        spin(600);
        ui.window.set_default_size(360, 694);
        ui.wait("the whole message in a narrow window", || {
            let mut w = Vec::new();
            all(ui.toasts.upcast_ref(), &mut w);
            let mut l = w.into_iter().filter(|w| w.css_name() == "toast");
            let r = l.next().and_then(|t| t.compute_bounds(&ui.window));
            let mut l = Vec::new();
            all(ui.toasts.upcast_ref(), &mut l);
            let mut l = l
                .into_iter()
                .filter_map(|w| w.downcast::<gtk::Label>().ok());
            let whole = l
                .find(|l| l.text() == texts[0].as_str())
                .is_some_and(|l| l.height() >= l.measure(gtk::Orientation::Vertical, l.width()).1);
            ui.window.width() == 360
                && whole
                && r.is_some_and(|r| r.x() >= 0.0 && r.x() + r.width() <= 360.0)
        });
        shot(&ui.window, "message-narrowed");
        close(ui);
        spin(300);
    }
    // Two removals, both with files that were kept: the last one is said first, and the other comes back after it.
    for n in ["first", "second"] {
        let removed = contract::Removed {
            text: n.to_string(),
            documents: true,
        };
        ui.say_removed(&format!("org.example.{n}"), &removed);
    }
    ui.wait("the last one", || says(ui, "second"));
    spin(400);
    close(ui);
    ui.wait("the one before", || says(ui, "first"));
    assert!(ui.window.has_css_class("said"));
    ui.window.close();
}

/// The buttons, with a `panpak` that notes what it is asked and whose list changes with it.
fn open_and_update(ui: &mut Ui, fake: &Fake, fits: &dyn Fn(&Ui)) {
    let base = example("list")["data"]["apps"][0].clone();
    let app = |id: &str, change: Value| {
        let mut a = base.clone();
        a["id"] = json!(format!("org.example.{id}"));
        a["name"] = json!(id);
        a["waiting"] = json!([]);
        a["lines"] = json!([]);
        for (k, v) in change.as_object().unwrap() {
            if k == "updates" {
                for (k, v) in v.as_object().unwrap() {
                    a["updates"][k] = v.clone();
                }
            } else {
                a[k] = v.clone();
            }
        }
        a
    };
    let ready = |id: &str, now: bool| {
        let text = format!("{id} starts the next time");
        json!({ "updates": { "state": "ready", "text": text, "ready": "2.0", "offer": format!("{id}:1"), "now": now } })
    };
    let done = |id: &str| {
        app(
            id,
            json!({ "version": "2.0", "version_text": format!("Version 2.0 of {id}") }),
        )
    };
    let must = |text: &str, now: bool| {
        let mut m = ready("must", now);
        m["lines"] = json!([{ "key": "must_update", "text": text }]);
        m["updates"]["why"] = json!("The author reported it.");
        app("must", m)
    };
    let mut own = app("own", json!({}));
    own["id"] = json!(APP_ID);
    let list = |apps: Vec<Value>| {
        let mut l = example("list");
        l["data"]["apps"] = json!(apps);
        l.to_string()
    };
    let file = |name: &str, text: &str| fs::write(fake.dir.join(name), text).unwrap();
    let end = |result: &str| {
        let step = json!({ "panpak_json": 1, "data": { "event": "progress", "phase": "apply" } });
        let end = json!({ "panpak_json": 1, "data": { "event": "end", "result": result } });
        format!("{step}\n{end}\n")
    };
    let error = |code: &str, class: &str, retry: bool| {
        json!({ "panpak_json": 1, "error": { "code": code, "class": class, "title": "It <b>failed</b>", "text": "The disk is full.", "technical": "os error 28", "retry": retry } })
            .to_string()
    };
    let asked = || fs::read_to_string(fake.dir.join("asked")).unwrap_or_default();
    // `<command>-<id>` is its answer, and `after-<command>-<id>` the list from then on.
    let d = fake.dir.display();
    let program = fake.program(&format!(
        "case $1 in start|update)\n echo \"$@\" >> '{d}/asked'\n [ ! -e '{d}/after-'$1-$3 ] || cp '{d}/after-'$1-$3 '{d}/list'\n while [ -e '{d}/hold' ] || [ -e '{d}/hold-'${{3##*.}} ]; do sleep 0.05; done\n cat '{d}/'$1-$3 ;;\ncheck)\n echo \"$@\" >> '{d}/asked'\n cat '{d}/check-'$3\n while [ -e '{d}/hold' ] || [ -e '{d}/hold-'${{3##*.}} ]; do sleep 0.05; done\n [ ! -e '{d}/then-'$3 ] || cat '{d}/then-'$3 ;;\n*) cat '{d}/'$1 ;; esac"
    ));
    let row = |ui: &Ui, id: &str| {
        let rows = ui.rows.borrow();
        let p = rows
            .get(&format!("org.example.{id}"))
            .unwrap_or_else(|| panic!("{id}"));
        let mut words = Vec::new();
        all(p.says.upcast_ref(), &mut words);
        let words: Vec<String> = words
            .iter()
            .filter_map(|w| w.downcast_ref::<gtk::Label>())
            .map(|l| l.text().to_string())
            .collect();
        (p.open.clone(), p.update.clone(), words.join("|"))
    };
    let all_button = |ui: &Ui| ui.all.borrow().clone();
    let all_buttons = |ui: &Ui| {
        let b: Vec<gtk::Button> = ui.of_type();
        let all = Some(tr("Update all"));
        b.iter().filter(|b| b.label().as_deref() == all).count()
    };

    // Two that can be updated now, one that is open, one in protected mode, one with nothing, and this window.
    let first = || {
        vec![
            app("a", ready("a", true)),
            app("b", ready("b", true)),
            app("opened", ready("opened", false)),
            must("must needs it.", true),
            app("plain", json!({})),
            own.clone(),
        ]
    };
    file("list", &list(first()));
    ui.panpak.way = contract::Way::Program(program);
    ui.works.borrow_mut().clear();
    ui.load();
    ui.wait_for("must needs it.");
    fits(ui);
    assert!(row(ui, "a").1.is_visible() && row(ui, "must").1.is_visible());
    assert!(!row(ui, "opened").1.is_visible() && !row(ui, "plain").1.is_visible());
    assert_eq!(row(ui, "opened").2, "opened starts the next time");
    assert!(ui.rows.borrow()[APP_ID].open.is_none(), "it opens itself");
    // Why, behind the "i".
    let b: Vec<gtk::Button> = ui.of_type();
    let about = tr("About this problem");
    let i = b
        .iter()
        .find(|b| b.tooltip_text().as_deref() == Some(about));
    assert!(i.is_some(), "no reason for the app that must be updated");

    assert_eq!(all_buttons(ui), 1);
    // One in each group: one button, beside the updates, for both.
    let starts_not =
        json!([{ "kind": "does_not_start", "text": "It does not start", "actions": [] }]);
    let mut two = first();
    two[1]["waiting"] = starts_not.clone();
    two[3] = done("must");
    file("list", &list(two));
    ui.refresh();
    ui.wait("two groups", || row(ui, "b").2 == "It does not start");
    assert_eq!(all_buttons(ui), 1);
    file("list", &list(first()));
    ui.refresh();
    ui.wait("one group", || row(ui, "b").2 == "b starts the next time");

    // All of them, one after the other: the one that fails does not stop the next, and stays with its reason; the open one is not asked for.
    file(
        "update-org.example.a",
        &error("PANPAK-E3001", "space", true),
    );
    file("update-org.example.b", &end("done"));
    file("update-org.example.must", &end("done"));
    let after_b = vec![
        app("a", ready("a", true)),
        done("b"),
        app("opened", ready("opened", false)),
        must("must needs it.", true),
        app("plain", json!({})),
        own.clone(),
    ];
    let mut after_must = after_b.clone();
    after_must[3] = done("must");
    file("after-update-org.example.b", &list(after_b));
    file("after-update-org.example.must", &list(after_must.clone()));
    file("hold", "");
    all_button(ui).unwrap().emit_clicked();
    let going = tr("Updating to {version}").replace("{version}", "2.0");
    let version_2 = updated("2.0");
    ui.wait("the first update", || row(ui, "a").2 == going);
    assert_eq!(row(ui, "b").2, tr("Waiting"));
    assert!(!row(ui, "a").1.is_sensitive() && !all_button(ui).unwrap().is_sensitive());
    // "Open" stays for an app that is being updated.
    assert!(row(ui, "a").0.unwrap().is_sensitive());
    fs::remove_file(fake.dir.join("hold")).unwrap();
    ui.wait("the end of the updates", || row(ui, "must").2 == version_2);
    ui.refresh();
    spin(300);
    assert_eq!(
        row(ui, "must").2,
        version_2,
        "it went away with the next list"
    );
    shot(&ui.window, "updated");
    // It hides nothing that there is to say of the app.
    for (key, value) in [
        ("problems", json!(["A file is missing"])),
        ("version", json!("3.0")),
        (
            "updates",
            json!({"state": "ready", "text": "Version 3.0 starts the next time"}),
        ),
    ] {
        let mut other = after_must.clone();
        match value {
            Value::Object(o) => o.into_iter().for_each(|(k, v)| other[3][key][k] = v),
            v => other[3][key] = v,
        }
        file("list", &list(other));
        ui.work("org.example.must", Some(Work::Updated("2.0".into())));
        assert_eq!(row(ui, "must").2, version_2);
        ui.refresh();
        ui.wait(key, || row(ui, "must").2 != version_2);
    }
    file("list", &list(after_must.clone()));
    ui.refresh();
    ui.wait("the list as it was", || {
        row(ui, "must").2 == "Version 2.0 of must"
    });
    let want = "update --json=1 org.example.a a:1\nupdate --json=1 org.example.b b:1\nupdate --json=1 org.example.must must:1\n";
    assert_eq!(asked(), want);
    let (_, again, words) = row(ui, "a");
    assert_eq!(words, "It <b>failed</b>");
    assert_eq!(again.label().as_deref(), Some(tr("Try again")));
    assert!(
        all_button(ui).is_none(),
        "one alone needs no button for all"
    );
    fits(ui);

    // Its page says more, and has the button too. Then the version changes on the page that is open.
    let doc = |a: &Value| {
        let mut p = example("inspect-app");
        p["data"]["app"] = a.clone();
        p.to_string()
    };
    file("inspect", &doc(&after_must[0]));
    ui.open_app("org.example.a");
    ui.wait_for("The disk is full.");
    assert!(ui.texts().iter().any(|t| t == "It <b>failed</b>"));
    fits(ui);
    let on_page = |ui: &Ui| ui.page.borrow().as_ref().map(|p| p.update.clone()).unwrap();
    assert_eq!(on_page(ui).label().as_deref(), Some(tr("Try again")));
    let mut after_a = after_must.clone();
    after_a[0] = done("a");
    file("update-org.example.a", &end("done"));
    file("after-update-org.example.a", &list(after_a.clone()));
    file("inspect", &doc(&after_a[0]));
    on_page(ui).emit_clicked();
    ui.wait_for("Version 2.0 of a");
    assert!(!on_page(ui).is_visible());
    assert_eq!(ui.nav.navigation_stack().n_items(), 2);

    // Opened between the click and the work: nothing changes, and the row says when it starts.
    ui.nav.pop();
    ui.wait("the list", || ui.page.borrow().is_none());
    let mut late = after_a.clone();
    late[4] = app("plain", ready("plain", true));
    file("list", &list(late.clone()));
    ui.refresh();
    ui.wait("a new version", || row(ui, "plain").1.is_visible());
    late[4] = app("plain", ready("plain", false));
    file("after-update-org.example.plain", &list(late.clone()));
    file("update-org.example.plain", &end("staged"));
    row(ui, "plain").1.emit_clicked();
    ui.wait("the open app", || {
        let (_, update, words) = row(ui, "plain");
        !update.is_visible() && words == "plain starts the next time"
    });

    // "Open": off until it started. A start that fails is said, a full queue in the words of panpak.
    file("start-org.example.b", &end("started"));
    file("hold", "");
    row(ui, "b").0.unwrap().emit_clicked();
    assert!(!row(ui, "b").0.unwrap().is_sensitive());
    // At once, and until its window is there; what was said of its update is over.
    assert_eq!(row(ui, "b").2, tr("Opening…"));
    assert!(row(ui, "a").0.unwrap().is_sensitive());
    fs::remove_file(fake.dir.join("hold")).unwrap();
    ui.wait("the start", || row(ui, "b").0.unwrap().is_sensitive());
    assert_eq!(row(ui, "b").2, tr("Opening…"));
    shot(&ui.window, "opening");
    // It closes soon after: nobody touches the window, and the list says it in its place.
    let now = fs::read_to_string(fake.dir.join("list")).unwrap();
    let mut died = after_a.clone();
    died[1]["waiting"] = starts_not.clone();
    file("list", &list(died));
    ui.wait("the start that failed", || {
        row(ui, "b").2 == "It does not start"
    });
    assert!(ui.coming.borrow().is_empty());
    // Opened again, it is opening again.
    row(ui, "b").0.unwrap().emit_clicked();
    assert_eq!(row(ui, "b").2, tr("Opening…"));
    ui.wait("the second start", || ui.opening.borrow().is_empty());
    ui.opened(None);
    file("list", &now);
    ui.refresh();
    ui.wait("the list as before", || {
        row(ui, "b").2 == "Version 2.0 of b"
    });
    assert_eq!(row(ui, "b").2, "Version 2.0 of b");
    file(
        "start-org.example.b",
        &error("PANPAK-E2000", "internal", false),
    );
    row(ui, "b").0.unwrap().emit_clicked();
    ui.wait("the failure", || {
        row(ui, "b").2.starts_with(tr("It did not start"))
    });
    file("start-org.example.b", &error("PANPAK-E2008", "busy", true));
    row(ui, "b").0.unwrap().emit_clicked();
    // A full queue is over in seconds: it is said once, and the line of the failure before is gone.
    ui.wait("the full queue", || row(ui, "b").0.unwrap().is_sensitive());
    assert_eq!(row(ui, "b").2, "Version 2.0 of b");
    // Its start before is not done: a question of the app may wait for an answer, so the person is not told to wait.
    let notice = |ui: &Ui, t: &str| {
        let mut w = Vec::new();
        all(ui.toasts.upcast_ref(), &mut w);
        w.iter()
            .filter_map(|w| w.downcast_ref::<gtk::Label>())
            .any(|l| l.text() == t)
    };
    file(
        "start-org.example.b",
        &error("PANPAK-E2008", "opening", true),
    );
    row(ui, "b").0.unwrap().emit_clicked();
    let opening = tr("{name} is already opening.").replace("{name}", "b");
    ui.wait("the app that opens", || notice(ui, &opening));
    assert_eq!(row(ui, "b").2, "Version 2.0 of b");
    // One that was removed meanwhile.
    file(
        "start-org.example.b",
        &error("PANPAK-E2004", "not_installed", false),
    );
    late.remove(1);
    file("after-start-org.example.b", &list(late));
    row(ui, "b").0.unwrap().emit_clicked();
    ui.wait("the list without it", || {
        !ui.rows.borrow().contains_key("org.example.b")
    });

    // The refusal of the channel has no title.
    let soon = |text: &str| {
        json!({ "panpak_json": 1, "error": { "code": "PANPAK-E2008", "class": "busy", "title": "", "text": text, "technical": "", "retry": true } }).to_string()
    };
    // "Check for updates". Each app says where its versions come from; one is updated by hand.
    let of_host = |id: &str, host: &str| {
        app(
            id,
            json!({ "updates": { "state": "current", "text": "", "host": host, "now": false } }),
        )
    };
    let hosted = |hosts: &[(&str, &str)]| {
        let mut l: Vec<Value> = hosts.iter().map(|(id, h)| of_host(id, h)).collect();
        l.push(app(
            "hand",
            json!({ "updates": { "state": "none", "text": "Manual", "host": null, "now": false } }),
        ));
        l
    };
    let searched = |ui: &Ui| ui.checking.borrow().is_none() && !ui.updating.get();
    let of_checks = || {
        let all = asked();
        let ids = all
            .lines()
            .filter_map(|l| l.strip_prefix("check --json=1 org.example."));
        ids.collect::<Vec<_>>().join(" ")
    };
    let search = |hosts: &[(&str, &str)]| {
        file("asked", "");
        file("list", &list(hosted(hosts)));
        ui.load();
        ui.wait("the list to look in", || {
            ui.rows.borrow().contains_key("org.example.hand")
        });
        ui.check_or_stop();
    };
    let item = |ui: &Ui| {
        let v = ui.menu.item_attribute_value(0, "label", None).unwrap();
        v.str().unwrap().to_string()
    };
    let none = error("PANPAK-E4000", "network", true);
    file("check-org.example.a", &end("current"));
    file("check-org.example.b", &end("current"));
    search(&[("a", "one"), ("b", "two")]);
    assert_eq!(item(ui), tr("Stop checking"));
    let fine = tr("The apps that update themselves are up to date.");
    ui.wait("nothing new", || notice(ui, fine) && searched(ui));
    assert_eq!(
        (of_checks().as_str(), item(ui).as_str()),
        ("a b", tr("Check for updates"))
    );
    // One server that gives no answer is not the connection: its two apps have the trouble, and it is asked once. "Try again" is for one app.
    file("check-org.example.a", &none);
    file("check-org.example.c", &none);
    search(&[("a", "one"), ("c", "one"), ("b", "two")]);
    ui.wait("a silent server", || {
        searched(ui) && row(ui, "c").2.starts_with("It ")
    });
    assert_eq!(of_checks(), "a b");
    for id in ["a", "c"] {
        let (_, again, words) = row(ui, id);
        assert_eq!(
            (words.as_str(), again.label().as_deref()),
            ("It <b>failed</b>|Version 1.0", Some(tr("Try again")))
        );
        assert!(again.is_visible());
    }
    assert!(!notice(ui, tr("No internet connection.")));
    fits(ui);
    // Too soon: what was said of it stays, and so does the button.
    file("check-org.example.a", &soon("Too soon for a."));
    row(ui, "a").1.emit_clicked();
    ui.wait("a second try too soon", || {
        searched(ui) && notice(ui, "Too soon for a.")
    });
    assert!(row(ui, "a").2.starts_with("It ") && row(ui, "a").1.is_visible());
    file(
        "asked",
        "check --json=1 org.example.a\ncheck --json=1 org.example.b\n",
    );
    file("check-org.example.a", &end("current"));
    row(ui, "a").1.emit_clicked();
    ui.wait("the second try", || {
        searched(ui) && row(ui, "a").2 == "Version 1.0"
    });
    assert_eq!(of_checks(), "a b a");
    // The other one still has its trouble: nobody says that all is well.
    assert!(!notice(ui, tr("All apps are up to date.")) && row(ui, "c").2.starts_with("It "));
    // Looked for a moment ago: that is no trouble of the app, and it is said once.
    file("check-org.example.a", &soon("Too soon for all."));
    file("check-org.example.b", &soon("Too soon for all."));
    search(&[("a", "one"), ("b", "two")]);
    ui.wait("a second search too soon", || {
        searched(ui) && notice(ui, "Too soon for all.")
    });
    assert!(row(ui, "a").2 == "Version 1.0" && row(ui, "b").2 == "Version 1.0");
    // Another command works on an app: that one was not looked at, and says it, also when there is news of another.
    file("check-org.example.a", &error("PANPAK-E2008", "busy", true));
    file("check-org.example.b", &end("unanswered"));
    search(&[("a", "one"), ("b", "two")]);
    ui.wait("an app that is held", || {
        searched(ui) && row(ui, "a").2.starts_with("It ")
    });
    assert_eq!(of_checks(), "a b");
    // No room: the search ends there, and says it.
    file("check-org.example.a", &error("PANPAK-E4000", "space", true));
    search(&[("a", "one"), ("b", "two")]);
    ui.wait("no room", || {
        searched(ui) && notice(ui, "The disk is full.") && row(ui, "a").2.starts_with("It ")
    });
    assert_eq!(of_checks(), "a");
    // A server that answered for one app and not for another: the trouble is of that app. A version that is here can enter all the same.
    file("check-org.example.a", &end("current"));
    file("check-org.example.b", &none);
    file("check-org.example.c", &end("current"));
    file("asked", "");
    let mut ready_b = ready("b", true);
    ready_b["updates"]["host"] = json!("one");
    file(
        "list",
        &list(vec![
            of_host("a", "one"),
            app("b", ready_b),
            of_host("c", "one"),
        ]),
    );
    ui.load();
    ui.wait("a ready one", || {
        ui.rows.borrow().contains_key("org.example.c")
    });
    ui.check_or_stop();
    ui.wait("its trouble", || {
        searched(ui) && row(ui, "b").2.starts_with("It ")
    });
    assert_eq!(of_checks(), "a b c");
    let b = row(ui, "b").1;
    assert!(b.is_visible() && b.label().as_deref() == Some(tr("Update")));
    // The version that is here is the newest one: "Update" stays for it, during the rest of the search too.
    file("check-org.example.b", &end("ready"));
    file("hold-c", "");
    file("asked", "");
    ui.check_or_stop();
    ui.wait("the app after it", || of_checks() == "a b c");
    let b = row(ui, "b").1;
    assert!(b.is_visible() && b.label().as_deref() == Some(tr("Update")));
    fs::remove_file(fake.dir.join("hold-c")).unwrap();
    ui.wait("the end of it", || searched(ui));
    // No server answers: it is the connection, said once and on no app. The system may say so at the first.
    file("check-org.example.c", &none);
    file("check-org.example.a", &none);
    file("check-org.example.b", &none);
    search(&[("a", "one"), ("b", "two"), ("c", "three"), ("d", "four")]);
    ui.wait("no connection", || {
        notice(ui, tr("No internet connection.")) && searched(ui)
    });
    assert_eq!(of_checks(), "a b c");
    assert!(row(ui, "a").2 == "Version 1.0" && row(ui, "c").2 == "Version 1.0");
    file(
        "check-org.example.a",
        &error("PANPAK-E4000", "offline", true),
    );
    search(&[("a", "one"), ("b", "two")]);
    ui.wait("no way out", || searched(ui));
    assert_eq!(of_checks(), "a");
    // The new version comes: how much of it, and the button that stops it. The person stops the search: the app that is being done ends, and no other begins.
    let part = json!({ "panpak_json": 1, "data": { "event": "progress", "phase": "download", "done": 62, "total": 100, "version": "2.0" } });
    file("check-org.example.a", &format!("{part}\n"));
    file("then-org.example.a", &end("ready"));
    file("hold", "");
    search(&[("a", "one"), ("b", "two")]);
    let coming = tr("Downloading {version}, {n}%")
        .replace("{version}", "2.0")
        .replace("{n}", "62");
    ui.wait("the download", || row(ui, "a").2 == coming);
    assert_eq!(row(ui, "a").1.label().as_deref(), Some(tr("Cancel")));
    assert!(ui.rows.borrow()["org.example.a"]
        .ring
        .as_ref()
        .unwrap()
        .0
        .is_visible());
    fits(ui);
    // Its page has the same button. When more of it came only the words change: the button is not made again, so that a click and the keyboard stay on it.
    file("inspect", &doc(&of_host("a", "one")));
    ui.open_app("org.example.a");
    ui.wait("the page of it", || {
        ui.page.borrow().is_some() && on_page(ui).label().as_deref() == Some(tr("Cancel"))
    });
    let (cancel, line) = (on_page(ui), on_page(ui).parent());
    cancel.grab_focus();
    let next: contract::Progress =
        serde_json::from_value(json!({ "done": 70, "total": 100, "version": "2.0" })).unwrap();
    ui.work("org.example.a", Some(Work::Downloading(next)));
    let seventy = coming.replace("62", "70");
    assert!(ui.texts().contains(&seventy) && row(ui, "a").2 == seventy);
    assert!(line.is_some() && on_page(ui).parent() == line);
    let focus = gtk::prelude::GtkWindowExt::focus(&ui.window);
    assert_eq!(focus.as_ref(), Some(cancel.upcast_ref::<gtk::Widget>()));
    ui.nav.pop();
    ui.wait("the list", || ui.page.borrow().is_none());
    // An app that is being looked for is not put in the queue too.
    ui.update(&[serde_json::from_value(app("a", ready("a", true))).unwrap()]);
    assert!(ui.queue.borrow().is_empty() && row(ui, "a").2 == seventy);
    ui.check_or_stop();
    file(
        "list",
        &list(vec![app("a", ready("a", true)), of_host("b", "two")]),
    );
    fs::remove_file(fake.dir.join("hold")).unwrap();
    ui.wait("the version that came", || {
        searched(ui)
            && row(ui, "a").1.label().as_deref() == Some(tr("Update"))
            && row(ui, "a").1.is_visible()
    });
    assert_eq!(of_checks(), "a");
    // "Cancel" becomes "Update" in the same place, by the mouse or by Enter: for a moment it does nothing. Then it does, in the list and on the page.
    file("update-org.example.a", &end("done"));
    file("inspect", &doc(&app("a", ready("a", true))));
    for on_the_page in [false, true] {
        file(
            "after-update-org.example.a",
            &list(vec![done("a"), of_host("b", "two")]),
        );
        file(
            "list",
            &list(vec![app("a", ready("a", true)), of_host("b", "two")]),
        );
        ui.settle.set(Duration::ZERO);
        ui.load();
        ui.wait("the ready app", || {
            ui.rows.borrow().contains_key("org.example.a") && row(ui, "a").1.is_visible()
        });
        if on_the_page {
            ui.open_app("org.example.a");
            ui.wait("its page", || ui.page.borrow().is_some());
        }
        let button = |ui: &Ui| {
            if on_the_page {
                on_page(ui)
            } else {
                row(ui, "a").1
            }
        };
        let coming = json!({ "done": 1, "total": 100, "version": "2.0" });
        let coming: contract::Progress = serde_json::from_value(coming).unwrap();
        ui.work("org.example.a", Some(Work::Downloading(coming)));
        assert_eq!(button(ui).label().as_deref(), Some(tr("Cancel")));
        ui.settle.set(Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(1100));
        ui.work("org.example.a", None);
        assert_eq!(button(ui).label().as_deref(), Some(tr("Update")));
        file("asked", "");
        button(ui).emit_clicked();
        assert!(ui.works.borrow().is_empty(), "a late click updated the app");
        std::thread::sleep(Duration::from_millis(1100));
        button(ui).emit_clicked();
        ui.wait("the click that was meant", || {
            asked().contains("update --json=1 org.example.a")
        });
        let done = |ui: &Ui| {
            matches!(
                ui.works.borrow().get("org.example.a"),
                Some(Work::Updated(_))
            )
        };
        ui.wait("its end", || !ui.updating.get() && done(ui));
        if !on_the_page {
            // A search that finds nothing new leaves what was said.
            fs::remove_file(fake.dir.join("then-org.example.a")).unwrap();
            file("check-org.example.a", &end("current"));
            let app = ui.rows.borrow()["org.example.a"].app.clone();
            ui.check(vec![app], true);
            ui.wait("the search", || !ui.updating.get());
            assert!(done(ui), "the search took the line away");
        }
        if on_the_page {
            ui.nav.pop();
            ui.wait("the list", || ui.page.borrow().is_none());
        }
    }
    fs::remove_file(fake.dir.join("after-update-org.example.a")).unwrap();
    // "Update all" with an app that is open and one that is not: only the closed one is updated now. The list says of the other when it starts, and nobody says that it was updated.
    ui.settle.set(Duration::ZERO);
    let ready_ones = [("a", true), ("b", true)].map(|(id, now)| app(id, ready(id, now)));
    file("list", &list(ready_ones.to_vec()));
    let next = "Version 2.0 starts the next time";
    let staged =
        json!({ "panpak_json": 1, "data": { "event": "end", "result": "staged", "text": next } });
    file("update-org.example.a", &staged.to_string());
    file("update-org.example.b", &end("done"));
    file(
        "after-update-org.example.b",
        &list(vec![app("a", ready("a", false)), done("b")]),
    );
    file("asked", "");
    file("hold-b", "");
    ui.load();
    ui.wait("two ready apps", || {
        ui.rows.borrow().len() == 2 && all_button(ui).is_some()
    });
    all_button(ui).unwrap().emit_clicked();
    // The one that is open is done, and says it while the other one goes on.
    ui.wait("the open one", || row(ui, "a").2 == next);
    assert!(!row(ui, "a").1.is_visible() && ui.updating.get());
    fs::remove_file(fake.dir.join("hold-b")).unwrap();
    ui.wait("both", || {
        !ui.updating.get()
            && ui.rows.borrow().contains_key("org.example.b")
            && row(ui, "b").2 == version_2
    });
    assert!(asked().contains("org.example.a") && asked().contains("org.example.b"));
    ui.wait("the list of then", || {
        row(ui, "a").2.contains("a starts the next time")
    });
    assert!(!row(ui, "a").1.is_visible());
    fs::remove_file(fake.dir.join("after-update-org.example.b")).unwrap();
    // The rows change places: "Open" of an app may be where the one of another was. The same list again changes nothing.
    file("start-org.example.b", &end("started"));
    ui.settle.set(Duration::from_secs(1));
    let of = |ids: &[&str]| list(ids.iter().map(|id| of_host(id, "one")).collect());
    file("list", &of(&["a", "b"]));
    ui.load();
    ui.wait("two apps", || ui.rows.borrow().len() == 2);
    std::thread::sleep(Duration::from_millis(1100));
    for (ids, moved) in [(&["a", "b"][..], false), (&["b"][..], true)] {
        file("list", &of(ids));
        file("asked", "");
        ui.load();
        ui.wait("the list", || ui.rows.borrow().len() == ids.len());
        row(ui, "b").0.unwrap().emit_clicked();
        assert_eq!(ui.opening.borrow().is_empty(), moved);
        ui.wait("the start", || ui.opening.borrow().is_empty());
    }
    ui.settle.set(Duration::ZERO);
    // Nothing to look for.
    search(&[]);
    ui.wait("no app", || notice(ui, tr("No app updates itself.")));
    assert!(asked().is_empty() && searched(ui));

    // The search and what is typed in it stay when the list is read again.
    ui.search.set_text("must");
    ui.wait("the search", || !ui.texts().iter().any(|t| t == "plain"));
    file("list", &list(first()));
    ui.refresh();
    ui.wait_for("must needs it.");
    assert!(!ui.texts().iter().any(|t| t == "plain"));
    ui.search.set_text("");

    // So does the keyboard: in the search with the cursor where it was, or on a button of a row.
    let focus = |ui: &Ui| gtk::prelude::GtkWindowExt::focus(&ui.window);
    ui.search.set_text("mu");
    ui.search.grab_focus();
    ui.search.set_position(1);
    let mut other = first();
    other[4] = done("plain");
    file("list", &list(other.clone()));
    ui.refresh();
    ui.wait("the changed list", || {
        ui.shown.borrow().as_ref().unwrap().apps[4].version_text == "Version 2.0 of plain"
    });
    assert!(focus(ui).unwrap().is_ancestor(&ui.search));
    assert_eq!((ui.search.position(), ui.search.text().as_str()), (1, "mu"));
    ui.search.set_text("");
    ui.wait("every app", || ui.texts().iter().any(|t| t == "plain"));
    assert!(row(ui, "b").0.unwrap().grab_focus());
    file("list", &list(first()));
    ui.refresh();
    ui.wait("the list as before", || {
        ui.shown.borrow().as_ref().unwrap().apps[4].version_text != "Version 2.0 of plain"
    });
    assert_eq!(focus(ui), row(ui, "b").0.map(|b| b.upcast()));

    // A failure that takes the offer away is still said, with no button that would do nothing, until the app has another version.
    file(
        "update-org.example.a",
        &error("PANPAK-E2000", "internal", true),
    );
    let mut without = first();
    without[0] = app("a", json!({}));
    file("after-update-org.example.a", &list(without.clone()));
    row(ui, "a").1.emit_clicked();
    ui.wait("the list without the offer", || {
        ui.shown.borrow().as_ref().unwrap().apps[0]
            .updates
            .offer
            .is_none()
    });
    let (_, again, words) = row(ui, "a");
    assert_eq!(words, "It <b>failed</b>");
    assert!(!again.is_visible());
    // It hides nothing else, and goes when something waits for an answer.
    without[0]["problems"] = json!(["Its files are missing"]);
    file("list", &list(without.clone()));
    ui.refresh();
    ui.wait("the problem", || {
        row(ui, "a").2 == "It <b>failed</b>|Its files are missing"
    });
    without[0]["waiting"] =
        json!([{ "kind": "new_permissions", "text": "It asks", "actions": [] }]);
    file("list", &list(without.clone()));
    ui.refresh();
    ui.wait("what waits", || {
        row(ui, "a").2 == "It asks|Its files are missing"
    });
    file("inspect", &doc(&without[0]));
    ui.open_app("org.example.a");
    ui.wait_for("panpak update org.example.a");
    ui.nav.pop();
    ui.wait("the list", || ui.page.borrow().is_none());
    without[0] = done("a");
    file("list", &list(without.clone()));
    ui.refresh();
    ui.wait("the new version", || row(ui, "a").2 == "Version 2.0 of a");
    // One that waited already, because it does not start, keeps the failure too.
    let mut stuck = without.clone();
    stuck[1]["waiting"] = starts_not.clone();
    file("list", &list(stuck.clone()));
    ui.refresh();
    ui.wait("the app that does not start", || {
        row(ui, "b").2 == "It does not start"
    });
    file(
        "update-org.example.b",
        &error("PANPAK-E2000", "internal", true),
    );
    stuck[1] = app("b", json!({ "waiting": starts_not }));
    file("after-update-org.example.b", &list(stuck));
    row(ui, "b").1.emit_clicked();
    ui.wait("its list without the offer", || {
        ui.shown.borrow().as_ref().unwrap().apps[1]
            .updates
            .offer
            .is_none()
    });
    assert_eq!(row(ui, "b").2, "It <b>failed</b>|It does not start");

    // An app that must be updated says it beside a check that was refused, too.
    without[3]["updates"]["refused"] = json!({ "code": "PANPAK-E1001", "date": 1, "title": "Refused", "text": "Not signed. It stays.", "detail": "A mistake.\n\nDo nothing. Go on.", "why": "Not signed.", "calm": "Do nothing." });
    file("list", &list(without.clone()));
    ui.refresh();
    ui.wait("the refused check", || row(ui, "must").2.contains('|'));
    assert!(row(ui, "must").2.contains("must needs it."));

    // What the person opened on a page stays when nothing changed. A page of an app that is no longer there closes.
    file("inspect", &doc(&without[3]));
    ui.open_app("org.example.must");
    ui.wait("the page", || ui.page.borrow().is_some());
    let labels: Vec<gtk::Label> = ui.of_type();
    let more = labels
        .iter()
        .find(|l| l.label().contains(tr("Show details")))
        .unwrap();
    assert!(more.emit_by_name::<bool>("activate-link", &[&"more"]));
    let shown = ui.of_type::<gtk::Label>().len();
    ui.refresh();
    std::thread::sleep(Duration::from_millis(500));
    while glib::MainContext::default().iteration(false) {}
    assert_eq!(ui.of_type::<gtk::Label>().len(), shown);
    without[3]["status"] = json!("data-only");
    file("list", &list(without));
    ui.refresh();
    ui.wait("the list again", || ui.page.borrow().is_none());
}

fn asked(data: serde_json::Value) -> serde_json::Value {
    let png = include_bytes!("../../panpak-icon/tests/data/ok-48-rgba.png");
    let mut q = json!({"kind": "remove", "app_id": "org.example.app", "title": "Rimuovere Audacity?", "icon": glib::base64_encode(png).as_str(), "yes": "Rimuovi", "no": "Annulla"});
    let words = if data.get("data").is_some() {
        json!(["remove", "remove-data"])
    } else {
        json!(["remove"])
    };
    q.as_object_mut()
        .unwrap()
        .extend(data.as_object().unwrap().clone());
    json!({"panpak_json": 1, "panpak": "0.1.0", "lang": "it", "id": "aa", "answers": words, "question": q})
}

#[test]
fn a_question_with_anything_unknown_is_not_one() {
    let read = |v: &serde_json::Value| question::read(v.to_string().as_bytes()).is_some();
    let whole = asked(json!({"data": {"label": "a"}, "apart": "d"}));
    assert!(read(&whole) && read(&asked(json!({"data_stays": "a"}))));
    for (at, v) in [
        ("/warning", json!("x")),
        ("/question/warning", json!("x")),
        ("/question/data/warning", json!("x")),
        ("/question/kind", json!("install")),
        ("/panpak_json", json!(2)),
        ("/answers", json!(["remove", "install"])),
    ] {
        let mut bad = whole.clone();
        let (parent, key) = at.rsplit_once('/').unwrap();
        bad.pointer_mut(parent).unwrap()[key] = v;
        assert!(!read(&bad), "{at}");
    }
}

/// A click of the pointer in the middle of `on`, by the compositor: only a real one gives the focus, and with it GTK begins to speak for the widget.
fn press(w: &adw::ApplicationWindow, on: &impl IsA<gtk::Widget>) {
    let sway = |words: &[&str]| {
        let o = std::process::Command::new("swaymsg")
            .args(words)
            .output()
            .unwrap();
        assert!(o.status.success(), "{words:?}: {o:?}");
        String::from_utf8(o.stdout).unwrap()
    };
    fn find(v: &Value) -> Option<&Value> {
        if v["focused"] == json!(true) && v["pid"] == json!(std::process::id()) {
            return Some(&v["rect"]);
        }
        ["nodes", "floating_nodes"]
            .iter()
            .filter_map(|k| v[k].as_array())
            .flatten()
            .find_map(find)
    }
    let tree: Value = serde_json::from_str(&sway(&["-t", "get_tree"])).unwrap();
    let at = find(&tree).expect("the window is in front");
    let (width, height) = (on.width() as f32, on.height() as f32);
    let p = on
        .compute_point(w, &gtk::graphene::Point::new(width / 2.0, height / 2.0))
        .unwrap();
    let (x, y) = (
        at["x"].as_i64().unwrap() + p.x() as i64,
        at["y"].as_i64().unwrap() + p.y() as i64,
    );
    sway(&["seat", "-", "cursor", "set", &x.to_string(), &y.to_string()]);
    spin(100);
    sway(&["seat", "-", "cursor", "press", "button1"]);
    sway(&["seat", "-", "cursor", "release", "button1"]);
    spin(300);
}

/// Lets the windows work until `done`.
fn until(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "not in time: {what}");
        spin(20);
    }
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Reads a widget and all that is in it.
fn read(b: &gio::DBusConnection, of: String, path: String) {
    let then = (b.clone(), of.clone());
    b.call(
        Some(&of),
        &path,
        "org.a11y.atspi.Accessible",
        "GetChildren",
        None,
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
        move |got| {
            let children = got
                .ok()
                .and_then(|v| v.get::<(Vec<(String, glib::variant::ObjectPath)>,)>());
            for (_, path) in children.unwrap_or_default().0 {
                read(&then.0, then.1.clone(), path.as_str().to_string());
            }
        },
    );
}

/// The registry of the screen readers, as little of it as GTK needs to speak, and what it then announces. In a thread of its own, with a loop of its own.
fn listen(
    address: &str,
    heard: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ready: std::sync::mpsc::Sender<()>,
) {
    let context = glib::MainContext::new();
    context
        .with_thread_default(|| {
            let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
            let b =
                gio::DBusConnection::for_address_sync(address, flags, None, gio::Cancellable::NONE)
                    .unwrap();
            let node = gio::DBusNodeInfo::for_xml(
                "<node><interface name='org.a11y.atspi.Socket'><method name='Embed'><arg type='(so)' direction='in'/><arg type='(so)' direction='out'/></method></interface><interface name='org.a11y.atspi.Registry'><method name='GetRegisteredEvents'><arg type='a(ss)' direction='out'/></method></interface></node>",
            )
            .unwrap();
            let _socket = b
                .register_object(
                    "/org/a11y/atspi/accessible/root",
                    &node.lookup_interface("org.a11y.atspi.Socket").unwrap(),
                )
                .method_call(|c, _, _, _, _, app, call| {
                    let name = c.unique_name().unwrap().to_string();
                    let (of, path) = app
                        .child_value(0)
                        .get::<(String, glib::variant::ObjectPath)>()
                        .unwrap();
                    // (its first window is not among its children yet)
                    let soon = glib::timeout_source_new(
                        Duration::from_millis(300),
                        None,
                        glib::Priority::DEFAULT,
                        move || {
                            read(&c, of.clone(), path.as_str().to_string());
                            glib::ControlFlow::Break
                        },
                    );
                    soon.attach(glib::MainContext::thread_default().as_ref());
                    let root = glib::variant::ObjectPath::try_from("/org/a11y/atspi/accessible/root").unwrap();
                    call.return_value(Some(&((name, root),).to_variant()));
                })
                .build()
                .unwrap();
            // Somebody listens to everything: with nobody GTK says nothing.
            let _registry = b
                .register_object(
                    "/org/a11y/atspi/registry",
                    &node.lookup_interface("org.a11y.atspi.Registry").unwrap(),
                )
                .method_call(|c, _, _, _, _, _, call| {
                    let who = c.unique_name().unwrap().to_string();
                    call.return_value(Some(&(vec![(who, "object:".to_string())],).to_variant()));
                })
                .build()
                .unwrap();
            let _announced = b.subscribe_to_signal(
                None,
                Some("org.a11y.atspi.Event.Object"),
                None,
                None,
                None,
                gio::DBusSignalFlags::NONE,
                move |s| {
                    let about = s.parameters.child_value(3).as_variant();
                    match s.signal_name {
                        "Announcement" => heard
                            .lock()
                            .unwrap()
                            .extend(about.and_then(|t| t.get::<String>())),
                        // What is new is read, as a screen reader does: GTK speaks only for what was.
                        "ChildrenChanged" => {
                            let child = about.and_then(|c| c.get::<(String, glib::variant::ObjectPath)>());
                            if let Some((of, path)) = child {
                                read(s.connection, of, path.as_str().to_string());
                            }
                        }
                        _ => {}
                    }
                },
            );
            b.call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "RequestName",
                Some(&("org.a11y.atspi.Registry", 4u32).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                -1,
                gio::Cancellable::NONE,
            )
            .unwrap();
            ready.send(()).unwrap();
            glib::MainLoop::new(Some(&context), false).run();
        })
        .unwrap();
}

/// Every announcement, where the session has the bus of the screen readers (`AT_SPI_BUS_ADDRESS`) and where it has not: there GTK ended the program.
#[test]
#[ignore = "needs a display: tests/window.sh"]
fn what_is_announced_is_heard_and_ends_nothing() {
    gio::resources_register_include!("panpak.gresource").unwrap();
    let bus = std::env::var("AT_SPI_BUS_ADDRESS").ok();
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    if let Some(address) = bus.clone() {
        let (of, (ready, wait)) = (heard.clone(), std::sync::mpsc::channel());
        std::thread::spawn(move || listen(&address, of, ready));
        wait.recv().unwrap();
    }
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();

    // What was said since the last time, when somebody listens.
    let heard_by = |wanted: &[&str]| {
        if bus.is_some() {
            until("it is heard", || {
                heard.lock().unwrap().len() >= wanted.len()
            });
            assert_eq!(std::mem::take(&mut *heard.lock().unwrap()), wanted);
        }
    };

    // The box of the data, in the question of a removal; then the answer comes.
    let said = Rc::new(RefCell::new(Vec::<String>::new()));
    let of = said.clone();
    let data = json!({"data": {"label": "a"}});
    let q = question::read(asked(data).to_string().as_bytes()).unwrap();
    let (w, front) = question::build(&app, &q, move |word| of.borrow_mut().push(word.into()));
    w.present();
    spin(500);
    front(true);
    let page = |w: &adw::ApplicationWindow| {
        let mut out = Vec::new();
        all(w.upcast_ref(), &mut out);
        out
    };
    let tick = page(&w)
        .into_iter()
        .find_map(|x| x.downcast::<gtk::CheckButton>().ok())
        .unwrap();
    until("the box can be ticked", || tick.is_sensitive());
    press(&w, &tick);
    until("the box is ticked", || tick.is_active());
    let yes = page(&w)
        .into_iter()
        .filter_map(|x| x.downcast::<gtk::Button>().ok())
        .find(|b| b.label().as_deref() == Some("Rimuovi"))
        .unwrap();
    press(&w, &yes);
    until("the question is answered", || !said.borrow().is_empty());
    assert_eq!(*said.borrow(), ["remove-data"]);

    // A longer explanation that opens.
    let words = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let link = expander(&words, "More", "The long one");
    link.set_halign(gtk::Align::Start);
    let w = adw::ApplicationWindow::builder()
        .application(&app)
        .content(&words)
        .build();
    w.present();
    spin(500);
    press(&w, &link);
    until("the explanation is open", || {
        words.last_child().unwrap().is_visible()
    });
    heard_by(&["The long one"]);
    w.destroy();

    // The end of an operation, in the main window.
    let ui = build(
        &app,
        Panpak {
            way: contract::Way::Program("/nowhere/panpak".into()),
            patience: Duration::from_secs(1),
        },
    );
    ui.window.present();
    spin(500);
    press(&ui.window, &ui.window);
    ui.tell("Updated");
    if bus.is_some() {
        // Said again until the page was read: before that GTK says nothing.
        until("it is heard", || {
            ui.tell("Updated");
            spin(200);
            !heard.lock().unwrap().is_empty()
        });
        let all = std::mem::take(&mut *heard.lock().unwrap());
        assert!(all.iter().all(|t| t == "Updated"), "{all:?}");
    }
    // And from the window itself, where GTK 4.22 ends the program without the bus (the widgets above do it in the GTK of the package).
    say(&ui.window, "From the window");
    heard_by(&["From the window"]);
    spin(300);
}

/// One place asks GTK to announce, and it looks first (`say`).
#[test]
fn only_one_place_announces() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let asks: usize = fs::read_dir(src)
        .unwrap()
        .map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
        .map(|t| t.matches(concat!(".ann", "ounce(")).count())
        .sum();
    assert_eq!(asks, 1);
}

static SHOTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The window of a question: called from the one test that has GTK.
fn the_question(app: &adw::Application, narrow: bool) {
    let said = Rc::new(RefCell::new(Vec::<String>::new()));
    let spin = |ms: u64| {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let open = |data: serde_json::Value| {
        said.borrow_mut().clear();
        let of = said.clone();
        let q = question::read(asked(data).to_string().as_bytes()).unwrap();
        let (w, front) = question::build(app, &q, move |word| of.borrow_mut().push(word.into()));
        if narrow {
            w.set_default_size(360, -1);
        }
        w.present();
        spin(200);
        shot(&w, "question");
        (w, front)
    };
    fn all<T: IsA<gtk::Widget>>(of: &impl IsA<gtk::Widget>, out: &mut Vec<T>) {
        let mut child = of.first_child();
        while let Some(c) = child {
            if let Ok(t) = c.clone().downcast::<T>() {
                out.push(t);
            }
            all(&c, out);
            child = c.next_sibling();
        }
    }
    let button = |w: &adw::ApplicationWindow, text: &str| {
        let mut b: Vec<gtk::Button> = Vec::new();
        all(w, &mut b);
        b.into_iter()
            .find(|b| b.label().as_deref() == Some(text))
            .unwrap()
    };
    let check = |w: &adw::ApplicationWindow| {
        let mut c: Vec<gtk::CheckButton> = Vec::new();
        all(w, &mut c);
        c.pop()
    };
    let data = json!({"data": {"label": "Elimina anche i suoi dati e le impostazioni (240 MB)"}});

    // At the beginning only "Cancel" can be pressed, and it has the focus; the data stay unless the person says so.
    let (w, front) = open(data.clone());
    let (yes, no, choice) = (
        button(&w, "Rimuovi"),
        button(&w, "Annulla"),
        check(&w).unwrap(),
    );
    assert!(
        !yes.is_sensitive() && !choice.is_sensitive() && no.is_sensitive() && !choice.is_active()
    );
    assert_eq!(
        gtk::prelude::GtkWindowExt::focus(&w),
        Some(no.clone().upcast())
    );
    // A screen reader begins with the title of the window, and says at each answer what it is about.
    assert!(w.title().is_some_and(|t| t.starts_with("Rimuovere ")));
    for b in [&yes, &no] {
        let about = gtk::AccessibleRelation::DescribedBy;
        assert!(gtk::test_accessible_has_relation(b, about));
    }
    assert!(!narrow || w.width() == 360, "{}", w.width());
    // (This display has no keyboard, so no window is ever in front by itself.) Behind another one it can wait as long as it likes.
    spin(1100);
    assert!(!yes.is_sensitive() && !choice.is_sensitive());
    front(true);
    spin(500);
    // Away and back: the second begins again.
    front(false);
    front(true);
    spin(700);
    assert!(!yes.is_sensitive());
    spin(500);
    assert!(yes.is_sensitive() && choice.is_sensitive());
    front(false);
    assert!(!yes.is_sensitive() && !choice.is_sensitive() && no.is_sensitive());
    front(true);
    spin(1100);
    choice.set_active(true);
    yes.emit_clicked();
    // One answer, whatever comes after it.
    no.emit_clicked();
    assert_eq!(*said.borrow(), ["remove-data"]);

    let (w, front) = open(data);
    front(true);
    spin(1100);
    button(&w, "Rimuovi").emit_clicked();
    assert_eq!(*said.borrow(), ["remove"]);
    let (w, _) = open(
        json!({"data_stays": "I dati restano: Panpak non sa di chi sono.", "apart": "da github.com/autore"}),
    );
    assert!(check(&w).is_none());
    w.close();
    assert_eq!(*said.borrow(), ["cancel"]);
    // A name with no end: the buttons are there all the same.
    let (w, _) =
        open(json!({"title": "Rimuovere ".to_string() + &"W".repeat(300) + "?", "icon": "AAAA"}));
    assert!(!narrow || w.width() == 360, "{}", w.width());
    for b in ["Annulla", "Rimuovi"] {
        let at = button(&w, b).compute_bounds(&w).unwrap();
        assert!(
            at.y() > 0.0 && at.y() + at.height() <= w.height() as f32,
            "{b}: {at:?} in {}",
            w.height()
        );
    }
    button(&w, "Annulla").emit_clicked();
    assert_eq!(*said.borrow(), ["cancel"]);
}

/// The program of a question, started by `the_process_of_a_question`. Not a test by itself.
#[test]
#[ignore = "it is the other process of every_page"]
fn question_process() {
    use std::os::fd::FromRawFd;
    let Some(fd) = std::env::var("PANPAK_TEST_QUESTION").ok() else {
        return;
    };
    // SAFETY: the test that started this process put its end of the socket there.
    let panpak = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd.parse().unwrap()) };
    own_style();
    glib::set_prgname(Some(APP_ID));
    gio::resources_register_include!("panpak.gresource").unwrap();
    question::run(panpak);
    // With a theme of GTK in its place, libadwaita has no style: the corners and the buttons are others.
    let theme = gtk::Settings::default().unwrap().gtk_theme_name();
    assert_eq!(theme.as_deref(), Some("Adwaita-empty"));
}

/// The real program, while somebody else has its name on the bus, as the main window does: it opens by itself, only when it is told to, and ends with `panpak`.
fn the_process_of_a_question() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    };
    let bus = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>)
        .expect("a bus of the test");
    let held = Rc::new(std::cell::Cell::new(false));
    let got = held.clone();
    let name = gio::bus_own_name_on_connection(
        &bus,
        APP_ID,
        gio::BusNameOwnerFlags::NONE,
        move |_, _| got.set(true),
        |_, _| panic!("the name was not free"),
    );
    let filter = bus.add_filter(|_, m, incoming| {
        if incoming
            && m.interface()
                .is_some_and(|i| i == "org.freedesktop.Application" || i == "org.gtk.Actions")
        {
            panic!("the window of the question spoke with the main one");
        }
        Some(m.clone())
    });
    while !held.get() {
        glib::MainContext::default().iteration(true);
    }
    let start = || {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let fd = theirs.as_raw_fd();
        let mut c = std::process::Command::new(std::env::current_exe().unwrap());
        c.args(["--ignored", "--exact", "window_tests::question_process"])
            .env("PANPAK_TEST_QUESTION", fd.to_string())
            .env("GTK_THEME", "Adwaita:dark");
        // SAFETY: only fcntl.
        unsafe {
            c.pre_exec(move || {
                libc::fcntl(fd, libc::F_SETFD, 0);
                Ok(())
            })
        };
        let child = c.stdout(std::process::Stdio::null()).spawn().unwrap();
        ours.set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        (&ours)
            .write_all(format!("{}\n", asked(json!({"data_stays": "x"}))).as_bytes())
            .unwrap();
        (child, BufReader::new(ours))
    };
    let next = |r: &mut BufReader<UnixStream>| {
        let mut l = String::new();
        r.read_line(&mut l).map(|_| l)
    };
    let ends = |mut child: std::process::Child| {
        let until = Instant::now() + Duration::from_secs(5);
        let status = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break s;
            }
            assert!(Instant::now() < until, "it is still there");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(status.success(), "{status}");
    };
    // Told to appear; then `panpak` goes away.
    let (child, mut r) = start();
    assert_eq!(next(&mut r).unwrap(), "ready\n");
    // It waits for the word.
    r.get_ref()
        .set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    assert!(next(&mut r).is_err());
    r.get_ref()
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    r.get_mut().write_all(b"show\n").unwrap();
    assert_eq!(next(&mut r).unwrap(), "shown\n");
    drop(r);
    ends(child);
    // Not told in time: it ends, and never said that it was shown.
    let (child, mut r) = start();
    assert_eq!(next(&mut r).unwrap(), "ready\n");
    r.get_ref().shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(next(&mut r).unwrap(), "");
    ends(child);
    bus.remove_filter(filter);
    gio::bus_unown_name(name);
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
