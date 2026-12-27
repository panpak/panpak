// SPDX-License-Identifier: MIT OR Apache-2.0
//! The actor's side of the file dialog (docs/FILE-CHOOSER.md): the router sends the call of the app in a frame; the actor parses it again, shows the
//! dialog of the desktop, shares what the user chose and answers with a frame that carries the token of the request. One dialog at a time per copy and
//! at most five a minute; the work is on a thread of its own because the user takes as long as they take.

use panpak_core::chooserhost::{self, HostCtx, Outcome};
use panpak_core::dbus::Value;
use panpak_core::filechooser::{self, Call};
use panpak_core::frames;
use std::{
    collections::VecDeque,
    io::Write,
    os::unix::net::UnixStream,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// Dialogs a copy may open in a minute.
const PER_MINUTE: usize = 5;
/// Drags whose files a copy may retrieve in a minute (each one needs a drag of the user; the limit stops an app that tries keys).
const DROPS_PER_MINUTE: usize = 20;

type Runner = dyn Fn(&HostCtx, &Call) -> Outcome + Send + Sync;
/// Where the dialog starts for a folder that the app names (`HostCtx::start_folder`); another one in the tests.
type Start = dyn Fn(&HostCtx, &str) -> Option<String> + Send + Sync;
type Writer = Arc<Mutex<UnixStream>>;

struct Gate {
    busy: AtomicBool,
    recent: Mutex<VecDeque<Instant>>,
    per_minute: usize,
}

/// Lets a dialog go only when none is open and fewer than five were opened in the last minute. Dropping the permit frees the copy.
struct Permit(Arc<Gate>);

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::SeqCst);
    }
}

impl Gate {
    fn try_enter(self: &Arc<Self>, now: Instant) -> Result<Permit, &'static str> {
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("busy");
        }
        let permit = Permit(self.clone());
        let mut r = self.recent.lock().map_err(|_| "internal error")?;
        while r
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60))
        {
            r.pop_front();
        }
        if r.len() >= self.per_minute {
            return Err("too many in a minute");
        }
        r.push_back(now);
        Ok(permit)
    }
}

pub struct Actor {
    /// Whether a refusal is also told in a notification of the desktop (not in the tests, which have no desktop of their own).
    notify: bool,
    ctx: Arc<HostCtx>,
    gate: Arc<Gate>,
    drops: Arc<Gate>,
    runner: Arc<Runner>,
    start: Arc<Start>,
}

impl Actor {
    pub fn new(ctx: HostCtx) -> Actor {
        Actor {
            notify: true,
            ..Actor::with_runner(ctx, chooserhost::run)
        }
    }

    /// A request that was not served: a line on standard error and a notification, then the app is told "cancelled" (the router maps the code).
    fn refused(&self, writer: &Writer, token: u32, why: &str) {
        eprintln!("panpak: file dialog refused: {why}");
        if self.notify {
            chooserhost::notify(
                "Panpak",
                &format!("The file dialog could not be shown: {why}."),
            );
        }
        write_answer(writer, token, 2, None);
    }

    /// With another way to show the dialog (tests).
    pub fn with_runner(
        ctx: HostCtx,
        runner: impl Fn(&HostCtx, &Call) -> Outcome + Send + Sync + 'static,
    ) -> Actor {
        Actor {
            notify: false,
            ctx: Arc::new(ctx),
            gate: Arc::new(Gate {
                busy: AtomicBool::new(false),
                recent: Mutex::new(VecDeque::new()),
                per_minute: PER_MINUTE,
            }),
            drops: Arc::new(Gate {
                busy: AtomicBool::new(false),
                recent: Mutex::new(VecDeque::new()),
                per_minute: DROPS_PER_MINUTE,
            }),
            runner: Arc::new(runner),
            start: Arc::new(|ctx: &HostCtx, p: &str| ctx.start_folder(p)),
        }
    }

    /// A request frame of kind file chooser: the token of the router and the call of the app. Answered on `writer` when the dialog ends.
    pub fn request(&self, payload: &[u8], writer: Writer) {
        let Some((token, raw)) = filechooser::parse_request_payload(payload) else {
            return;
        };
        let permit = match self.gate.try_enter(Instant::now()) {
            Ok(p) => p,
            Err(why) => {
                let why = match why {
                    "busy" => "a file dialog is already open",
                    "too many in a minute" => "too many file dialogs in a minute",
                    other => other,
                };
                self.refused(&writer, token, why);
                return;
            }
        };
        let doc_prefix = format!("{}/doc/", self.ctx.runtime_dir);
        // The call is parsed again here: the router is not trusted to have filtered it.
        let call = match filechooser::parse_call(raw, &doc_prefix) {
            Ok(c) => c,
            Err(e) => {
                self.refused(&writer, token, &panpak_core::err_text(&e));
                return;
            }
        };
        let (ctx, runner, start, raw) = (
            self.ctx.clone(),
            self.runner.clone(),
            self.start.clone(),
            raw.to_vec(),
        );
        let spawned = std::thread::Builder::new()
            .name("file-dialog".into())
            .spawn({
                let writer = writer.clone();
                move || {
                    // The folder to start in is resolved on the host, which can wait on a network mount that does not answer: here, on the thread of
                    // this dialog, not on the thread that reads the requests of the app (opening addresses goes on). The call was checked above.
                    let call = filechooser::parse_call_with(&raw, &doc_prefix, &|p| start(&ctx, p))
                        .unwrap_or(call);
                    for l in &call.left_out {
                        eprintln!("panpak: file dialog: {l}");
                    }
                    let outcome = runner(&ctx, &call);
                    // The copy is free again before the answer is written: the router may send the dialog that waits as soon as it reads the answer.
                    drop(permit);
                    match outcome {
                        Outcome::Done(dict) => write_parts(&writer, token, &dict),
                        Outcome::Ended { code, log, user } => {
                            if code != 1 {
                                eprintln!("panpak: file dialog: {log}");
                            }
                            if let Some(u) = user {
                                chooserhost::notify("Panpak", &u);
                            }
                            write_answer(&writer, token, code, None);
                        }
                    }
                }
            });
        if spawned.is_err() {
            write_answer(&writer, token, 2, None);
        }
    }
}

impl Actor {
    /// A request frame of kind file transfer: the token of the router and the key of a drag. The files
    /// are retrieved and shared on a thread of their own (a file may sit on a network mount that does not answer); one drag at a time per copy.
    pub fn retrieve(&self, payload: &[u8], writer: Writer) {
        let Some((token, raw)) = filechooser::parse_request_payload(payload) else {
            return;
        };
        // The key is checked again here: the router is not trusted to have checked it.
        let key = match std::str::from_utf8(raw) {
            Ok(k) if panpak_core::dbus::key_shape_ok(k) => k.to_string(),
            _ => {
                eprintln!("panpak: drag refused: the key is malformed");
                write_answer(&writer, token, 2, None);
                return;
            }
        };
        let permit = match self.drops.try_enter(Instant::now()) {
            Ok(p) => p,
            Err(why) => {
                eprintln!("panpak: drag refused: {why}");
                write_answer(&writer, token, 2, None);
                return;
            }
        };
        let ctx = self.ctx.clone();
        let notify = self.notify;
        let spawned = std::thread::Builder::new()
            .name("drag-files".into())
            .spawn({
                let writer = writer.clone();
                move || {
                    let outcome = chooserhost::retrieve(&ctx, &key);
                    drop(permit);
                    match outcome {
                        chooserhost::Dropped::Files(uris) => {
                            write_parts(&writer, token, &filechooser::result_dict(&uris, &[]))
                        }
                        chooserhost::Dropped::Ended { log, user } => {
                            eprintln!("panpak: drag: {log}");
                            // The app gets its answer first: a toolkit waits for it only a few seconds (Qt, 5), and a notification may take longer.
                            write_answer(&writer, token, 2, None);
                            if let (Some(u), true) = (user, notify) {
                                chooserhost::notify(
                                    &panpak_core::i18n::tr(
                                        panpak_core::messages::DROP_REFUSED_TITLE,
                                    ),
                                    &u,
                                );
                            }
                        }
                    }
                }
            });
        if spawned.is_err() {
            write_answer(&writer, token, 2, None);
        }
    }
}

/// The files of a dialog or of a drag, in frames of at most `MAX_FILES` addresses that each fit a frame: every frame but the last has the code `PART`, the last 0 and
/// what else is in the answer. When one address does not fit a frame alone nothing is given.
fn write_parts(writer: &Writer, token: u32, dict: &Value) {
    let Some((uris, rest)) = filechooser::read_result_dict(dict) else {
        return write_answer(writer, token, 2, None);
    };
    let part = |group: &[String]| {
        let d = filechooser::result_dict(group, &[]);
        frames::encode_chooser_response(&filechooser::response_text(
            token,
            filechooser::PART,
            Some(&d),
        ))
        .ok()
    };
    let last = |group: &[String]| {
        let d = filechooser::result_dict(group, &rest);
        frames::encode_chooser_response(&filechooser::response_text(token, 0, Some(&d))).is_ok()
    };
    if uris.iter().any(|u| part(std::slice::from_ref(u)).is_none()) {
        eprintln!("panpak: the address of a file is too long: no file is given");
        return write_answer(writer, token, 2, None);
    }
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let mut group: &[String] = &[];
    let mut from = 0;
    for to in 1..=uris.len() {
        if to - from > filechooser::MAX_FILES || part(&uris[from..to]).is_none() {
            parts.extend(part(group));
            from = to - 1;
        }
        group = &uris[from..to];
    }
    // The rest of the answer does not fit beside the last files: it goes in a frame of its own.
    if !group.is_empty() && !last(group) {
        if let Some(f) = part(group) {
            parts.push(f);
            group = &[];
        }
    }
    if let Ok(mut w) = writer.lock() {
        for f in parts {
            if w.write_all(&f).is_err() {
                return;
            }
        }
    }
    let end = filechooser::result_dict(group, &rest);
    write_answer(writer, token, 0, Some(&end));
}

/// Answer a request that cannot be served: ended, with a line on standard error.
pub fn answer_ended(writer: &Writer, payload: &[u8], why: &str) {
    if let Some((token, _)) = filechooser::parse_request_payload(payload) {
        eprintln!("panpak: file dialog refused: {why}");
        write_answer(writer, token, 2, None);
    }
}

fn write_answer(writer: &Writer, token: u32, code: u32, dict: Option<&Value>) {
    let frame = |code, dict: Option<&Value>| {
        frames::encode_chooser_response(&filechooser::response_text(token, code, dict)).ok()
    };
    let mut out = frame(code, dict);
    if out.is_none() {
        // The files that were chosen come before the filter that was in use. The choices of the person stay: without them the app would take its own.
        out = frame(code, dict.map(filechooser::without_filter).as_ref());
        let what = match out {
            Some(_) => "the filter in use is left out",
            None => "the app is told that the dialog ended",
        };
        eprintln!("panpak: file dialog: the answer is too long: {what}");
    }
    if let Some(f) = out.or_else(|| frame(2, None)) {
        if let Ok(mut w) = writer.lock() {
            let _ = w.write_all(&f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use panpak_core::dbus::{encode_message, Message, CALL};
    use std::io::Read;
    use std::sync::OnceLock;

    fn ctx() -> HostCtx {
        HostCtx {
            app_id: "panpak.org.example.App".into(),
            app_name: "Example".into(),
            runtime_dir: "/run/user/1000".into(),
            writable_roots: Arc::new(OnceLock::new()),
            granted: Arc::new(OnceLock::new()),
            view_home: None,
        }
    }

    fn call_bytes(member: &str, opts: Vec<Value>) -> Vec<u8> {
        let m = Message {
            kind: CALL,
            serial: 9,
            path: Some("/org/freedesktop/portal/desktop".into()),
            interface: Some(filechooser::IFACE.into()),
            member: Some(member.into()),
            destination: Some("org.freedesktop.portal.Desktop".into()),
            signature: "ssa{sv}".into(),
            body: vec![
                Value::str("wayland:abc"),
                Value::str("Open a file"),
                Value::Array("{sv}".into(), opts),
            ],
            ..Default::default()
        };
        encode_message(&m).unwrap()
    }

    fn entry(k: &str, v: Value) -> Value {
        Value::Entry(Box::new(Value::str(k)), Box::new(Value::variant(v)))
    }

    /// Run one request and read the frame that comes back.
    /// The answer to a call, with its parts put together.
    fn ask(actor: &Actor, token: u32, raw: &[u8]) -> (u32, u32, Option<Value>) {
        let (a, mut b) = UnixStream::pair().unwrap();
        b.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        actor.request(
            &filechooser::request_payload(token, raw),
            Arc::new(Mutex::new(a)),
        );
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut before: Vec<String> = Vec::new();
        loop {
            while let Ok(Some((r, used))) = frames::parse_response(&buf) {
                buf.drain(..used);
                assert_eq!(r.status, frames::Status::Chooser);
                let (t, code, dict) =
                    filechooser::parse_response_text(&r.text).expect("a valid answer");
                let Some((uris, rest)) = dict.as_ref().and_then(filechooser::read_result_dict)
                else {
                    return (t, code, dict);
                };
                before.extend(uris);
                if code != filechooser::PART {
                    return (t, code, Some(filechooser::result_dict(&before, &rest)));
                }
                assert!(rest.is_empty());
            }
            let n = b.read(&mut chunk).unwrap();
            assert!(n > 0, "the actor closed without an answer");
            buf.extend_from_slice(&chunk[..n]);
        }
    }

    #[test]
    fn a_start_folder_that_waits_does_not_stop_the_reading_of_requests() {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let mut actor = Actor::with_runner(ctx(), |_, call| {
            let folder = call.opts.iter().any(|(k, _)| k == "current_folder");
            Outcome::Ended {
                code: if folder { 1 } else { 2 },
                log: String::new(),
                user: None,
            }
        });
        // A folder that hangs as a stuck network mount would, until released.
        actor.start = Arc::new(move |_, _| {
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
            Some("/home/user/Downloads".into())
        });
        let raw = call_bytes(
            "SaveFile",
            vec![entry(
                "current_folder",
                Value::Array(
                    "y".into(),
                    b"/home/user/Downloads\0"
                        .iter()
                        .map(|b| Value::Byte(*b))
                        .collect(),
                ),
            )],
        );
        let (a, mut b) = UnixStream::pair().unwrap();
        let t0 = Instant::now();
        actor.request(
            &filechooser::request_payload(7, &raw),
            Arc::new(Mutex::new(a)),
        );
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "the request waited for the start folder: {:?}",
            t0.elapsed()
        );
        release.send(()).unwrap();
        b.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let (token, code, _) = loop {
            if let Ok(Some((r, _))) = frames::parse_response(&buf) {
                break filechooser::parse_response_text(&r.text).unwrap();
            }
            let n = b.read(&mut chunk).unwrap();
            assert!(n > 0);
            buf.extend_from_slice(&chunk[..n]);
        };
        // The dialog still got the folder, once it was resolved.
        assert_eq!((token, code), (7, 1));
    }

    /// Every answer frame the actor wrote, as (token, code, number of addresses).
    fn read_all(mut b: UnixStream) -> Vec<(u32, u32, usize)> {
        let mut buf = Vec::new();
        b.read_to_end(&mut buf).unwrap();
        let mut out = Vec::new();
        let mut at = 0;
        while let Ok(Some((r, n))) = frames::parse_response(&buf[at..]) {
            let (t, c, d) = filechooser::parse_response_text(&r.text).unwrap();
            let uris = d
                .and_then(|d| match d {
                    Value::Array(_, e) => e.into_iter().find_map(|e| match e {
                        Value::Entry(_, v) => match *v {
                            Value::Variant(i) => match *i {
                                Value::Array(_, items) => Some(items.len()),
                                _ => None,
                            },
                            _ => None,
                        },
                        _ => None,
                    }),
                    _ => None,
                })
                .unwrap_or(0);
            out.push((t, c, uris));
            at += n;
        }
        assert_eq!(at, buf.len(), "bytes that are not a frame");
        out
    }

    #[test]
    fn the_files_of_a_drag_go_in_parts_that_each_fit_a_frame() {
        let uri =
            |i: usize, len: usize| format!("file:///run/user/1000/doc/d{i}/{}", "n".repeat(len));
        let files = |v: Vec<String>| filechooser::result_dict(&v, &[]);
        // 130 short addresses: parts of 64, the last with the code 0.
        let (a, b) = UnixStream::pair().unwrap();
        let w: Writer = Arc::new(Mutex::new(a));
        write_parts(&w, 9, &files((0..130).map(|i| uri(i, 8)).collect()));
        drop(w);
        assert_eq!(
            read_all(b),
            vec![
                (9, filechooser::PART, 64),
                (9, filechooser::PART, 64),
                (9, 0, 2)
            ]
        );
        // Long addresses: a part ends before the frame would be too large, so it has fewer than 64.
        let (a, b) = UnixStream::pair().unwrap();
        let w: Writer = Arc::new(Mutex::new(a));
        write_parts(&w, 9, &files((0..64).map(|i| uri(i, 1500)).collect()));
        drop(w);
        let got = read_all(b);
        assert!(
            got.len() > 1 && got.iter().all(|(_, _, n)| *n < 64),
            "{got:?}"
        );
        assert_eq!(got.iter().map(|(_, _, n)| n).sum::<usize>(), 64);
        assert_eq!(got.last().map(|(_, c, _)| *c), Some(0));
        // One address that cannot fit a frame alone: the drag ends, with no part before it.
        let (a, b) = UnixStream::pair().unwrap();
        let w: Writer = Arc::new(Mutex::new(a));
        write_parts(&w, 9, &files(vec![uri(0, 8), uri(1, 40000)]));
        drop(w);
        assert_eq!(read_all(b), vec![(9, 2, 0)]);
    }

    #[test]
    fn the_actor_filters_the_call_runs_the_dialog_and_answers_with_the_token() {
        let seen: Arc<Mutex<Vec<Call>>> = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let actor = Actor::with_runner(ctx(), move |_, call| {
            s2.lock().unwrap().push(call.clone());
            Outcome::Done(filechooser::result_dict(
                &["file:///run/user/1000/doc/ab/a.txt".to_string()],
                &[],
            ))
        });
        let raw = call_bytes(
            "OpenFile",
            vec![
                entry("multiple", Value::Bool(true)),
                entry("accept_label", Value::str("Open")),
                entry("evil", Value::str("x")),
                entry(
                    "current_folder",
                    Value::Array(
                        "y".into(),
                        b"/home/user/secret\0"
                            .iter()
                            .map(|b| Value::Byte(*b))
                            .collect(),
                    ),
                ),
                entry("current_name", Value::str("ignored for OpenFile")),
            ],
        );
        let (token, code, dict) = ask(&actor, 7, &raw);
        assert_eq!((token, code), (7, 0));
        assert!(dict.is_some());
        let calls = seen.lock().unwrap();
        let keys: Vec<&str> = calls[0].opts.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            ["multiple", "accept_label"],
            "unknown keys, a host folder and a key for another method are dropped"
        );
    }

    /// Every file, with the filter and the choices of the person, in as many frames as it takes. A file whose address does not fit a frame ends the dialog.
    #[test]
    fn a_long_answer_goes_in_parts_and_loses_nothing() {
        let types = vec![Value::Struct(vec![Value::U32(0), Value::str("*.kra")]); 100];
        let filter = Value::Struct(vec![Value::str("All"), Value::Array("(us)".into(), types)]);
        let choice = Value::Struct(vec![Value::str("encoding"), Value::str("utf-8")]);
        let choices = Value::Array("(ss)".into(), vec![choice]);
        let answer = move |n: usize, len: usize| {
            let uris: Vec<_> = (0..n)
                .map(|i| format!("file:///run/user/1000/doc/{i:02}/{}", "n".repeat(len)))
                .collect();
            let more = [
                ("choices".to_string(), choices.clone()),
                ("current_filter".into(), filter.clone()),
            ];
            filechooser::result_dict(&uris, &more)
        };
        let raw = call_bytes("OpenFile", vec![]);
        for (n, len) in [(1, 8), (64, 200), (64, 410), (64, 800), (65, 8), (1000, 40)] {
            let full = answer(n, len);
            let give = full.clone();
            let actor = Actor::with_runner(ctx(), move |_, _| Outcome::Done(give.clone()));
            assert!(ask(&actor, 7, &raw) == (7, 0, Some(full)), "{n} of {len}");
        }
        let full = answer(2, 40000);
        let actor = Actor::with_runner(ctx(), move |_, _| Outcome::Done(full.clone()));
        assert_eq!(ask(&actor, 7, &raw), (7, 2, None));
    }

    #[test]
    fn the_copy_is_free_before_the_answer_is_written() {
        // The router sends the dialog that waits as soon as it reads the answer of the one before: the gate must be open by then.
        let actor = Actor::with_runner(ctx(), |_, _| {
            Outcome::Done(filechooser::result_dict(
                &["file:///run/user/1000/doc/ab/a.txt".to_string()],
                &[],
            ))
        });
        let good = call_bytes("OpenFile", vec![]);
        for i in 0..PER_MINUTE as u32 {
            assert_eq!(ask(&actor, i, &good).1, 0, "dialog {i}");
        }
    }

    #[test]
    fn a_bad_call_a_second_dialog_and_too_many_dialogs_are_answered_as_ended() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let rx = Mutex::new(rx);
        let actor = Actor::with_runner(ctx(), move |_, _| {
            let _ = rx.lock().unwrap().recv_timeout(Duration::from_secs(5));
            Outcome::Ended {
                code: 1,
                log: "closed".into(),
                user: None,
            }
        });
        // Not a D-Bus message.
        assert_eq!(ask(&actor, 1, b"nonsense").1, 2);
        // A parent window of another form.
        let m = Message {
            kind: CALL,
            serial: 1,
            path: Some("/p".into()),
            interface: Some(filechooser::IFACE.into()),
            member: Some("OpenFile".into()),
            signature: "ssa{sv}".into(),
            body: vec![
                Value::str("file:///etc"),
                Value::str("t"),
                Value::Array("{sv}".into(), vec![]),
            ],
            ..Default::default()
        };
        assert_eq!(ask(&actor, 2, &encode_message(&m).unwrap()).1, 2);
        // While one dialog is open, the next one is refused at once.
        let good = call_bytes("OpenFile", vec![]);
        let (a, mut b) = UnixStream::pair().unwrap();
        actor.request(
            &filechooser::request_payload(3, &good),
            Arc::new(Mutex::new(a)),
        );
        assert_eq!(ask(&actor, 4, &good).1, 2);
        tx.send(()).unwrap();
        let mut buf = [0u8; 4096];
        b.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let n = b.read(&mut buf).unwrap();
        let (r, _) = frames::parse_response(&buf[..n]).unwrap().unwrap();
        assert_eq!(
            filechooser::parse_response_text(&r.text).unwrap().1,
            1,
            "the user closed the first dialog"
        );
    }

    #[test]
    fn at_most_five_dialogs_a_minute() {
        let gate = Arc::new(Gate {
            busy: AtomicBool::new(false),
            recent: Mutex::new(VecDeque::new()),
            per_minute: PER_MINUTE,
        });
        let t0 = Instant::now();
        for i in 0..PER_MINUTE {
            assert!(
                gate.try_enter(t0 + Duration::from_secs(i as u64)).is_ok(),
                "{i}"
            );
        }
        assert!(gate.try_enter(t0 + Duration::from_secs(10)).is_err());
        // Failed attempts do not keep the copy busy, and a minute later it works again.
        assert!(gate.try_enter(t0 + Duration::from_secs(62)).is_ok());
    }
}
