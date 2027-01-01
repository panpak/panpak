// SPDX-License-Identifier: MIT OR Apache-2.0
//! The window that asks a question, in a process of its own (PANPAK-FORMAT.md §9.11). `panpak` sends the question with every text ready, and gets one word back. The window shows itself only when
//! `panpak` says so, and it never answers yes by itself: the focus is on "Cancel", the rest can be pressed a second after the window became the active one, and closing it is a no.
use crate::{follow_scheme, label};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use serde::Deserialize;
use std::{
    cell::Cell,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    rc::Rc,
    time::Duration,
};

/// The longest question: its picture has 256 KiB at most.
const MOST: u64 = 1 << 20;
/// How long `panpak` may take to say something: it is waiting for this window.
const SOON: Duration = Duration::from_secs(20);
/// Before this nothing but "Cancel" can be pressed: a click or a key that was meant for something else is no answer.
const ARM: Duration = Duration::from_secs(1);
/// The widest side of a picture, as `panpak-icon` checks it.
const SIDE: u32 = 1024;

/// A field that this window does not know could be a warning, so such a question is not shown.
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    panpak_json: u32,
    #[allow(dead_code)]
    panpak: String,
    #[allow(dead_code)]
    lang: String,
    id: String,
    answers: Vec<String>,
    question: Question,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Question {
    kind: String,
    #[allow(dead_code)]
    app_id: String,
    title: String,
    same_name: Option<String>,
    icon: Option<String>,
    data: Option<Data>,
    data_stays: Option<String>,
    yes: String,
    no: String,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Data {
    label: String,
    text: String,
    stays: Option<String>,
}

pub fn read(line: &[u8]) -> Option<Asked> {
    let a: Asked = serde_json::from_slice(line).ok()?;
    let words: &[&str] = match a.question.data {
        Some(_) => &["remove", "remove-data"],
        None => &["remove"],
    };
    (a.panpak_json == crate::contract::CONTRACT
        && a.question.kind == "remove"
        && a.answers == words)
        .then_some(a)
}

/// The picture, read in Rust: this process is the one that says yes, so the bytes of a package go to no other reader. `None` for one that is not whole.
fn picture(base64: &str) -> Option<gdk::MemoryTexture> {
    let bytes = glib::base64_decode(base64);
    let mut d = png::Decoder::new_with_limits(
        std::io::Cursor::new(&bytes[..]),
        png::Limits {
            bytes: (SIDE * SIDE * 8) as usize,
        },
    );
    d.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut r = d.read_info().ok()?;
    let (w, h) = r.info().size();
    if w > SIDE || h > SIDE {
        return None;
    }
    let mut pixels = vec![0; r.output_buffer_size()?];
    let of = r.next_frame(&mut pixels).ok()?;
    pixels.truncate(of.buffer_size());
    let rgba = match of.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::GrayscaleAlpha => pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        _ => return None,
    };
    Some(gdk::MemoryTexture::new(
        w as i32,
        h as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(rgba),
        w as usize * 4,
    ))
}

/// The window, not shown yet, and what is called when it comes to the front or leaves it. `answer` gets one word, once.
pub fn build(
    app: &adw::Application,
    asked: &Asked,
    answer: impl Fn(&str) + 'static,
) -> (adw::ApplicationWindow, Rc<impl Fn(bool)>) {
    let q = &asked.question;
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 20);
    head.add_css_class("head");
    head.add_css_class("compact");
    let image = match q.icon.as_deref().and_then(picture) {
        Some(p) => gtk::Image::from_paintable(Some(&p)),
        None => gtk::Image::from_icon_name("org.panpak.Panpak-windows-symbolic"),
    };
    image.set_pixel_size(64);
    // The title has the name.
    image.set_accessible_role(gtk::AccessibleRole::Presentation);
    head.append(&image);
    let titles = gtk::Box::new(gtk::Orientation::Vertical, 4);
    titles.set_valign(gtk::Align::Center);
    titles.set_hexpand(true);
    let title = label(&q.title, &["explain-title"]);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    // The name is of who made the app: one with no end leaves room for the buttons. The whole of it is in the tooltip, and read aloud.
    title.set_lines(3);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_tooltip_text(Some(&q.title));
    titles.append(&title);
    let which = q.same_name.as_ref().map(|s| label(s, &["head-text"]));
    if let Some(w) = &which {
        titles.append(w);
    }
    head.append(&titles);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 16);
    body.add_css_class("explain");
    body.set_vexpand(true);
    let choice = gtk::CheckButton::new();
    if let Some(d) = &q.data {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        line.add_css_class("box");
        line.add_css_class("choice");
        let words = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let first = label(&d.label, &["strong"]);
        let then = label(&d.text, &["secondary"]);
        words.append(&first);
        words.append(&then);
        choice.set_child(Some(&words));
        choice.set_hexpand(true);
        choice.update_relation(&[
            gtk::accessible::Relation::LabelledBy(&[first.upcast_ref()]),
            gtk::accessible::Relation::DescribedBy(&[then.upcast_ref()]),
        ]);
        line.append(&choice);
        body.append(&line);
        if let Some(s) = &d.stays {
            // Its room is there from the beginning: nothing moves below the pointer. Hidden, it is not read aloud either.
            let stays = gtk::Stack::builder().vhomogeneous(true).build();
            stays.add_named(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("off"));
            stays.add_named(&label(s, &["secondary"]), Some("on"));
            let of = stays.clone();
            let said = s.clone();
            choice.connect_toggled(move |c| {
                if c.is_active() {
                    c.announce(&said, gtk::AccessibleAnnouncementPriority::Medium);
                }
                of.set_visible_child_name(if c.is_active() { "on" } else { "off" });
            });
            body.append(&stays);
        }
    }
    if let Some(s) = &q.data_stays {
        body.append(&label(s, &["plain"]));
    }
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_homogeneous(true);
    buttons.add_css_class("answers");
    let no = gtk::Button::builder()
        .label(&q.no)
        .css_classes(["big"])
        .build();
    let yes = gtk::Button::builder()
        .label(&q.yes)
        .css_classes(["big", "destructive-action"])
        .build();
    buttons.append(&no);
    buttons.append(&yes);
    // What the answer is about, for who hears the buttons and does not see what is above them.
    let mut about: Vec<&gtk::Accessible> = vec![title.upcast_ref()];
    about.extend(which.as_ref().map(|w| w.upcast_ref::<gtk::Accessible>()));
    for b in [&no, &yes] {
        b.update_relation(&[gtk::accessible::Relation::DescribedBy(&about)]);
    }

    let view = adw::ToolbarView::new();
    view.add_top_bar(
        &adw::HeaderBar::builder()
            .decoration_layout(":close")
            .title_widget(&adw::WindowTitle::new("Panpak", ""))
            .build(),
    );
    view.add_top_bar(&head);
    // Never in what scrolls: whatever the texts are, both answers are in sight.
    view.add_bottom_bar(&buttons);
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&body)
        .build();
    view.set_content(Some(&scrolled));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        // The focus is on "Cancel", below the question: a screen reader says the title first, so it is the question.
        .title(&q.title)
        .icon_name(crate::APP_ID)
        .default_width(544)
        .width_request(360)
        .content(&view)
        .build();
    follow_scheme(&window);

    let said = Rc::new(Cell::new(false));
    let answer = Rc::new(answer);
    let end = {
        let window = window.downgrade();
        move |word: &str| {
            if !said.replace(true) {
                answer(word);
            }
            if let Some(w) = window.upgrade() {
                w.destroy();
            }
        }
    };
    let of = end.clone();
    no.connect_clicked(move |_| of("cancel"));
    let of = end.clone();
    let deletes = choice.clone();
    yes.connect_clicked(move |_| {
        of(if deletes.is_active() {
            "remove-data"
        } else {
            "remove"
        })
    });
    let of = end.clone();
    window.connect_close_request(move |_| {
        of("cancel");
        glib::Propagation::Stop
    });
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            end("cancel");
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);

    yes.set_sensitive(false);
    choice.set_sensitive(false);
    gtk::prelude::GtkWindowExt::set_focus(&window, Some(&no));
    // Counted from when the person has it in front, and again each time: a window that was behind another one is not read yet. (The way a click falls through to it is of the desktop.)
    let waits: Rc<Cell<Option<glib::SourceId>>> = Rc::default();
    let in_front = Rc::new(move |front: bool| {
        if let Some(t) = waits.take() {
            t.remove();
        }
        if !front {
            yes.set_sensitive(false);
            choice.set_sensitive(false);
            return;
        }
        let (yes, choice, done) = (yes.clone(), choice.clone(), waits.clone());
        waits.set(Some(glib::timeout_add_local_once(ARM, move || {
            done.set(None);
            yes.set_sensitive(true);
            choice.set_sensitive(true);
        })));
    });
    let of = in_front.clone();
    window.connect_is_active_notify(move |w| of(w.is_active()));
    (window, in_front)
}

/// The whole program of such a start.
pub fn run(panpak: UnixStream) -> glib::ExitCode {
    let _ = panpak.set_read_timeout(Some(SOON));
    let Ok(from) = panpak.try_clone() else {
        return glib::ExitCode::FAILURE;
    };
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    let got = from.by_ref().take(MOST).read_until(b'\n', &mut line);
    let Some(asked) = got.ok().and_then(|_| read(&line)) else {
        return glib::ExitCode::FAILURE;
    };
    // Its own program, whatever holds the name on the bus: the main window has the same one.
    let app = adw::Application::builder()
        .application_id(crate::APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let from = Rc::new(Cell::new(Some(from)));
    app.connect_activate(move |app| {
        let say = {
            let panpak = panpak.try_clone();
            move |text: &str| {
                panpak
                    .as_ref()
                    .is_ok_and(|mut p| p.write_all(format!("{text}\n").as_bytes()).is_ok())
            }
        };
        let say = Rc::new(say);
        let (of, id) = (say.clone(), asked.id.clone());
        let (window, _) = build(app, &asked, move |word| {
            of(&format!("answer {id} {word}"));
        });
        let Some(mut from) = from.take() else { return };
        let mut word = String::new();
        let may = say("ready") && from.read_line(&mut word).is_ok() && word == "show\n";
        if !may {
            // Too late: it never appears.
            return app.quit();
        }
        window.connect_map(move |_| {
            say("shown");
        });
        window.present();
        // The end of `panpak` is the end of the question.
        let _ = from.get_ref().set_read_timeout(None);
        let app = app.clone();
        glib::spawn_future_local(async move {
            let _ = gio::spawn_blocking(move || from.read_line(&mut String::new())).await;
            app.quit();
        });
    });
    app.run_with_args::<&str>(&[])
}
