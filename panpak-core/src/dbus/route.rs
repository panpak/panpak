// SPDX-License-Identifier: MIT OR Apache-2.0
//! The router of the private bus of an app (step 13p): a state machine, with no I/O, so that it can be tested and fuzzed.
//!
//! One router serves all the copies of an app. Each connection of the app (`ClientId`) has one connection to the host bus behind it (a
//! `xdg-dbus-proxy` of the copy); the router sits between them. It reads the **header** of every message and passes the message on
//! unchanged (bytes and descriptors), with these exceptions:
//!
//! - the calls to the bus daemon about names and match rules (`RequestName`, `ReleaseName`, `GetNameOwner`, `NameHasOwner`,
//!   `ListQueuedOwners`, `StartServiceByName`, `AddMatch`, `RemoveMatch`): names the app owns live **here**, and a name that is not owned here goes to the host;
//! - messages for a name of the app or for the unique name of another connection of the app: delivered here, with the sender field set;
//! - `org.freedesktop.portal.OpenURI` calls: not passed on, handed to the opener (`Out::Open`);
//! - calls to `org.freedesktop.host.portal.Registry` from the app: refused (only the router registers the app's identity with the portal);
//! - the first thing after `Hello`: the router registers the identity `panpak.<id>` and, for a name `org.mpris.MediaPlayer2.*`, asks the host for an alias;
//! - calls to the input contexts of the input method portals (IBus, Fcitx): a connection reaches only the contexts it made, which the router learns
//!   from the answers to its `CreateInputContext` (§9.5 list 1), whatever name the call is addressed to, and only on the portal that made them
//!   (the call goes to the unique name of the portal that answered).
//!
//! The router decides what the app may do on the host bus only for the calls above, for the portal interfaces that need the identity of the app, and for
//! the `Properties` of the portal object (§9.5): whatever else it does not serve goes to the proxy, which filters. It reads a body only for those calls,
//! so that a message it does not understand is a message it passes on.

use super::wire::{
    encode_message, encode_with_body, parse_head, parse_message, reply_serial_offset,
    valid_dotted_name, Head, Limits, Message, Value, CALL, ERROR, RETURN, SIGNAL,
};
use std::collections::{HashMap, HashSet, VecDeque};

pub type ClientId = u32;

/// A unique connection name as the daemon gives it: `:` and digits, dots, `_` or `-`, at most 255 bytes.
fn valid_unique(s: &str) -> bool {
    s.len() > 1
        && s.len() <= 255
        && s.starts_with(':')
        && s[1..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The name of the daemon and its object.
/// The Response code of a file dialog that did not give a file, whatever the reason: the answer of a dialog the user cancelled.
const CANCELLED: u32 = 1;
pub const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
pub const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
pub const REGISTRY_IFACE: &str = "org.freedesktop.host.portal.Registry";
pub const OPENURI_IFACE: &str = "org.freedesktop.portal.OpenURI";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";
/// The object of the document portal, for the files of a drag and drop.
const DOCUMENTS_PATH: &str = "/org/freedesktop/portal/documents";
const FILE_TRANSFER_IFACE: &str = "org.freedesktop.portal.FileTransfer";
/// The owner the router gives for the document portal's name: the proxy does not show the real one, and only `RetrieveFiles` is served, by the
/// router (a toolkit that resolves the name sends its calls to this one).
const DOCUMENTS_OWNER: &str = ":panpak.documents";
/// Drags whose files wait for the actor, for one connection.
const MAX_RETRIEVALS: usize = 4;
pub const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";

/// Largest message the router passes (the protocol allows 128 MiB; apps do not send more than a few MiB on the session bus).
pub const MAX_MESSAGE: usize = 16 << 20;
pub const MAX_NAMES_PER_CLIENT: usize = 32;
pub const MAX_RULES_PER_CLIENT: usize = 64;
const MAX_RULE_LEN: usize = 1024;
/// Addresses that wait for their answer at once: more than the app may open in a row, so that the one rule on how many (PANPAK-FORMAT.md §9.3) is the one that refuses, and tells the person.
const MAX_OPENS_PER_CLIENT: usize = 32;
/// The longest `handle_token` that is kept while an address waits; with a longer one the handle is ours.
const MAX_TOKEN: usize = 256;
const MAX_SWALLOW: usize = 16;
/// Calls to the portal that wait for the answer to `Register` (one connection).
const MAX_HELD: usize = 16;
/// The first number of the router's own messages; the messages of the app must be below it.
const ROUTER_SERIAL_BASE: u32 = 0x4000_0001;
/// The most bytes of calls that wait for the answer to `Register`, per connection; a call with file descriptors does not wait.
const MAX_HELD_BYTES: usize = 1 << 20;
const SETTINGS_IFACE: &str = "org.freedesktop.portal.Settings";
const INHIBIT_IFACE: &str = "org.freedesktop.portal.Inhibit";
const SESSION_IFACE: &str = "org.freedesktop.portal.Session";
pub const PRINT_IFACE: &str = "org.freedesktop.portal.Print";
pub const SCREENCAST_IFACE: &str = "org.freedesktop.portal.ScreenCast";
pub const NOTIFICATION_IFACE: &str = "org.freedesktop.portal.Notification";
pub const CAMERA_IFACE: &str = "org.freedesktop.portal.Camera";
const PROPERTIES_IFACE: &str = "org.freedesktop.DBus.Properties";
/// The interfaces whose `CreateInputContext` makes an input context, on the IBus and the Fcitx portal (§9.5 list 1).
const IBUS_PORTAL_IFACE: &str = "org.freedesktop.IBus.Portal";
const FCITX_IM_IFACE: &str = "org.fcitx.Fcitx.InputMethod1";
/// Where the input contexts are: below the main object of IBus (not the object itself), and the node of the Fcitx contexts with every path below it.
const IBUS_CONTEXTS: &str = "/org/freedesktop/IBus/";
const FCITX_CONTEXTS: &str = "/org/freedesktop/portal/inputcontext";
/// The most input contexts one connection keeps.
const MAX_CONTEXTS: usize = 256;
/// The most calls of one connection whose answer the router waits to read (`Making`).
const MAX_MAKING: usize = 64;
const PORTAL_IFACE_PREFIX: &str = "org.freedesktop.portal.";
/// The notification service of the desktop (the permission `notifications`), its errors when the owner of the name is gone, and how many numbers the router keeps.
const NOTIFY_IFACE: &str = "org.freedesktop.Notifications";
const OWNER_GONE: [&str; 2] = [
    "org.freedesktop.DBus.Error.ServiceUnknown",
    "org.freedesktop.DBus.Error.NameHasNoOwner",
];
const NOTIFY_SIG: &str = "susssasa{sv}i";
const MAX_NOTES: usize = 1024;
/// The portal that keeps its own list of callers by their app id (documents), not by `Register`: not part of the identity rule.
const DOCUMENTS: &str = "org.freedesktop.portal.Documents";
/// The portal interfaces that stay open when the portal did not give the app an identity: appearance, the inhibit calls, the two the router serves,
/// and the requests and sessions of those. Every other `org.freedesktop.portal.*` interface (notifications, the camera, and the portals of tomorrow) is closed.
const OPEN_WITHOUT_IDENTITY: [&str; 6] = [
    SETTINGS_IFACE,
    INHIBIT_IFACE,
    OPENURI_IFACE,
    crate::filechooser::IFACE,
    REQUEST_IFACE,
    SESSION_IFACE,
];

/// What the portal said to the `Register` call of this connection.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Identity {
    /// Nothing was registered (no id in the configuration, or the portal does not have the call): the portals are as the rules of the proxy say.
    #[default]
    Open,
    /// The call is made and not answered yet: a call to a closed portal interface waits for the answer.
    Pending,
    /// The portal knows the app by its id.
    Registered,
    /// The portal refused the id: the app has no identity (the portal would call it `''`, the same name for every such app).
    Refused,
}

/// Errors that mean the portal does not have the call (a portal older than 1.20, or none): the identity then comes from the scope, as before.
const NO_REGISTER_ERRORS: [&str; 5] = [
    "org.freedesktop.DBus.Error.UnknownMethod",
    "org.freedesktop.DBus.Error.UnknownInterface",
    "org.freedesktop.DBus.Error.UnknownObject",
    "org.freedesktop.DBus.Error.ServiceUnknown",
    "org.freedesktop.DBus.Error.NameHasNoOwner",
];

const FLAG_NO_REPLY: u8 = 0x1;
const NAME_ALLOW_REPLACEMENT: u32 = 1;
const NAME_REPLACE_EXISTING: u32 = 2;
const NAME_DO_NOT_QUEUE: u32 = 4;

/// What the router needs to know about the app.
#[derive(Debug, Clone, Default)]
pub struct Config {
    /// The id the portal is told (`panpak.<id>`); `None` registers nothing.
    pub portal_id: Option<String>,
    /// The alias on the host bus for a media player name, if the app may have one.
    pub mpris_alias: Option<String>,
    /// Serve `OpenURI` here (hand it to the opener).
    pub open_uri: bool,
    /// Serve `FileChooser` here and answer its `version` property with this number (hand the dialog to the actor); `None` leaves the interface to the host,
    /// where the rules refuse it.
    pub file_chooser: Option<u32>,
    /// Portal interfaces whose `Properties.Get`/`GetAll` the router forwards to the host only when the app has identity: the interfaces of lists 1 and 2
    /// of §9.5 that need it (`Print`, `ScreenCast`, and, with the manifest permission, `Notification` and `Camera`). `Settings` and `Inhibit` are open without identity
    /// and are not listed here; `OpenURI` and `FileChooser` are answered by the router itself. The set keeps the router's view of what is open in step with
    /// the `--call` rules of the proxy (`rules::proxy_args`).
    pub portal_open: std::collections::BTreeSet<String>,
}

/// `org.mpris.MediaPlayer2.panpak.<id>` with dots and dashes of the id turned into `_`; `panpak_<digits>.<id>` for an owner that is not the first (as `Space::desktop_id`: no id
/// of another app gives it).
pub fn mpris_alias(space: &crate::space::Space) -> String {
    let id = space.id().replace(['.', '-'], "_");
    match space.tag() {
        None => format!("{MPRIS_PREFIX}panpak.{id}"),
        Some(t) => format!("{MPRIS_PREFIX}panpak_{t}.{id}"),
    }
}

/// A message with the descriptors that belong to it.
#[derive(Debug)]
pub struct Msg<F> {
    pub raw: Vec<u8>,
    pub fds: Vec<F>,
}

/// What to do after an event.
#[derive(Debug)]
pub enum Out<F> {
    /// Send to the app on this connection.
    App(ClientId, Msg<F>),
    /// Send to the host, on the connection behind this one.
    Up(ClientId, Msg<F>),
    /// Hand an address to the opener; answer with `open_done(token, ...)`.
    Open {
        client: ClientId,
        token: u64,
        uri: String,
    },
    /// Hand the call of a file dialog (the message as the app sent it) to the actor; answer with `choose_done(token, ...)` when the user has chosen.
    Choose {
        client: ClientId,
        token: u64,
        call: Vec<u8>,
    },
    /// Hand the key of a drag to the actor, which retrieves its files on the host and shares them with the app; answer with `choose_done(token, ...)`.
    Retrieve {
        client: ClientId,
        token: u64,
        key: String,
    },
    /// End this connection (the app sent something that is not D-Bus, or too much).
    Close(ClientId, String),
    /// A line for the log.
    Log(String),
}

fn app<F>(c: ClientId, raw: Vec<u8>) -> Out<F> {
    Out::App(
        c,
        Msg {
            raw,
            fds: Vec::new(),
        },
    )
}
fn up<F>(c: ClientId, raw: Vec<u8>) -> Out<F> {
    Out::Up(
        c,
        Msg {
            raw,
            fds: Vec::new(),
        },
    )
}

#[derive(Debug, Clone, PartialEq)]
struct Rule {
    kind: Option<u8>,
    sender: Option<String>,
    interface: Option<String>,
    member: Option<String>,
    path: Option<String>,
    path_namespace: Option<String>,
    destination: Option<String>,
    args: Vec<(usize, String, ArgKind)>,
    /// A key this router does not know: the rule never matches here (the host still gets it).
    unknown: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ArgKind {
    Exact,
    Namespace,
    Path,
}

fn parse_rule(s: &str) -> Option<Rule> {
    if s.len() > MAX_RULE_LEN {
        return None;
    }
    let mut r = Rule {
        kind: None,
        sender: None,
        interface: None,
        member: None,
        path: None,
        path_namespace: None,
        destination: None,
        args: Vec::new(),
        unknown: false,
    };
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let ks = i;
        while i < b.len() && b[i] != b'=' && b[i] != b',' {
            i += 1;
        }
        if i >= b.len() || b[i] != b'=' {
            return None;
        }
        let key = &s[ks..i];
        i += 1;
        let mut val = String::new();
        // A value is plain text up to a comma, or quoted with ' in which \' is a quote (the format of the daemon's rules).
        let mut quoted = false;
        while i < b.len() {
            let c = b[i];
            if c == b'\'' {
                quoted = !quoted;
            } else if c == b'\\' && quoted && i + 1 < b.len() && b[i + 1] == b'\'' {
                val.push('\'');
                i += 1;
            } else if c == b',' && !quoted {
                break;
            } else {
                val.push(c as char);
            }
            i += 1;
        }
        if quoted {
            return None;
        }
        i += 1; // the comma
        match key {
            "type" => {
                r.kind = match val.as_str() {
                    "signal" => Some(SIGNAL),
                    "method_call" => Some(CALL),
                    "method_return" => Some(RETURN),
                    "error" => Some(ERROR),
                    _ => return None,
                }
            }
            "sender" => r.sender = Some(val),
            "interface" => r.interface = Some(val),
            "member" => r.member = Some(val),
            "path" => r.path = Some(val),
            "path_namespace" => r.path_namespace = Some(val),
            "destination" => r.destination = Some(val),
            "eavesdrop" => {}
            k if k.starts_with("arg") => {
                let rest = &k[3..];
                let (digits, kind) = if let Some(d) = rest.strip_suffix("namespace") {
                    (d, ArgKind::Namespace)
                } else if let Some(d) = rest.strip_suffix("path") {
                    (d, ArgKind::Path)
                } else {
                    (rest, ArgKind::Exact)
                };
                match digits.parse::<usize>() {
                    Ok(n) if n < 64 => r.args.push((n, val, kind)),
                    _ => r.unknown = true,
                }
            }
            _ => r.unknown = true,
        }
    }
    Some(r)
}

/// The answer of [`Router::input_context_call`].
enum ContextCall {
    /// Not a call to an input context, or one of the app itself: the ordinary way.
    Pass,
    /// Refused, and the app has its answer.
    Refused,
    /// A context of this connection: the call goes up as this, addressed to the portal that made the context.
    To(Vec<u8>),
}

/// The answer of [`Router::identity_gate`].
enum Gate {
    Pass,
    Hold,
    Deny,
}

/// The answer of [`Router::portal_prop_decide`] for a `Properties` call on the portal object (rule *Properties*, §9.5).
enum PropDecide {
    /// The router answers the call itself (the `version` of `OpenURI` or `FileChooser`); it never reaches the host.
    Answer(Vec<u8>),
    /// The interface is open to this app: pass the call to the host, which answers it.
    Forward,
    /// The interface needs the identity and the answer to `Register` has not arrived: wait.
    Hold,
    /// Refuse with `NotAllowed` and do not pass it on.
    Refuse,
}

const NOT_ALLOWED_TEXT: &str = "this app has no identity for the portals";

#[derive(Debug)]
struct Owner {
    client: ClientId,
    flags: u32,
}

#[derive(Debug, Default)]
struct Client {
    unique: Option<String>,
    hello: Option<u32>,
    rules: Vec<Rule>,
    names: HashSet<String>,
    serial: u32,
    /// Serials of calls the router made itself on behalf of this connection: their replies are not passed to the app.
    swallow: HashSet<u32>,
    /// The call that asks who owns the portal's name, and the answer: answers from the router carry the owner's unique name, as the portal's do (toolkits
    /// subscribe to the portal's signals by its name, which they resolve to the owner).
    owner_query: Option<u32>,
    portal_owner: Option<String>,
    opens: usize,
    /// A file dialog of this connection is open.
    choosing: bool,
    /// A second dialog asked while one is open waits here (the handle already given to the app, and the call as it came): one only, the next is answered "cancelled".
    queued: Option<(String, Vec<u8>)>,
    /// Serials of the messages sent to the host side. The proxy of Debian 12 and Ubuntu 24.04 (xdg-dbus-proxy 0.1.5) closes a connection whose serials
    /// do not grow, and the router's own messages are mixed with the app's, so every message that goes up gets the next number and the replies are
    /// given back the number the sender used (`calls`: the new number to the old one, for the calls that expect a reply).
    up_serial: u32,
    calls: std::collections::BTreeMap<u32, u32>,
    /// The call of `Register` and the answer to it.
    register: Option<u32>,
    /// The number the call of `Register` has on its way to the host. Its answer is recognised by this number, before the numbers of the app are put back:
    /// no call of the app and no other call of the router can pass for it, and it does not depend on the table of `calls`.
    register_up: Option<u32>,
    identity: Identity,
    /// The input contexts this connection made, with the unique name of the portal that made each: the only paths of the input method portals it
    /// may call, and only there.
    contexts: HashMap<String, String>,
    /// Calls that wait for the answer that gives the app something of its own: by the number of the app until the call goes to the host (`making_app`), then by the number it
    /// went up with (`making`), so that no other answer can pass for theirs.
    making_app: std::collections::BTreeMap<u32, Making>,
    making: std::collections::BTreeMap<u32, Making>,
}

/// What a call makes for the app, which its answer names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Making {
    IbusContext,
    FcitxContext,
    Notification,
}

impl Making {
    fn of(m: &Message) -> Option<Making> {
        match (m.member.as_deref()?, m.interface.as_deref()) {
            ("CreateInputContext", Some(IBUS_PORTAL_IFACE)) => Some(Making::IbusContext),
            ("CreateInputContext", Some(FCITX_IM_IFACE)) => Some(Making::FcitxContext),
            ("Notify", None | Some(NOTIFY_IFACE)) => Some(Making::Notification),
            _ => None,
        }
    }
}

/// The notifications of this app, of all its copies: the numbers that the service gave it, and the unique name of the service that gave them.
#[derive(Debug, Default)]
struct Notes {
    owner: String,
    ids: VecDeque<u32>,
}

/// The key of a transfer of the document portal: from xdg-desktop-portal 1.22.1, 16 random bytes in base64 with `_` for `+` and `/`; before, a
/// number in decimal digits. Both are short words of letters, digits and `_`.
pub fn key_shape_ok(k: &str) -> bool {
    !k.is_empty() && k.len() <= 64 && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A path where the input method portals keep their input contexts.
fn context_path(p: &str) -> bool {
    p.starts_with(IBUS_CONTEXTS)
        || p.strip_prefix(FCITX_CONTEXTS)
            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// The most calls waiting for a reply whose numbers are remembered for a connection.
const MAX_CALLS: usize = 4096;

impl Client {
    fn next_serial(&mut self) -> u32 {
        // Serials of the router's own messages start high, so that they do not meet the app's.
        self.serial = self.serial.wrapping_add(1).max(ROUTER_SERIAL_BASE);
        self.serial
    }
}

pub struct Router<F> {
    cfg: Config,
    lim: Limits,
    clients: HashMap<ClientId, Client>,
    by_unique: HashMap<String, ClientId>,
    names: HashMap<String, VecDeque<Owner>>,
    opens: HashMap<u64, (ClientId, u32, String)>,
    /// File dialogs waiting for the user: the connection, and the handle the app was given.
    /// With the addresses that came so far (`PART`).
    choosers: HashMap<u64, (ClientId, String, Vec<String>)>,
    /// `RetrieveFiles` calls waiting for the actor: the connection, the call to answer, and the paths of the parts that came.
    retrievals: HashMap<u64, (ClientId, Message, Vec<Value>)>,
    /// Calls to a closed portal interface that wait for the answer to `Register`.
    held: HashMap<ClientId, Vec<Msg<F>>>,
    notes: Notes,
    next_client: ClientId,
    next_token: u64,
    _f: std::marker::PhantomData<F>,
}

/// The number of the call that `msg` answers, as the call had it on its way to the host.
fn answers<F>(msg: &Msg<F>) -> Option<u32> {
    if !matches!(msg.raw.get(1), Some(&RETURN) | Some(&ERROR)) || msg.raw.first() != Some(&b'l') {
        return None;
    }
    let at = reply_serial_offset(&msg.raw)?;
    Some(u32::from_le_bytes(
        msg.raw.get(at..at + 4)?.try_into().ok()?,
    ))
}

fn new_message(kind: u8, serial: u32) -> Message {
    Message {
        kind,
        serial,
        ..Default::default()
    }
}

impl<F> Router<F> {
    pub fn new(cfg: Config) -> Router<F> {
        let lim = Limits {
            max_message: MAX_MESSAGE,
            max_header_fields: 4096,
            ..Limits::default()
        };
        Router {
            cfg,
            lim,
            clients: HashMap::new(),
            by_unique: HashMap::new(),
            names: HashMap::new(),
            opens: HashMap::new(),
            choosers: HashMap::new(),
            retrievals: HashMap::new(),
            held: HashMap::new(),
            notes: Notes::default(),
            next_client: 1,
            next_token: 1,
            _f: std::marker::PhantomData,
        }
    }

    pub fn new_client(&mut self) -> ClientId {
        let id = self.next_client;
        self.next_client = self.next_client.wrapping_add(1).max(1);
        // With an identity to register the connection is pending from the start: a call sent before the answer to `Hello` (clients may pipeline) waits too.
        let identity = if self.cfg.portal_id.is_some() {
            Identity::Pending
        } else {
            Identity::Open
        };
        self.clients.insert(
            id,
            Client {
                identity,
                ..Client::default()
            },
        );
        id
    }

    /// Names that are owned here now (for the tests and the log).
    pub fn local_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.names.keys().cloned().collect();
        v.sort();
        v
    }

    pub fn client_count(&self) -> usize {
        self.clients.len()
    }

    pub fn unique_of(&self, c: ClientId) -> Option<&str> {
        self.clients.get(&c)?.unique.as_deref()
    }

    // ---- building messages ---------------------------------------------------------------------------------------------

    fn reply_msg(
        &mut self,
        to: ClientId,
        call: &Message,
        sig: &str,
        body: Vec<Value>,
    ) -> Option<Vec<u8>> {
        let cl = self.clients.get_mut(&to)?;
        let mut m = new_message(RETURN, cl.next_serial());
        m.reply_serial = Some(call.serial);
        m.destination = cl.unique.clone();
        m.sender = Some(
            call.destination
                .clone()
                .filter(|d| !d.starts_with(':'))
                .unwrap_or_else(|| BUS.to_string()),
        );
        m.signature = sig.to_string();
        m.body = body;
        encode_message(&m).ok()
    }

    fn error_msg(
        &mut self,
        to: ClientId,
        call: &Message,
        name: &str,
        text: &str,
    ) -> Option<Vec<u8>> {
        if call.flags & FLAG_NO_REPLY != 0 {
            return None;
        }
        let cl = self.clients.get_mut(&to)?;
        let mut m = new_message(ERROR, cl.next_serial());
        m.error_name = Some(name.to_string());
        m.reply_serial = Some(call.serial);
        m.destination = cl.unique.clone();
        m.sender = Some(BUS.to_string());
        m.signature = "s".into();
        m.body = vec![Value::str(text)];
        encode_message(&m).ok()
    }

    fn bus_signal(
        &mut self,
        to: Option<ClientId>,
        member: &str,
        sig: &str,
        body: Vec<Value>,
    ) -> Option<Vec<u8>> {
        let mut m = new_message(SIGNAL, 1);
        m.path = Some(BUS_PATH.into());
        m.interface = Some(BUS.into());
        m.member = Some(member.into());
        m.sender = Some(BUS.into());
        m.signature = sig.into();
        m.body = body;
        if let Some(c) = to {
            let cl = self.clients.get_mut(&c)?;
            m.serial = cl.next_serial();
            m.destination = cl.unique.clone();
        }
        encode_message(&m).ok()
    }

    /// A message of the router's own to the host, on behalf of a connection; the reply is not passed to the app.
    #[allow(clippy::too_many_arguments)]
    fn own_call(
        &mut self,
        c: ClientId,
        dest: &str,
        path: &str,
        iface: &str,
        member: &str,
        sig: &str,
        body: Vec<Value>,
    ) -> Option<Vec<u8>> {
        let cl = self.clients.get_mut(&c)?;
        let serial = cl.next_serial();
        if cl.swallow.len() >= MAX_SWALLOW {
            cl.swallow.clear();
        }
        cl.swallow.insert(serial);
        let mut m = new_message(CALL, serial);
        m.flags = 0;
        m.destination = Some(dest.into());
        m.path = Some(path.into());
        m.interface = Some(iface.into());
        m.member = Some(member.into());
        m.signature = sig.into();
        m.body = body;
        encode_message(&m).ok()
    }

    // ---- delivery --------------------------------------------------------------------------------------------------------

    /// The message with `sender` set, for a connection of the app. `None` if the message cannot be rewritten (big endian).
    fn restamp(h: &Head, raw: &[u8], sender: &str) -> Option<Vec<u8>> {
        if h.big {
            return None;
        }
        let mut m = h.msg.clone();
        m.sender = Some(sender.to_string());
        encode_with_body(&m, &raw[h.body_start..h.body_start + h.body_len]).ok()
    }

    fn rule_matches(&self, rule: &Rule, h: &Head, raw: &[u8], sender: &str) -> bool {
        let m = &h.msg;
        if rule.unknown {
            return false;
        }
        if rule.kind.is_some_and(|k| k != m.kind) {
            return false;
        }
        if let Some(s) = &rule.sender {
            let resolved = self
                .names
                .get(s)
                .and_then(|q| q.front())
                .and_then(|o| self.clients.get(&o.client))
                .and_then(|c| c.unique.as_deref());
            if s != sender && resolved != Some(sender) {
                return false;
            }
        }
        if rule
            .interface
            .as_deref()
            .is_some_and(|i| m.interface.as_deref() != Some(i))
            || rule
                .member
                .as_deref()
                .is_some_and(|x| m.member.as_deref() != Some(x))
        {
            return false;
        }
        if rule
            .path
            .as_deref()
            .is_some_and(|p| m.path.as_deref() != Some(p))
        {
            return false;
        }
        if let Some(ns) = &rule.path_namespace {
            let p = m.path.as_deref().unwrap_or("");
            if !(p == ns || (ns != "/" && p.starts_with(&format!("{ns}/"))) || ns == "/") {
                return false;
            }
        }
        if rule
            .destination
            .as_deref()
            .is_some_and(|d| m.destination.as_deref() != Some(d))
        {
            return false;
        }
        if !rule.args.is_empty() {
            let Ok(full) = parse_message(raw, m.unix_fds as usize, &self.lim) else {
                return false;
            };
            for (n, want, kind) in &rule.args {
                let Some(Value::Str(s)) = full.body.get(*n) else {
                    return false;
                };
                let ok = match kind {
                    ArgKind::Exact => s == want,
                    ArgKind::Namespace => {
                        s == want
                            || s.strip_prefix(want.as_str())
                                .is_some_and(|r| r.starts_with('.'))
                    }
                    ArgKind::Path => {
                        s == want
                            || (s.ends_with('/') && want.starts_with(s.as_str()))
                            || (want.ends_with('/') && s.starts_with(want.as_str()))
                    }
                };
                if !ok {
                    return false;
                }
            }
        }
        true
    }

    fn deliver_local(
        &mut self,
        from: ClientId,
        to: ClientId,
        h: &Head,
        msg: Msg<F>,
        outs: &mut Vec<Out<F>>,
    ) {
        let Some(sender) = self.clients.get(&from).and_then(|c| c.unique.clone()) else {
            outs.push(Out::Log(
                "a message from a connection that has not said Hello".into(),
            ));
            return;
        };
        match Self::restamp(h, &msg.raw, &sender) {
            Some(raw) => outs.push(Out::App(to, Msg { raw, fds: msg.fds })),
            None => outs.push(Out::Close(
                from,
                "big endian messages are not delivered between connections".into(),
            )),
        }
    }

    // ---- names -------------------------------------------------------------------------------------------------------------

    fn name_changed(&mut self, name: &str, old: &str, new: &str, outs: &mut Vec<Out<F>>) {
        let Some(raw) = self.bus_signal(
            None,
            "NameOwnerChanged",
            "sss",
            vec![Value::str(name), Value::str(old), Value::str(new)],
        ) else {
            return;
        };
        let Ok(h) = parse_head(&raw, 0, &self.lim) else {
            return;
        };
        let ids: Vec<ClientId> = self.clients.keys().copied().collect();
        for id in ids {
            let hit = self
                .clients
                .get(&id)
                .is_some_and(|c| c.rules.iter().any(|r| self.rule_matches(r, &h, &raw, BUS)));
            if hit {
                outs.push(app(id, raw.clone()));
            }
        }
    }

    fn acquired(&mut self, c: ClientId, name: &str, outs: &mut Vec<Out<F>>) {
        if let Some(raw) = self.bus_signal(Some(c), "NameAcquired", "s", vec![Value::str(name)]) {
            outs.push(app(c, raw));
        }
    }

    fn lost(&mut self, c: ClientId, name: &str, outs: &mut Vec<Out<F>>) {
        if let Some(raw) = self.bus_signal(Some(c), "NameLost", "s", vec![Value::str(name)]) {
            outs.push(app(c, raw));
        }
    }

    fn unique(&self, c: ClientId) -> String {
        self.clients
            .get(&c)
            .and_then(|x| x.unique.clone())
            .unwrap_or_default()
    }

    /// `RequestName`: the reply code.
    fn request_name(&mut self, c: ClientId, name: &str, flags: u32, outs: &mut Vec<Out<F>>) -> u32 {
        let me = self.unique(c);
        let mut replaced: Option<ClientId> = None;
        let q = self.names.entry(name.to_string()).or_default();
        let code = if q.iter().any(|o| o.client == c) {
            4 // already owner, or already in the queue
        } else if q.is_empty() {
            q.push_back(Owner { client: c, flags });
            1
        } else if flags & NAME_REPLACE_EXISTING != 0
            && q.front()
                .is_some_and(|o| o.flags & NAME_ALLOW_REPLACEMENT != 0)
        {
            let old = q.pop_front().expect("checked above");
            replaced = Some(old.client);
            let keep = old.flags & NAME_DO_NOT_QUEUE == 0;
            q.push_front(Owner { client: c, flags });
            if keep {
                q.insert(1, old);
            }
            1
        } else if flags & NAME_DO_NOT_QUEUE != 0 {
            3
        } else {
            q.push_back(Owner { client: c, flags });
            2
        };
        if code == 1 || code == 2 {
            if let Some(cl) = self.clients.get_mut(&c) {
                cl.names.insert(name.to_string());
            }
        }
        if let Some(old) = replaced {
            let still = self
                .names
                .get(name)
                .is_some_and(|q| q.iter().any(|o| o.client == old));
            if !still {
                if let Some(cl) = self.clients.get_mut(&old) {
                    cl.names.remove(name);
                }
            }
            self.lost(old, name, outs);
        }
        if code == 1 {
            let old_unique = replaced.map(|p| self.unique(p)).unwrap_or_default();
            self.acquired(c, name, outs);
            self.name_changed(name, &old_unique, &me, outs);
        }
        code
    }

    fn release_name(&mut self, c: ClientId, name: &str, outs: &mut Vec<Out<F>>) -> u32 {
        let Some(q) = self.names.get_mut(name) else {
            return 2;
        };
        let Some(pos) = q.iter().position(|o| o.client == c) else {
            return 3;
        };
        let was_owner = pos == 0;
        q.remove(pos);
        if let Some(cl) = self.clients.get_mut(&c) {
            cl.names.remove(name);
        }
        let me = self.unique(c);
        if was_owner {
            let next = self
                .names
                .get(name)
                .and_then(|q| q.front())
                .map(|o| o.client);
            self.lost(c, name, outs);
            match next {
                Some(n) => {
                    let nu = self.unique(n);
                    self.acquired(n, name, outs);
                    self.name_changed(name, &me, &nu, outs);
                }
                None => {
                    self.names.remove(name);
                    self.name_changed(name, &me, "", outs);
                }
            }
        }
        1
    }

    fn owner_unique(&self, name: &str) -> Option<String> {
        let o = self.names.get(name)?.front()?;
        self.clients.get(&o.client)?.unique.clone()
    }

    // ---- events ----------------------------------------------------------------------------------------------------------

    /// A connection of the app ended (or the router dropped it): release its names.
    pub fn client_gone(&mut self, c: ClientId) -> Vec<Out<F>> {
        let mut outs = Vec::new();
        let Some(cl) = self.clients.get(&c) else {
            return outs;
        };
        let names: Vec<String> = cl.names.iter().cloned().collect();
        for n in names {
            self.release_name(c, &n, &mut outs);
        }
        if let Some(cl) = self.clients.remove(&c) {
            if let Some(u) = cl.unique {
                self.by_unique.remove(&u);
            }
        }
        self.opens.retain(|_, (id, _, _)| *id != c);
        self.retrievals.retain(|_, (id, _, _)| *id != c);
        self.choosers.retain(|_, (id, _, _)| *id != c);
        self.held.remove(&c);
        outs
    }

    /// A message from the host for this connection (through the proxy).
    pub fn from_up(&mut self, c: ClientId, msg: Msg<F>) -> Vec<Out<F>> {
        if let Some(outs) = self.register_answer(c, &msg) {
            return self.number_up(outs);
        }
        let made = self.made(c, &msg);
        let msg = self.give_back_serial(c, msg);
        let mut outs = self.handle_up(c, msg);
        outs.extend(made.map(Out::Log));
        self.number_up(outs)
    }

    /// If `msg` answers a call that made something for the app (by the number the call went up with), what it made is kept. A line for the log when it is not.
    fn made(&mut self, c: ClientId, msg: &Msg<F>) -> Option<String> {
        let now = answers(msg)?;
        let making = self.clients.get_mut(&c)?.making.remove(&now)?;
        let full = parse_message(&msg.raw, msg.fds.len(), &self.lim).ok()?;
        match making {
            Making::Notification => {
                self.notification_made(full);
                None
            }
            _ if full.kind != RETURN => None,
            _ => self.context_made(c, making, full),
        }
    }

    /// The path of the answer becomes one of the connection's input contexts, when it is where that portal keeps them.
    fn context_made(&mut self, c: ClientId, making: Making, full: Message) -> Option<String> {
        let (Some(Value::Path(p)), Some(owner)) = (full.body.first(), full.sender.clone()) else {
            return Some("an answer to CreateInputContext without a path or a sender".into());
        };
        let fits = if making == Making::IbusContext {
            p.starts_with(IBUS_CONTEXTS)
        } else {
            p.strip_prefix(FCITX_CONTEXTS)
                .is_some_and(|r| r.starts_with('/'))
        };
        let cl = self.clients.get_mut(&c)?;
        if !fits || !valid_unique(&owner) || cl.contexts.len() >= MAX_CONTEXTS {
            return Some(format!(
                "the input context {p} is not kept: not where the portal keeps them, or too many"
            ));
        }
        cl.contexts.insert(p.clone(), owner);
        None
    }

    /// The number of the answer is one of the app's notifications. Another owner of the service, or the error that says that the owner is gone: the numbers of before are of
    /// nobody.
    fn notification_made(&mut self, full: Message) -> Option<()> {
        if full.kind == ERROR {
            if OWNER_GONE.contains(&full.error_name.as_deref()?) {
                self.notes = Notes::default();
            }
            return None;
        }
        let owner = full.sender.filter(|s| valid_unique(s))?;
        // 0 is no number of a notification: a new one asks with it.
        let [Value::U32(id @ 1..)] = full.body[..] else {
            return None;
        };
        if self.notes.owner != owner {
            self.notes = Notes {
                owner,
                ids: VecDeque::new(),
            };
        }
        let ids = &mut self.notes.ids;
        ids.retain(|i| *i != id);
        ids.push_back(id);
        if ids.len() > MAX_NOTES {
            ids.pop_front();
        }
        None
    }

    /// The answer to the router's own `Register`, if `msg` is it (by the number the call went up with): what the portal said decides the identity of the
    /// connection, and the calls that waited are decided. The message is not for the app.
    fn register_answer(&mut self, c: ClientId, msg: &Msg<F>) -> Option<Vec<Out<F>>> {
        let now = answers(msg)?;
        if self.clients.get(&c)?.register_up != Some(now) {
            return None;
        }
        let h = parse_head(&msg.raw, msg.fds.len(), &self.lim).ok()?;
        let cl = self.clients.get_mut(&c)?;
        cl.register_up = None;
        cl.calls.remove(&now);
        if let Some(own) = cl.register.take() {
            cl.swallow.remove(&own);
        }
        let error = (h.msg.kind == ERROR).then(|| h.msg.error_name.clone().unwrap_or_default());
        let mut outs = Vec::new();
        cl.identity = match &error {
            None => Identity::Registered,
            Some(e) if NO_REGISTER_ERRORS.contains(&e.as_str()) => Identity::Open,
            Some(_) => Identity::Refused,
        };
        if let Some(e) = &error {
            outs.push(Out::Log(format!("a call of the router failed: {e}")));
            if cl.identity == Identity::Refused {
                outs.push(Out::Log(format!("the portal did not accept the identity of the app ({e}): only Settings, Inhibit, OpenURI and the file chooser stay open")));
            }
        }
        // The calls that waited are decided now.
        for held in self.held.remove(&c).unwrap_or_default() {
            outs.extend(self.handle_app(c, held));
        }
        Some(outs)
    }

    /// A reply from the host side carries the number this router gave to the call: put the number of the sender back.
    fn give_back_serial(&mut self, c: ClientId, mut msg: Msg<F>) -> Msg<F> {
        if !matches!(msg.raw.get(1), Some(&RETURN) | Some(&ERROR)) || msg.raw.first() != Some(&b'l')
        {
            return msg;
        }
        let (Some(cl), Some(at)) = (self.clients.get_mut(&c), reply_serial_offset(&msg.raw)) else {
            return msg;
        };
        let Some(bytes) = msg.raw.get(at..at + 4) else {
            return msg;
        };
        let now = u32::from_le_bytes(bytes.try_into().unwrap());
        if let Some(old) = cl.calls.remove(&now) {
            msg.raw[at..at + 4].copy_from_slice(&old.to_le_bytes());
        }
        msg
    }

    /// Give the messages that go to the host side their numbers, in the order they go.
    fn number_up(&mut self, mut outs: Vec<Out<F>>) -> Vec<Out<F>> {
        let lim = &self.lim;
        for o in outs.iter_mut() {
            let Out::Up(c, m) = o else { continue };
            let Some(cl) = self.clients.get_mut(c) else {
                continue;
            };
            if m.raw.len() < 16 || m.raw[0] != b'l' {
                continue;
            }
            let old = u32::from_le_bytes(m.raw[8..12].try_into().unwrap());
            cl.up_serial = cl.up_serial.wrapping_add(1).max(1);
            let new = cl.up_serial;
            m.raw[8..12].copy_from_slice(&new.to_le_bytes());
            if m.raw[1] == CALL && cl.register == Some(old) && cl.register_up.is_none() {
                cl.register_up = Some(new);
            }
            // A call that makes something gets its answer known by the new number; another call of the app with the same number is not it.
            if let (CALL, Some(making)) = (m.raw[1], cl.making_app.get(&old).copied()) {
                let head = parse_head(&m.raw, m.fds.len(), lim);
                if head.is_ok_and(|h| Making::of(&h.msg) == Some(making)) {
                    cl.making_app.remove(&old);
                    cl.making.insert(new, making);
                    if cl.making.len() > MAX_MAKING {
                        cl.making.pop_first();
                    }
                }
            }
            if m.raw[1] == CALL && m.raw[2] & 1 == 0 {
                cl.calls.insert(new, old);
                if cl.calls.len() > MAX_CALLS {
                    cl.calls.pop_first();
                }
            }
        }
        outs
    }

    fn handle_up(&mut self, c: ClientId, msg: Msg<F>) -> Vec<Out<F>> {
        let mut outs = Vec::new();
        let h = match parse_head(&msg.raw, msg.fds.len(), &self.lim) {
            Ok(h) => h,
            Err(e) => {
                outs.push(Out::Close(
                    c,
                    format!("bad message from the host side: {e:#}"),
                ));
                return outs;
            }
        };
        let m = &h.msg;
        let mut first_reply = false;
        {
            let Some(cl) = self.clients.get_mut(&c) else {
                return outs;
            };
            if let (RETURN | ERROR, Some(rs)) = (m.kind, m.reply_serial) {
                if cl.owner_query == Some(rs) {
                    cl.owner_query = None;
                    if m.kind == RETURN {
                        if let Ok(full) = parse_message(&msg.raw, 0, &self.lim) {
                            if let Some(Value::Str(o)) = full.body.first() {
                                if valid_unique(o) {
                                    cl.portal_owner = Some(o.clone());
                                }
                            }
                        }
                    }
                }
                if cl.swallow.remove(&rs) {
                    if m.kind == ERROR {
                        outs.push(Out::Log(format!(
                            "a call of the router failed: {}",
                            m.error_name.as_deref().unwrap_or("?")
                        )));
                    }
                    return outs;
                }
                first_reply = cl.unique.is_none() && cl.hello == Some(rs) && m.kind == RETURN;
            }
        }
        if first_reply {
            if let Ok(full) = parse_message(&msg.raw, 0, &self.lim) {
                if let Some(Value::Str(u)) = full.body.first() {
                    if !valid_unique(u) || self.by_unique.contains_key(u) {
                        outs.push(Out::Close(
                            c,
                            "the host gave this connection a name that cannot be one".into(),
                        ));
                        return outs;
                    }
                    if let Some(cl) = self.clients.get_mut(&c) {
                        cl.unique = Some(u.clone());
                    }
                    self.by_unique.insert(u.clone(), c);
                    // The identity first, so that the portal knows the connection before the app's first call: the reply to Hello goes to the
                    // app after the call is on its way to the host (the order of `outs`).
                    if let Some(id) = self.cfg.portal_id.clone() {
                        let body = vec![Value::str(&id), Value::Array("{sv}".into(), Vec::new())];
                        if let Some(raw) = self.own_call(
                            c,
                            PORTAL,
                            PORTAL_PATH,
                            REGISTRY_IFACE,
                            "Register",
                            "sa{sv}",
                            body,
                        ) {
                            if let (Some(cl), Ok(rh)) =
                                (self.clients.get_mut(&c), parse_head(&raw, 0, &self.lim))
                            {
                                cl.register = Some(rh.msg.serial);
                            }
                            outs.push(up(c, raw));
                        } else {
                            // The call cannot be made: no identity, and the calls that wait are refused.
                            if let Some(cl) = self.clients.get_mut(&c) {
                                cl.identity = Identity::Refused;
                            }
                            for held in self.held.remove(&c).unwrap_or_default() {
                                outs.extend(self.handle_app(c, held));
                            }
                        }
                    }
                    if self.cfg.open_uri {
                        if let Some(raw) = self.own_call(
                            c,
                            BUS,
                            BUS_PATH,
                            BUS,
                            "GetNameOwner",
                            "s",
                            vec![Value::str(PORTAL)],
                        ) {
                            if let (Some(cl), Ok(h)) =
                                (self.clients.get_mut(&c), parse_head(&raw, 0, &self.lim))
                            {
                                cl.owner_query = Some(h.msg.serial);
                            }
                            outs.push(up(c, raw));
                        }
                    }
                }
            }
        }
        outs.push(Out::App(c, msg));
        outs
    }

    /// A message from the app on this connection.
    pub fn from_app(&mut self, c: ClientId, msg: Msg<F>) -> Vec<Out<F>> {
        let outs = self.handle_app(c, msg);
        self.number_up(outs)
    }

    fn handle_app(&mut self, c: ClientId, mut msg: Msg<F>) -> Vec<Out<F>> {
        let mut outs = Vec::new();
        if !self.clients.contains_key(&c) {
            return outs;
        }
        let h = match parse_head(&msg.raw, msg.fds.len(), &self.lim) {
            Ok(h) => h,
            Err(e) => {
                outs.push(Out::Close(c, format!("bad message from the app: {e:#}")));
                return outs;
            }
        };
        if h.big {
            outs.push(Out::Close(
                c,
                "big endian messages are not supported".into(),
            ));
            return outs;
        }
        // The router numbers its own messages from this value up. A message of the app with such a number could be taken for the answer to one of the
        // router's calls (the identity): no app counts that far.
        if h.msg.serial >= ROUTER_SERIAL_BASE {
            outs.push(Out::Close(
                c,
                "a message with a number in the range of the router".into(),
            ));
            return outs;
        }
        let m = h.msg.clone();
        let dest = m.destination.clone();
        match m.kind {
            CALL => {
                let iface = m.interface.clone().unwrap_or_default();
                if iface == REGISTRY_IFACE {
                    if let Some(raw) = self.error_msg(
                        c,
                        &m,
                        "org.freedesktop.DBus.Error.AccessDenied",
                        "the identity is registered by the runtime, not by the app",
                    ) {
                        outs.push(app(c, raw));
                    }
                    outs.push(Out::Log("the app called the host registry: refused".into()));
                    return outs;
                }
                // A call to the `Properties` of the portal object (named, or with no interface field and the member `Get`, `GetAll` or `Set`): the router
                // decides it by the interface in the body (rule *Properties*, §9.5), the proxy cannot. Every other `Properties` call goes its ordinary way.
                let prop_on_portal = self.is_portal(c, dest.as_deref())
                    && m.path.as_deref() == Some(PORTAL_PATH)
                    && (iface == PROPERTIES_IFACE
                        || (iface.is_empty()
                            && matches!(m.member.as_deref(), Some("Get" | "GetAll" | "Set"))));
                // The order of the calls of one connection is kept: while an earlier call waits, the ones after it wait behind it.
                let behind = self
                    .clients
                    .get(&c)
                    .is_some_and(|x| x.identity == Identity::Pending)
                    && self.held.get(&c).is_some_and(|q| !q.is_empty());
                let gate = if behind {
                    Gate::Hold
                } else if prop_on_portal {
                    match self.portal_prop_decide(c, &m, &msg) {
                        PropDecide::Answer(raw) => {
                            outs.push(app(c, raw));
                            return outs;
                        }
                        PropDecide::Forward => Gate::Pass,
                        PropDecide::Hold => Gate::Hold,
                        PropDecide::Refuse => Gate::Deny,
                    }
                } else {
                    self.identity_gate(c, dest.as_deref(), &iface)
                };
                match gate {
                    Gate::Pass => {}
                    Gate::Hold => {
                        let q = self.held.entry(c).or_default();
                        if q.len() < MAX_HELD
                            && msg.fds.is_empty()
                            && q.iter().map(|x| x.raw.len()).sum::<usize>() + msg.raw.len()
                                <= MAX_HELD_BYTES
                        {
                            q.push(msg);
                        } else {
                            if let Some(raw) = self.error_msg(
                                c,
                                &m,
                                "org.freedesktop.portal.Error.NotAllowed",
                                NOT_ALLOWED_TEXT,
                            ) {
                                outs.push(app(c, raw));
                            }
                            outs.push(Out::Log("a call that waits for the identity was refused: too many, too large, or with descriptors".into()));
                        }
                        return outs;
                    }
                    Gate::Deny => {
                        if let Some(raw) = self.error_msg(
                            c,
                            &m,
                            "org.freedesktop.portal.Error.NotAllowed",
                            NOT_ALLOWED_TEXT,
                        ) {
                            outs.push(app(c, raw));
                        }
                        outs.push(Out::Log(format!(
                            "a call of {iface} refused: the app has no identity for the portal"
                        )));
                        return outs;
                    }
                }
                // What the answer will name is the app's: not for a name or a connection of its own.
                if let Some(making) = Making::of(&m).filter(|_| m.flags & FLAG_NO_REPLY == 0) {
                    let here = self.is_here(dest.as_deref());
                    if let Some(cl) = self.clients.get_mut(&c).filter(|_| !here) {
                        cl.making_app.insert(m.serial, making);
                        if cl.making_app.len() > MAX_MAKING {
                            cl.making_app.pop_first();
                        }
                    }
                }
                match self.input_context_call(c, &h, &msg.raw, &iface, &mut outs) {
                    ContextCall::Pass => {}
                    ContextCall::Refused => return outs,
                    ContextCall::To(raw) => {
                        outs.push(Out::Up(c, Msg { raw, fds: msg.fds }));
                        return outs;
                    }
                }
                if self.not_its_notification(c, &h, &mut msg.raw, &iface, &mut outs) {
                    return outs;
                }
                if iface == OPENURI_IFACE && self.cfg.open_uri {
                    self.open_uri(c, &h, &msg, &mut outs);
                    return outs;
                }
                if iface == crate::filechooser::IFACE && self.cfg.file_chooser.is_some() {
                    self.choose(c, &h, &msg, &mut outs);
                    return outs;
                }
                if self.cfg.file_chooser.is_some()
                    && iface == FILE_TRANSFER_IFACE
                    && matches!(dest.as_deref(), Some(DOCUMENTS | DOCUMENTS_OWNER))
                {
                    self.retrieve(c, &h, &msg, &mut outs);
                    return outs;
                }
                if iface == REQUEST_IFACE && m.member.as_deref() == Some("Close") {
                    if let Some(path) = m.path.as_deref() {
                        if self.close_chooser(c, &m, path, &mut outs) {
                            return outs;
                        }
                    }
                }
                if dest.as_deref() == Some(BUS) {
                    self.bus_call(c, &h, msg, &mut outs);
                    return outs;
                }
            }
            SIGNAL if dest.is_none() => {
                // A broadcast: the matching rules of the connections of this app, then the host (which filters).
                if msg.fds.is_empty() {
                    let sender = self.unique(c);
                    let ids: Vec<ClientId> = self.clients.keys().copied().collect();
                    for id in ids {
                        let hit = self.clients.get(&id).is_some_and(|x| {
                            x.rules
                                .iter()
                                .any(|r| self.rule_matches(r, &h, &msg.raw, &sender))
                        });
                        if hit {
                            if let Some(raw) = Self::restamp(&h, &msg.raw, &sender) {
                                outs.push(app(id, raw));
                            }
                        }
                    }
                }
                outs.push(Out::Up(c, msg));
                return outs;
            }
            _ => {}
        }
        // Calls, replies and errors, and signals with a destination: to a name or a connection of this app, or to the host.
        if let Some(d) = dest {
            let target = if d.starts_with(':') {
                self.by_unique.get(&d).copied()
            } else {
                self.names.get(&d).and_then(|q| q.front()).map(|o| o.client)
            };
            if let Some(t) = target {
                if self.clients.contains_key(&t) {
                    self.deliver_local(c, t, &h, msg, &mut outs);
                    return outs;
                }
            }
            if m.kind == CALL && !d.starts_with(':') && self.names.contains_key(&d) {
                // A name that was owned here a moment ago (the queue is empty or being emptied): not the host's business either.
                if let Some(raw) = self.error_msg(
                    c,
                    &m,
                    "org.freedesktop.DBus.Error.ServiceUnknown",
                    &format!("the name {d} has no owner"),
                ) {
                    outs.push(app(c, raw));
                }
                return outs;
            }
        }
        outs.push(Out::Up(c, msg));
        outs
    }

    // ---- calls to the daemon -------------------------------------------------------------------------------------------

    /// A call to the daemon: answered here, or passed on (then `outs` has the `Up`).
    fn bus_call(&mut self, c: ClientId, h: &Head, msg: Msg<F>, outs: &mut Vec<Out<F>>) {
        let m = &h.msg;
        let member = m.member.as_deref().unwrap_or("");
        let full = match parse_message(&msg.raw, msg.fds.len(), &self.lim) {
            Ok(f) => f,
            Err(e) => {
                outs.push(Out::Close(c, format!("bad call to the bus: {e:#}")));
                return;
            }
        };
        let s = |i: usize| match full.body.get(i) {
            Some(Value::Str(x)) => Some(x.clone()),
            _ => None,
        };
        let u = |i: usize| match full.body.get(i) {
            Some(Value::U32(x)) => Some(*x),
            _ => None,
        };
        match member {
            "Hello" => {
                if let Some(cl) = self.clients.get_mut(&c) {
                    if cl.hello.is_none() {
                        cl.hello = Some(m.serial);
                    }
                }
                outs.push(Out::Up(c, msg));
            }
            "RequestName" => {
                let (Some(name), Some(flags)) = (s(0), u(1)) else {
                    if let Some(raw) = self.error_msg(
                        c,
                        m,
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        "RequestName takes a name and flags",
                    ) {
                        outs.push(app(c, raw));
                    }
                    return;
                };
                let local_count = self.clients.get(&c).map_or(0, |x| x.names.len());
                if name.starts_with(':')
                    || !valid_dotted_name(&name, true)
                    || (local_count >= MAX_NAMES_PER_CLIENT && !self.names.contains_key(&name))
                {
                    if let Some(raw) = self.error_msg(
                        c,
                        m,
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        "not a name this bus can give",
                    ) {
                        outs.push(app(c, raw));
                    }
                    return;
                }
                let code = self.request_name(c, &name, flags, outs);
                if code == 1 && name.starts_with(MPRIS_PREFIX) {
                    if let Some(alias) = self.cfg.mpris_alias.clone() {
                        if name != alias {
                            if let Some(raw) = self.own_call(
                                c,
                                BUS,
                                BUS_PATH,
                                BUS,
                                "RequestName",
                                "su",
                                vec![Value::str(&alias), Value::U32(NAME_DO_NOT_QUEUE)],
                            ) {
                                outs.push(up(c, raw));
                            }
                        }
                    }
                }
                if let Some(raw) = self.reply_msg(c, m, "u", vec![Value::U32(code)]) {
                    outs.push(app(c, raw));
                }
            }
            "ReleaseName" => {
                let Some(name) = s(0) else {
                    return self.bad_args(c, m, outs);
                };
                let code = self.release_name(c, &name, outs);
                if let Some(raw) = self.reply_msg(c, m, "u", vec![Value::U32(code)]) {
                    outs.push(app(c, raw));
                }
            }
            "GetNameOwner" | "NameHasOwner" | "ListQueuedOwners" | "StartServiceByName" => {
                let Some(name) = s(0) else {
                    return self.bad_args(c, m, outs);
                };
                // The document portal, for the files of a drag: there when the runtime serves its `RetrieveFiles` (the proxy hides the real name).
                if name == DOCUMENTS
                    && self.cfg.file_chooser.is_some()
                    && member != "ListQueuedOwners"
                {
                    let (sig, body) = match member {
                        "GetNameOwner" => ("s", vec![Value::str(DOCUMENTS_OWNER)]),
                        "NameHasOwner" => ("b", vec![Value::Bool(true)]),
                        _ => ("u", vec![Value::U32(2)]), // already running
                    };
                    if let Some(raw) = self.reply_msg(c, m, sig, body) {
                        outs.push(app(c, raw));
                    }
                    return;
                }
                if self.names.contains_key(&name) {
                    let reply = match member {
                        "GetNameOwner" => self
                            .owner_unique(&name)
                            .map(|o| ("s", vec![Value::str(&o)])),
                        "NameHasOwner" => {
                            Some(("b", vec![Value::Bool(self.owner_unique(&name).is_some())]))
                        }
                        "StartServiceByName" => Some(("u", vec![Value::U32(1)])), // already running
                        _ => {
                            let list: Vec<Value> = self
                                .names
                                .get(&name)
                                .map(|q| {
                                    q.iter()
                                        .filter_map(|o| {
                                            self.clients
                                                .get(&o.client)
                                                .and_then(|x| x.unique.clone())
                                        })
                                        .map(|u| Value::str(&u))
                                        .collect()
                                })
                                .unwrap_or_default();
                            Some(("as", vec![Value::Array("s".into(), list)]))
                        }
                    };
                    match reply {
                        Some((sig, body)) => {
                            if let Some(raw) = self.reply_msg(c, m, sig, body) {
                                outs.push(app(c, raw));
                            }
                        }
                        None => {
                            if let Some(raw) = self.error_msg(
                                c,
                                m,
                                "org.freedesktop.DBus.Error.NameHasNoOwner",
                                "no owner",
                            ) {
                                outs.push(app(c, raw));
                            }
                        }
                    }
                } else {
                    outs.push(Out::Up(c, msg));
                }
            }
            "AddMatch" => {
                let Some(text) = s(0) else {
                    return self.bad_args(c, m, outs);
                };
                if let Some(rule) = parse_rule(&text) {
                    if let Some(cl) = self.clients.get_mut(&c) {
                        if cl.rules.len() < MAX_RULES_PER_CLIENT {
                            cl.rules.push(rule);
                        }
                    }
                }
                outs.push(Out::Up(c, msg));
            }
            "RemoveMatch" => {
                if let Some(rule) = s(0).and_then(|t| parse_rule(&t)) {
                    if let Some(cl) = self.clients.get_mut(&c) {
                        if let Some(p) = cl.rules.iter().position(|r| *r == rule) {
                            cl.rules.remove(p);
                        }
                    }
                }
                outs.push(Out::Up(c, msg));
            }
            _ => outs.push(Out::Up(c, msg)),
        }
    }

    fn bad_args(&mut self, c: ClientId, m: &Message, outs: &mut Vec<Out<F>>) {
        if let Some(raw) = self.error_msg(
            c,
            m,
            "org.freedesktop.DBus.Error.InvalidArgs",
            "wrong arguments",
        ) {
            outs.push(app(c, raw));
        }
    }

    // ---- OpenURI ---------------------------------------------------------------------------------------------------------

    fn open_uri(&mut self, c: ClientId, h: &Head, msg: &Msg<F>, outs: &mut Vec<Out<F>>) {
        let m = &h.msg;
        if m.member.as_deref() != Some("OpenURI") {
            if let Some(raw) = self.error_msg(
                c,
                m,
                "org.freedesktop.DBus.Error.NotSupported",
                "this runtime opens addresses (http, https, mailto) only",
            ) {
                outs.push(app(c, raw));
            }
            return;
        }
        let full = parse_message(&msg.raw, msg.fds.len(), &self.lim);
        let (uri, token) = match &full {
            Ok(f) if f.signature == "ssa{sv}" => {
                let Value::Str(uri) = &f.body[1] else { return };
                let mut tok = None;
                if let Value::Array(_, items) = &f.body[2] {
                    for it in items {
                        if let Value::Entry(k, v) = it {
                            if let (Value::Str(k), Value::Variant(v)) = (&**k, &**v) {
                                if k == "handle_token" {
                                    if let Value::Str(t) = &**v {
                                        tok = Some(t.clone());
                                    }
                                }
                            }
                        }
                    }
                }
                (uri.clone(), tok)
            }
            _ => {
                if let Some(raw) = self.error_msg(
                    c,
                    m,
                    "org.freedesktop.DBus.Error.InvalidArgs",
                    "OpenURI takes (parent_window, uri, options)",
                ) {
                    outs.push(app(c, raw));
                }
                return;
            }
        };
        let busy = self
            .clients
            .get(&c)
            .is_none_or(|x| x.opens >= MAX_OPENS_PER_CLIENT);
        if busy {
            if let Some(raw) = self.error_msg(
                c,
                m,
                "org.freedesktop.DBus.Error.LimitsExceeded",
                "too many addresses at once",
            ) {
                outs.push(app(c, raw));
            }
            return;
        }
        let unique = self.unique(c);
        // The handle the portal would give: the connection's name with `.` as `_`, and the app's token (or one of ours).
        let token_s = token
            .filter(|t| {
                (1..=MAX_TOKEN).contains(&t.len())
                    && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
            .unwrap_or_else(|| format!("panpak{}", m.serial));
        let handle = format!(
            "/org/freedesktop/portal/desktop/request/{}/{}",
            unique.trim_start_matches(':').replace('.', "_"),
            token_s
        );
        let t = self.next_token;
        self.next_token += 1;
        self.opens.insert(t, (c, m.serial, handle));
        if let Some(cl) = self.clients.get_mut(&c) {
            cl.opens += 1;
        }
        outs.push(Out::Open {
            client: c,
            token: t,
            uri,
        });
    }

    /// What to do with a call to a portal interface that needs the identity of the app. A call to the portals that stay open, to the documents portal, to a
    /// name or connection of this app, or from an app whose identity is known (or was never asked for) goes on. While the answer to `Register` is
    /// not there the call waits; when it says no, the call is refused with `NotAllowed`.
    fn identity_gate(&self, c: ClientId, dest: Option<&str>, iface: &str) -> Gate {
        let Some(cl) = self.clients.get(&c) else {
            return Gate::Pass;
        };
        // A call with no interface field is dispatched by member name: it is as closed as the interfaces are (the bus daemon excepted).
        let portal_call =
            iface.starts_with(PORTAL_IFACE_PREFIX) || (iface.is_empty() && dest != Some(BUS));
        if !portal_call
            || OPEN_WITHOUT_IDENTITY.contains(&iface)
            || dest == Some(DOCUMENTS)
            || dest == Some(DOCUMENTS_OWNER)
        {
            return Gate::Pass;
        }
        if dest.is_some_and(|d| self.names.contains_key(d) || self.by_unique.contains_key(d)) {
            return Gate::Pass;
        }
        match cl.identity {
            Identity::Open | Identity::Registered => Gate::Pass,
            Identity::Pending => Gate::Hold,
            Identity::Refused => Gate::Deny,
        }
    }

    /// The input contexts of the input method portals (§9.5 list 1). A call to a path where the portals keep their contexts is refused, whatever name it
    /// is addressed to (the portal's name, the unique name of its owner, another, none), unless the path is a context this connection made or the call is
    /// for a name or connection of this app. The node of the Fcitx contexts is never one. A call to a context of this connection goes to the unique name
    /// of the portal that made it, and only there: after a restart of the portal the old name is gone, so an old path cannot reach a context of the new
    /// portal. `CreateInputContext` is noted so that its answer gives the connection its context; when the app closes one of its contexts, the router
    /// forgets it.
    fn input_context_call(
        &mut self,
        c: ClientId,
        h: &Head,
        raw: &[u8],
        iface: &str,
        outs: &mut Vec<Out<F>>,
    ) -> ContextCall {
        let m = &h.msg;
        let dest = m.destination.as_deref();
        if self.is_here(dest) {
            return ContextCall::Pass;
        }
        let member = m.member.as_deref().unwrap_or_default();
        let Some(cl) = self.clients.get_mut(&c) else {
            return ContextCall::Pass;
        };
        let Some(path) = m.path.as_deref().filter(|p| context_path(p)) else {
            return ContextCall::Pass;
        };
        let owner = cl.contexts.get(path).cloned();
        // A context of this connection, addressed to its owner, to a well-known name or to no name; a call addressed to another unique name is refused.
        let to = owner.filter(|o| dest.is_none_or(|d| d == o || !d.starts_with(':')));
        if let Some(o) = to {
            if matches!(
                (iface, member),
                ("org.freedesktop.IBus.Service", "Destroy")
                    | ("org.freedesktop.IBus.InputContext", "Destroy")
                    | ("org.fcitx.Fcitx.InputContext1", "DestroyIC")
            ) {
                cl.contexts.remove(path);
            }
            if dest == Some(o.as_str()) {
                return ContextCall::Pass;
            }
            let mut to = m.clone();
            to.destination = Some(o);
            if let Ok(raw) = encode_with_body(&to, &raw[h.body_start..h.body_start + h.body_len]) {
                return ContextCall::To(raw);
            }
        }
        if let Some(raw) = self.error_msg(
            c,
            m,
            "org.freedesktop.DBus.Error.AccessDenied",
            "this connection did not make this input context on this portal",
        ) {
            outs.push(app(c, raw));
        }
        outs.push(Out::Log(format!(
            "a call to {path}, an input context this connection did not make on the portal called, refused"
        )));
        ContextCall::Refused
    }

    /// Whether `dest` is a name or a connection of this app.
    fn is_here(&self, dest: Option<&str>) -> bool {
        dest.is_some_and(|d| self.names.contains_key(d) || self.by_unique.contains_key(d))
    }

    /// The older notification service of the desktop (§9.5): an app reaches only the notifications that it made. Some services let any client close or replace the
    /// notification of another one by its number, which is small. `CloseNotification` of a number that is not one of the app's is refused (`true`: nothing goes on), and
    /// `Notify` in the place of such a number makes a new notification (the number becomes 0). A call about a notification of the app goes to the service that
    /// gave the number, and only there: after a restart the numbers begin again, and an old one could be that of another program.
    fn not_its_notification(
        &mut self,
        c: ClientId,
        h: &Head,
        raw: &mut Vec<u8>,
        iface: &str,
        outs: &mut Vec<Out<F>>,
    ) -> bool {
        let m = &h.msg;
        let notify = match m.member.as_deref() {
            Some("Notify") => true,
            Some("CloseNotification") => false,
            _ => return false,
        };
        // With no interface field the service looks at the member alone.
        if !(iface == NOTIFY_IFACE || iface.is_empty()) || self.is_here(m.destination.as_deref()) {
            return false;
        }
        // Where the number is in the message: the only argument, or after the name of the app.
        let at = if !notify {
            (m.signature == "u").then_some(h.body_start)
        } else if m.signature == NOTIFY_SIG {
            raw.get(h.body_start..h.body_start + 4)
                .map(|l| u32::from_le_bytes(l.try_into().unwrap()) as usize)
                .filter(|l| *l < h.body_len)
                .map(|l| h.body_start + (4 + l + 1).next_multiple_of(4))
        } else {
            None
        };
        let number = at
            .filter(|at| at + 4 <= h.body_start + h.body_len)
            .and_then(|at| Some((at, raw.get(at..at + 4)?.try_into().ok()?)));
        let why = match number.map(|(at, n)| (at, u32::from_le_bytes(n))) {
            None => "the arguments are not those of the notification service",
            Some((at, n)) => {
                let mut to = m.clone();
                to.destination = Some(self.notes.owner.clone());
                let new =
                    self.notes.ids.contains(&n).then(|| {
                        encode_with_body(&to, &raw[h.body_start..h.body_start + h.body_len])
                    });
                let its = matches!(new, Some(Ok(_)));
                if let Some(Ok(new)) = new {
                    *raw = new;
                } else if notify && n != 0 {
                    raw[at..at + 4].fill(0);
                    outs.push(Out::Log(
                        "a notification in the place of one that is not of the app: made new"
                            .into(),
                    ));
                }
                if notify || its {
                    return false;
                }
                "this notification is not of the app"
            }
        };
        if let Some(raw) = self.error_msg(c, m, "org.freedesktop.DBus.Error.AccessDenied", why) {
            outs.push(app(c, raw));
        }
        outs.push(Out::Log(format!(
            "a call to the notification service refused: {why}"
        )));
        true
    }

    /// The opener answered. `Ok` means the address was handed to the system; `Err(text)` says why not.
    /// The destination is the portal: its well-known name, or the unique name of its owner (a GDBusProxy resolves the name once and then uses the owner).
    fn is_portal(&self, c: ClientId, dest: Option<&str>) -> bool {
        match dest {
            Some(PORTAL) => true,
            Some(d) => {
                self.clients
                    .get(&c)
                    .and_then(|cl| cl.portal_owner.as_deref())
                    == Some(d)
            }
            None => false,
        }
    }

    /// What to do with a `Properties.Get`/`GetAll`/`Set` call on the portal object (rule *Properties*, §9.5). The router decides by the interface named in
    /// the body, because the proxy cannot select a call by its arguments. It refuses, and never passes on, a call whose body it cannot read, whose signature
    /// is not the one of the method, whose interface name is empty, a call with no interface field, and `Set`. `OpenURI` and `FileChooser` are answered here
    /// and never reach the host. `Settings` and `Inhibit` are open without identity. `Print`, `ScreenCast` and the interfaces a permission opens
    /// (`portal_open`) are forwarded only when the app has identity; while the answer to `Register` is pending they wait.
    fn portal_prop_decide(&mut self, c: ClientId, m: &Message, msg: &Msg<F>) -> PropDecide {
        let member = m.member.as_deref().unwrap_or_default();
        // A call with no interface field and the member Get/GetAll/Set is refused outright; Set is refused; nothing else is a property read.
        if m.interface.as_deref().unwrap_or_default().is_empty()
            || (member != "Get" && member != "GetAll")
        {
            return PropDecide::Refuse;
        }
        let want_sig = if member == "Get" { "ss" } else { "s" };
        if m.signature != want_sig {
            return PropDecide::Refuse;
        }
        let Ok(full) = parse_message(&msg.raw, msg.fds.len(), &self.lim) else {
            return PropDecide::Refuse;
        };
        let Some(Value::Str(iface)) = full.body.first() else {
            return PropDecide::Refuse;
        };
        if iface.is_empty() {
            return PropDecide::Refuse;
        }
        let iface = iface.clone();
        // OpenURI and FileChooser: answered here, their properties never reach the host.
        if (iface == OPENURI_IFACE && self.cfg.open_uri)
            || (iface == crate::filechooser::IFACE && self.cfg.file_chooser.is_some())
        {
            return match self.prop_version_reply(c, m, member, &iface, &full) {
                Some(raw) => PropDecide::Answer(raw),
                None => PropDecide::Refuse,
            };
        }
        // Settings and Inhibit are open without identity; their properties go to the host.
        if iface == SETTINGS_IFACE || iface == INHIBIT_IFACE {
            return PropDecide::Forward;
        }
        // Print, ScreenCast and the interfaces a permission opens: open only with identity.
        if self.cfg.portal_open.contains(&iface) {
            return match self.clients.get(&c).map(|cl| cl.identity) {
                Some(Identity::Open | Identity::Registered) => PropDecide::Forward,
                Some(Identity::Pending) => PropDecide::Hold,
                _ => PropDecide::Refuse,
            };
        }
        PropDecide::Refuse
    }

    /// The reply for `Properties.Get(iface, "version")` or `GetAll(iface)` of an interface the router serves: `version` is 3 for `OpenURI` and the number in
    /// the configuration for `FileChooser`. `None` for a property other than `version` (the caller then refuses: these properties never reach the host).
    fn prop_version_reply(
        &mut self,
        c: ClientId,
        m: &Message,
        member: &str,
        iface: &str,
        full: &Message,
    ) -> Option<Vec<u8>> {
        let number = match iface {
            OPENURI_IFACE if self.cfg.open_uri => 3,
            crate::filechooser::IFACE => self.cfg.file_chooser?,
            _ => return None,
        };
        if member == "Get" && !matches!(full.body.get(1), Some(Value::Str(p)) if p == "version") {
            return None;
        }
        let version = Value::Variant(Box::new(Value::U32(number)));
        let (sig, body) = if member == "Get" {
            ("v", vec![version])
        } else {
            (
                "a{sv}",
                vec![Value::Array(
                    "{sv}".into(),
                    vec![Value::Entry(
                        Box::new(Value::Str("version".into())),
                        Box::new(version),
                    )],
                )],
            )
        };
        let cl = self.clients.get_mut(&c)?;
        let mut r = new_message(RETURN, cl.next_serial());
        r.reply_serial = Some(m.serial);
        r.destination = cl.unique.clone();
        r.sender = Some(
            cl.portal_owner
                .clone()
                .unwrap_or_else(|| PORTAL.to_string()),
        );
        r.signature = sig.into();
        r.body = body;
        encode_message(&r).ok()
    }

    // ---- FileChooser -----------------------------------------------------------------------------------------------------

    /// A call of `OpenFile`, `SaveFile` or `SaveFiles`: checked for its shape, answered with the handle of a request at once (the dialog takes as long as the
    /// user takes, and a caller gives up on a method call after a while), and handed to the actor. The `Response` comes from `choose_done`.
    fn choose(&mut self, c: ClientId, h: &Head, msg: &Msg<F>, outs: &mut Vec<Out<F>>) {
        let m = &h.msg;
        let known = m
            .member
            .as_deref()
            .and_then(crate::filechooser::Method::from_name)
            .is_some();
        if !known {
            if let Some(raw) = self.error_msg(
                c,
                m,
                "org.freedesktop.DBus.Error.NotSupported",
                "this runtime serves OpenFile, SaveFile and SaveFiles of the file chooser",
            ) {
                outs.push(app(c, raw));
            }
            return;
        }
        let full = parse_message(&msg.raw, msg.fds.len(), &crate::filechooser::limits());
        let token = match &full {
            Ok(f) if f.signature == "ssa{sv}" && msg.fds.is_empty() => {
                let mut tok = None;
                if let Value::Array(_, items) = &f.body[2] {
                    for it in items {
                        if let Value::Entry(k, v) = it {
                            if let (Value::Str(k), Value::Variant(v)) = (&**k, &**v) {
                                if k == "handle_token" {
                                    if let Value::Str(t) = &**v {
                                        tok = Some(t.clone());
                                    }
                                }
                            }
                        }
                    }
                }
                tok
            }
            _ => {
                if let Some(raw) = self.error_msg(
                    c,
                    m,
                    "org.freedesktop.DBus.Error.InvalidArgs",
                    "the file chooser takes (parent_window, title, options)",
                ) {
                    outs.push(app(c, raw));
                }
                return;
            }
        };
        // A call that is too large is a dialog that ends at once, as one that was closed: an error in the place of the handle has crashed apps.
        let call = if msg.raw.len() > crate::filechooser::MAX_CALL {
            crate::filechooser::TOO_LARGE.to_vec()
        } else {
            msg.raw.clone()
        };
        let unique = self.unique(c);
        let token_s = token
            .filter(|t| {
                !t.is_empty()
                    && t.len() <= 64
                    && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
            .unwrap_or_else(|| format!("panpak{}", m.serial));
        let handle = format!(
            "/org/freedesktop/portal/desktop/request/{}/{}",
            unique.trim_start_matches(':').replace('.', "_"),
            token_s
        );
        let busy = self.clients.get(&c).is_none_or(|x| x.choosing);
        let from = self
            .clients
            .get(&c)
            .and_then(|cl| cl.portal_owner.clone())
            .unwrap_or_else(|| PORTAL.to_string());
        // The handle first, as the portal answers.
        if let Some(cl) = self.clients.get_mut(&c) {
            let mut r = new_message(RETURN, cl.next_serial());
            r.reply_serial = Some(m.serial);
            r.destination = cl.unique.clone();
            r.sender = Some(from);
            r.signature = "o".into();
            r.body = vec![Value::Path(handle.clone())];
            if let Ok(raw) = encode_message(&r) {
                outs.push(app(c, raw));
            }
        }
        if busy {
            // A second dialog while one is open waits for the first to end (the app sees one request that takes a while, as with the real portal). One may wait; a third is
            // ended at once, as a dialog that was cancelled (see `choose_done`).
            if let Some(cl) = self.clients.get_mut(&c).filter(|x| x.queued.is_none()) {
                cl.queued = Some((handle, call));
                outs.push(Out::Log(
                    "a second file dialog while one is open: it waits".into(),
                ));
                return;
            }
            if let Some(raw) = self.response_signal(
                c,
                &handle,
                CANCELLED,
                crate::filechooser::result_dict(&[], &[]),
            ) {
                outs.push(app(c, raw));
            }
            outs.push(Out::Log(
                "a file dialog while one is open and another waits: refused".into(),
            ));
            return;
        }
        let t = self.next_token;
        self.next_token += 1;
        self.choosers.insert(t, (c, handle, Vec::new()));
        if let Some(cl) = self.clients.get_mut(&c) {
            cl.choosing = true;
        }
        outs.push(Out::Choose {
            client: c,
            token: t,
            call,
        });
    }

    // ---- FileTransfer (drag and drop) ------------------------------------------------------------------------------------

    /// A call of `FileTransfer` to the document portal. Only `RetrieveFiles` on its object is served: the key is checked for its shape and handed to the
    /// actor, which retrieves the files on the host and shares them with the app; the answer comes in `choose_done`. Everything else is refused here:
    /// `StartTransfer` and `AddFiles` would let the app hand files to other apps.
    fn retrieve(&mut self, c: ClientId, h: &Head, msg: &Msg<F>, outs: &mut Vec<Out<F>>) {
        let m = &h.msg;
        let refuse = |r: &mut Self, outs: &mut Vec<Out<F>>, text: &str| {
            if let Some(raw) = r.error_msg(c, m, "org.freedesktop.DBus.Error.AccessDenied", text) {
                outs.push(app(c, raw));
            }
        };
        if m.interface.as_deref() != Some(FILE_TRANSFER_IFACE)
            || m.member.as_deref() != Some("RetrieveFiles")
            || m.path.as_deref() != Some(DOCUMENTS_PATH)
        {
            refuse(
                self,
                outs,
                "only RetrieveFiles of the document portal is available here",
            );
            outs.push(Out::Log(format!(
                "a call to the document portal refused: {}.{}",
                m.interface.as_deref().unwrap_or(""),
                m.member.as_deref().unwrap_or("")
            )));
            return;
        }
        let key = match parse_message(&msg.raw, msg.fds.len(), &self.lim) {
            Ok(f) if f.signature == "sa{sv}" && msg.fds.is_empty() && msg.raw.len() <= 4096 => {
                match f.body.first() {
                    Some(Value::Str(k)) if key_shape_ok(k) => Some(k.clone()),
                    _ => None,
                }
            }
            _ => None,
        };
        let Some(key) = key else {
            refuse(self, outs, "RetrieveFiles takes (key, options)");
            return;
        };
        let waiting = self.retrievals.values().filter(|(x, _, _)| *x == c).count();
        if waiting >= MAX_RETRIEVALS {
            refuse(self, outs, "too many drags are waiting for their files");
            return;
        }
        let t = self.next_token;
        self.next_token += 1;
        self.retrievals.insert(t, (c, m.clone(), Vec::new()));
        outs.push(Out::Retrieve {
            client: c,
            token: t,
            key,
        });
    }

    /// The actor answered a `RetrieveFiles`: a part of the paths the app reaches (`PART`, more follow), the last part (0), or an error.
    fn retrieve_done(&mut self, token: u64, code: u32, dict: Option<Value>) -> Vec<Out<F>> {
        let mut outs = Vec::new();
        let paths: Option<Vec<Value>> = match (
            code,
            dict.as_ref()
                .and_then(crate::filechooser::check_result_dict),
        ) {
            (0 | crate::filechooser::PART, Some(Value::Array(_, entries))) => {
                entries.iter().find_map(|e| match e {
                    Value::Entry(k, v) if matches!(&**k, Value::Str(k) if k == "uris") => {
                        match &**v {
                            Value::Variant(inner) => match &**inner {
                                Value::Array(_, items) => items
                                    .iter()
                                    .map(|i| match i {
                                        Value::Str(u) => crate::filechooser::file_uri_to_path(u)
                                            .ok()
                                            .and_then(|p| p.to_str().map(Value::str)),
                                        _ => None,
                                    })
                                    .collect(),
                                _ => None,
                            },
                            _ => None,
                        }
                    }
                    _ => None,
                })
            }
            _ => None,
        };
        let more = code == crate::filechooser::PART;
        let full = match (paths, self.retrievals.get_mut(&token)) {
            (Some(p), Some((_, _, got)))
                if got.len() + p.len() <= crate::chooserhost::MAX_AT_ONCE =>
            {
                got.extend(p);
                if more {
                    return outs;
                }
                true
            }
            (_, None) => return outs,
            _ => false,
        };
        let Some((c, m, got)) = self.retrievals.remove(&token) else {
            return outs;
        };
        if !self.clients.contains_key(&c) {
            return outs;
        }
        if full && !got.is_empty() {
            if let Some(raw) = self.reply_msg(c, &m, "as", vec![Value::Array("s".into(), got)]) {
                outs.push(app(c, raw));
            }
        } else if let Some(raw) = self.error_msg(
            c,
            &m,
            "org.freedesktop.DBus.Error.AccessDenied",
            "the dragged files could not be given to the app",
        ) {
            outs.push(app(c, raw));
        }
        self.number_up(outs)
    }

    fn response_signal(
        &mut self,
        c: ClientId,
        handle: &str,
        code: u32,
        dict: Value,
    ) -> Option<Vec<u8>> {
        let cl = self.clients.get_mut(&c)?;
        let mut s = new_message(SIGNAL, cl.next_serial());
        s.path = Some(handle.to_string());
        s.interface = Some(REQUEST_IFACE.into());
        s.member = Some("Response".into());
        s.destination = cl.unique.clone();
        s.sender = Some(
            cl.portal_owner
                .clone()
                .unwrap_or_else(|| PORTAL.to_string()),
        );
        s.signature = "ua{sv}".into();
        s.body = vec![Value::U32(code), dict];
        encode_message(&s).ok()
    }

    /// The app closes the request of its dialog (a toolkit does when its window is destroyed): answered, and the dialog's result is not delivered. The
    /// dialog of the desktop stays until the user closes it. False if the path is not the handle of a dialog of this connection.
    fn close_chooser(
        &mut self,
        c: ClientId,
        m: &Message,
        path: &str,
        outs: &mut Vec<Out<F>>,
    ) -> bool {
        // The request that waits for its turn: taken out of the queue, never shown.
        if self
            .clients
            .get(&c)
            .and_then(|x| x.queued.as_ref())
            .is_some_and(|(h, _)| h == path)
        {
            if let Some(cl) = self.clients.get_mut(&c) {
                cl.queued = None;
            }
            if let Some(raw) = self.reply_msg(c, m, "", Vec::new()) {
                outs.push(app(c, raw));
            }
            return true;
        }
        let Some(t) = self
            .choosers
            .iter()
            .find(|(_, (cl, h, _))| *cl == c && h == path)
            .map(|(t, _)| *t)
        else {
            return false;
        };
        self.choosers.remove(&t);
        if let Some(cl) = self.clients.get_mut(&c) {
            cl.choosing = false;
        }
        if let Some(raw) = self.reply_msg(c, m, "", Vec::new()) {
            outs.push(app(c, raw));
        }
        self.start_queued(c, outs);
        true
    }

    /// The dialog of the connection ended: the one that waits, if any, goes to the actor now.
    fn start_queued(&mut self, c: ClientId, outs: &mut Vec<Out<F>>) {
        let Some((handle, raw)) = self.clients.get_mut(&c).and_then(|cl| cl.queued.take()) else {
            return;
        };
        if let Some(cl) = self.clients.get_mut(&c) {
            cl.choosing = true;
        }
        let t = self.next_token;
        self.next_token += 1;
        self.choosers.insert(t, (c, handle, Vec::new()));
        outs.push(Out::Choose {
            client: c,
            token: t,
            call: raw,
        });
    }

    /// The actor answered: `code` 0 with the dictionary (checked), anything else for a dialog that did not give a file. The app is always told "cancelled" (1)
    /// with `uris` = an empty list in that case: GTK 4.18 (the VM) and 4.22 crash on a Save whose answer has no `uris` key, with any code (shown with a fake portal,
    /// docs/FILE-CHOOSER.md section 5), and with the key they treat 1 and 2 alike as "dismissed". The reason is in the log of the runtime and in a notification, not in the answer. A result for a dialog that was closed
    /// by the app, or whose connection is gone, is dropped.
    pub fn choose_done(&mut self, token: u64, code: u32, dict: Option<Value>) -> Vec<Out<F>> {
        if self.retrievals.contains_key(&token) {
            return self.retrieve_done(token, code, dict);
        }
        let mut outs = Vec::new();
        let answer = dict
            .as_ref()
            .filter(|d| crate::filechooser::check_result_dict(d).is_some())
            .and_then(crate::filechooser::read_result_dict);
        if code == crate::filechooser::PART {
            if let (Some((uris, _)), Some((_, _, got))) = (&answer, self.choosers.get_mut(&token)) {
                if got.len() + uris.len() <= crate::chooserhost::MAX_AT_ONCE {
                    got.extend(uris.iter().cloned());
                    return outs;
                }
            }
        }
        let Some((c, handle, mut uris)) = self.choosers.remove(&token) else {
            return outs;
        };
        // The last part has the other keys of the answer.
        let answer = answer.and_then(|(last, rest)| {
            uris.extend(last);
            (uris.len() <= crate::chooserhost::MAX_AT_ONCE)
                .then(|| crate::filechooser::result_dict(&uris, &rest))
        });
        let Some(cl) = self.clients.get_mut(&c) else {
            return outs;
        };
        cl.choosing = false;
        let dict = match (code, answer) {
            (0, Some(d)) => d,
            (0 | crate::filechooser::PART, _) => {
                outs.push(Out::Log(
                    "the actor gave a file dialog answer that is not valid".into(),
                ));
                if let Some(raw) = self.response_signal(
                    c,
                    &handle,
                    CANCELLED,
                    crate::filechooser::result_dict(&[], &[]),
                ) {
                    outs.push(app(c, raw));
                }
                self.start_queued(c, &mut outs);
                return self.number_up(outs);
            }
            // No file: an empty list of addresses, not an empty dictionary (GTK 4.18 to 4.22 crash on a Save when `uris` is missing, whatever the code).
            _ => crate::filechooser::result_dict(&[], &[]),
        };
        if let Some(raw) =
            self.response_signal(c, &handle, if code == 0 { 0 } else { CANCELLED }, dict)
        {
            outs.push(app(c, raw));
        }
        self.start_queued(c, &mut outs);
        self.number_up(outs)
    }

    pub fn open_done(&mut self, token: u64, result: Result<(), String>) -> Vec<Out<F>> {
        let outs = self.open_done_inner(token, result);
        self.number_up(outs)
    }

    fn open_done_inner(&mut self, token: u64, result: Result<(), String>) -> Vec<Out<F>> {
        let mut outs = Vec::new();
        let Some((c, serial, handle)) = self.opens.remove(&token) else {
            return outs;
        };
        let Some(cl) = self.clients.get_mut(&c) else {
            return outs;
        };
        cl.opens = cl.opens.saturating_sub(1);
        let unique = cl.unique.clone();
        let from = cl
            .portal_owner
            .clone()
            .unwrap_or_else(|| PORTAL.to_string());
        // The method return: the handle of the request.
        let mut r = new_message(RETURN, cl.next_serial());
        r.reply_serial = Some(serial);
        r.destination = unique.clone();
        r.sender = Some(from.clone());
        r.signature = "o".into();
        r.body = vec![Value::Path(handle.clone())];
        if let Ok(raw) = encode_message(&r) {
            outs.push(app(c, raw));
        }
        // The answer: 0 done, 2 ended in some other way; the reason goes to the log of the runtime (the portal has no field for it).
        let mut s = new_message(SIGNAL, cl.next_serial());
        s.path = Some(handle);
        s.interface = Some("org.freedesktop.portal.Request".into());
        s.member = Some("Response".into());
        s.destination = unique;
        s.sender = Some(from);
        s.signature = "ua{sv}".into();
        s.body = vec![
            Value::U32(if result.is_ok() { 0 } else { 2 }),
            Value::Array("{sv}".into(), Vec::new()),
        ];
        if let Ok(raw) = encode_message(&s) {
            outs.push(app(c, raw));
        }
        if let Err(e) = result {
            outs.push(Out::Log(format!("OpenURI refused: {e}")));
        }
        outs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Router<()>;

    /// The messages with the serial field set to 0: the router gives its own numbers to what goes to the host side.
    fn unnumbered(v: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
        v.into_iter()
            .map(|mut m| {
                m[8..12].fill(0);
                m
            })
            .collect()
    }

    fn msg(raw: Vec<u8>) -> Msg<()> {
        Msg {
            raw,
            fds: Vec::new(),
        }
    }

    fn call(
        serial: u32,
        dest: &str,
        path: &str,
        iface: &str,
        member: &str,
        sig: &str,
        body: Vec<Value>,
    ) -> Vec<u8> {
        let mut m = new_message(CALL, serial);
        m.destination = Some(dest.into());
        m.path = Some(path.into());
        m.interface = Some(iface.into());
        m.member = Some(member.into());
        m.signature = sig.into();
        m.body = body;
        encode_message(&m).unwrap()
    }

    fn bus_call(serial: u32, member: &str, sig: &str, body: Vec<Value>) -> Vec<u8> {
        call(serial, BUS, BUS_PATH, BUS, member, sig, body)
    }

    fn reply_to(serial: u32, dest: &str, sig: &str, body: Vec<Value>) -> Vec<u8> {
        let mut m = new_message(RETURN, 77);
        m.reply_serial = Some(serial);
        m.destination = Some(dest.into());
        m.sender = Some(BUS.into());
        m.signature = sig.into();
        m.body = body;
        encode_message(&m).unwrap()
    }

    fn signal(
        serial: u32,
        path: &str,
        iface: &str,
        member: &str,
        sig: &str,
        body: Vec<Value>,
    ) -> Vec<u8> {
        let mut m = new_message(SIGNAL, serial);
        m.path = Some(path.into());
        m.interface = Some(iface.into());
        m.member = Some(member.into());
        m.signature = sig.into();
        m.body = body;
        encode_message(&m).unwrap()
    }

    fn parsed(raw: &[u8]) -> Message {
        parse_message(raw, 0, &Limits::default()).unwrap()
    }

    fn apps(outs: &[Out<()>], c: ClientId) -> Vec<Message> {
        outs.iter()
            .filter_map(|o| {
                if let Out::App(id, m) = o {
                    (*id == c).then(|| parsed(&m.raw))
                } else {
                    None
                }
            })
            .collect()
    }

    fn ups(outs: &[Out<()>], c: ClientId) -> Vec<Vec<u8>> {
        outs.iter()
            .filter_map(|o| {
                if let Out::Up(id, m) = o {
                    (*id == c).then(|| m.raw.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    fn config() -> Config {
        Config {
            portal_id: Some("panpak.org.example.App".into()),
            mpris_alias: Some(mpris_alias(
                &crate::space::Space::first("org.example.App").unwrap(),
            )),
            open_uri: true,
            file_chooser: Some(4),
            portal_open: [PRINT_IFACE, SCREENCAST_IFACE]
                .into_iter()
                .map(String::from)
                .collect(),
        }
    }

    /// A connection that said Hello and got `:1.<n>`.
    fn connect(r: &mut R, n: u32) -> ClientId {
        let c = r.new_client();
        let outs = r.from_app(c, msg(bus_call(1, "Hello", "", vec![])));
        assert_eq!(ups(&outs, c).len(), 1);
        let outs = r.from_up(
            c,
            msg(reply_to(
                1,
                &format!(":1.{n}"),
                "s",
                vec![Value::str(&format!(":1.{n}"))],
            )),
        );
        assert!(!apps(&outs, c).is_empty());
        // The router asked who owns the portal; the host answers (it is not for the app).
        for raw in ups(&outs, c) {
            let m = parsed(&raw);
            if m.member.as_deref() == Some("GetNameOwner") {
                assert!(apps(
                    &r.from_up(
                        c,
                        msg(reply_to(
                            m.serial,
                            &format!(":1.{n}"),
                            "s",
                            vec![Value::str(":1.74")]
                        ))
                    ),
                    c
                )
                .is_empty());
            }
        }
        assert_eq!(r.unique_of(c), Some(format!(":1.{n}").as_str()));
        c
    }

    fn request(r: &mut R, c: ClientId, serial: u32, name: &str, flags: u32) -> (u32, Vec<Out<()>>) {
        let outs = r.from_app(
            c,
            msg(bus_call(
                serial,
                "RequestName",
                "su",
                vec![Value::str(name), Value::U32(flags)],
            )),
        );
        let code = apps(&outs, c)
            .iter()
            .find(|m| m.kind == RETURN && m.reply_serial == Some(serial))
            .map(|m| match m.body[0] {
                Value::U32(x) => x,
                _ => 0,
            });
        (code.expect("a reply"), outs)
    }

    #[test]
    fn hello_registers_the_identity_before_the_app_goes_on() {
        let mut r = R::new(config());
        let c = r.new_client();
        let hello = bus_call(1, "Hello", "", vec![]);
        let outs = r.from_app(c, msg(hello.clone()));
        assert_eq!(
            ups(&outs, c),
            vec![hello],
            "Hello goes to the host unchanged"
        );
        let outs = r.from_up(c, msg(reply_to(1, ":1.9", "s", vec![Value::str(":1.9")])));
        // First the calls of the router (the identity, and who owns the portal), then the reply to the app.
        assert!(
            matches!(outs[0], Out::Up(..))
                && matches!(outs[1], Out::Up(..))
                && matches!(outs[2], Out::App(..)),
            "{outs:?}"
        );
        let reg = parsed(&ups(&outs, c)[0]);
        assert_eq!(
            (
                reg.destination.as_deref(),
                reg.interface.as_deref(),
                reg.member.as_deref()
            ),
            (Some(PORTAL), Some(REGISTRY_IFACE), Some("Register"))
        );
        assert_eq!(reg.body[0], Value::str("panpak.org.example.App"));
        // Its reply is not for the app; an error is only logged.
        let rs = reg.serial;
        let outs = r.from_up(c, msg(reply_to(rs, ":1.9", "", vec![])));
        assert!(apps(&outs, c).is_empty());
    }

    fn error_to(serial: u32, dest: &str, name: &str) -> Vec<u8> {
        let mut m = new_message(ERROR, 78);
        m.reply_serial = Some(serial);
        m.destination = Some(dest.into());
        m.sender = Some(BUS.into());
        m.error_name = Some(name.into());
        m.signature = "s".into();
        m.body = vec![Value::str("no")];
        encode_message(&m).unwrap()
    }

    /// A connection after Hello, with the serial of the router's `Register` call (not answered yet).
    fn hello_pending(r: &mut R, n: u32) -> (ClientId, u32) {
        let c = r.new_client();
        r.from_app(c, msg(bus_call(1, "Hello", "", vec![])));
        let outs = r.from_up(
            c,
            msg(reply_to(
                1,
                &format!(":1.{n}"),
                "s",
                vec![Value::str(&format!(":1.{n}"))],
            )),
        );
        let reg = ups(&outs, c)
            .iter()
            .map(|raw| parsed(raw))
            .find(|m| m.member.as_deref() == Some("Register"))
            .expect("Register")
            .serial;
        (c, reg)
    }

    fn notify(serial: u32) -> Vec<u8> {
        call(
            serial,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.portal.Notification",
            "AddNotification",
            "sa{sv}",
            vec![Value::str("n"), Value::Array("{sv}".into(), vec![])],
        )
    }

    /// A connection whose identity the portal accepted (`Registered`).
    fn registered(r: &mut R, n: u32) -> ClientId {
        let (c, reg) = hello_pending(r, n);
        let outs = r.from_up(c, msg(reply_to(reg, &format!(":1.{n}"), "", vec![])));
        assert!(
            apps(&outs, c).is_empty(),
            "the Register reply is not for the app"
        );
        c
    }

    /// A `Properties.Get(iface, "version")` on the portal object.
    fn prop_get(serial: u32, iface: &str) -> Vec<u8> {
        call(
            serial,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            "ss",
            vec![Value::str(iface), Value::str("version")],
        )
    }

    fn not_allowed(outs: &[Out<()>], c: ClientId, serial: u32) -> bool {
        apps(outs, c).iter().any(|m| {
            m.kind == ERROR
                && m.reply_serial == Some(serial)
                && m.error_name.as_deref() == Some("org.freedesktop.portal.Error.NotAllowed")
        })
    }

    #[test]
    fn a_portal_that_refused_the_identity_keeps_only_the_open_interfaces() {
        let mut r = R::new(config());
        let (c, reg) = hello_pending(&mut r, 5);
        let outs = r.from_up(
            c,
            msg(error_to(reg, ":1.5", "org.freedesktop.portal.Error.Failed")),
        );
        assert!(apps(&outs, c).is_empty());
        assert!(
            outs.iter()
                .any(|o| matches!(o, Out::Log(l) if l.contains("did not accept the identity"))),
            "{outs:?}"
        );
        // Closed: the notifications and a portal of tomorrow; the error is the one the portals use and nothing reaches the host.
        for (serial, raw) in [
            (10, notify(10)),
            (
                11,
                call(
                    11,
                    PORTAL,
                    PORTAL_PATH,
                    "org.freedesktop.portal.Camera",
                    "AccessCamera",
                    "a{sv}",
                    vec![Value::Array("{sv}".into(), vec![])],
                ),
            ),
        ] {
            let outs = r.from_app(c, msg(raw));
            assert!(ups(&outs, c).is_empty(), "{outs:?}");
            assert!(not_allowed(&outs, c, serial), "{outs:?}");
        }
        // Also by the unique name of the portal.
        let outs = r.from_app(
            c,
            msg(call(
                12,
                ":1.74",
                PORTAL_PATH,
                "org.freedesktop.portal.Notification",
                "AddNotification",
                "s",
                vec![Value::str("n")],
            )),
        );
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 12),
            "{outs:?}"
        );
        // A call that expects no reply is dropped without one.
        let mut m = parsed(&notify(13));
        m.flags = FLAG_NO_REPLY;
        let outs = r.from_app(c, msg(encode_message(&m).unwrap()));
        assert!(
            ups(&outs, c).is_empty() && apps(&outs, c).is_empty(),
            "{outs:?}"
        );
        // Open: appearance, the inhibit calls, the requests and sessions.
        for (iface, member) in [
            ("org.freedesktop.portal.Settings", "ReadOne"),
            ("org.freedesktop.portal.Inhibit", "Inhibit"),
            ("org.freedesktop.portal.Request", "Close"),
            ("org.freedesktop.portal.Session", "Close"),
        ] {
            let raw = call(20, PORTAL, PORTAL_PATH, iface, member, "", vec![]);
            let outs = r.from_app(c, msg(raw.clone()));
            assert!(
                !ups(&outs, c).is_empty() || !apps(&outs, c).is_empty(),
                "{iface}: {outs:?}"
            );
            assert!(!not_allowed(&outs, c, 20), "{iface}");
        }
        // Properties of an open interface (Settings) reach the host; of a closed one (Camera) the router refuses them itself.
        let settings_props = call(
            22,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            "ss",
            vec![Value::str(SETTINGS_IFACE), Value::str("version")],
        );
        let outs = r.from_app(c, msg(settings_props));
        assert!(
            !ups(&outs, c).is_empty() && !not_allowed(&outs, c, 22),
            "{outs:?}"
        );
        let camera_props = call(
            23,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            "ss",
            vec![
                Value::str("org.freedesktop.portal.Camera"),
                Value::str("version"),
            ],
        );
        let outs = r.from_app(c, msg(camera_props));
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 23),
            "{outs:?}"
        );
        // The documents portal is not part of this rule.
        let outs = r.from_app(
            c,
            msg(call(
                21,
                "org.freedesktop.portal.Documents",
                "/org/freedesktop/portal/documents",
                "org.freedesktop.portal.Documents",
                "GetMountPoint",
                "",
                vec![],
            )),
        );
        assert_eq!(ups(&outs, c).len(), 1);
    }

    #[test]
    fn a_registered_app_reaches_every_portal_the_rules_of_the_proxy_allow() {
        let mut r = R::new(config());
        let (c, reg) = hello_pending(&mut r, 5);
        r.from_up(c, msg(reply_to(reg, ":1.5", "", vec![])));
        let raw = notify(10);
        let outs = r.from_app(c, msg(raw.clone()));
        assert_eq!(unnumbered(ups(&outs, c)), unnumbered(vec![raw]));
    }

    #[test]
    fn a_call_to_a_closed_portal_waits_for_the_answer_to_register() {
        // The answer is yes: the waiting calls go to the host, in order, and the open interfaces did not wait.
        let mut r = R::new(config());
        let (c, reg) = hello_pending(&mut r, 5);
        let settings = call(
            9,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.portal.Settings",
            "ReadOne",
            "ss",
            vec![Value::str("a"), Value::str("b")],
        );
        assert_eq!(
            ups(&r.from_app(c, msg(settings)), c).len(),
            1,
            "an open interface does not wait"
        );
        let (first, second) = (notify(10), notify(11));
        for raw in [&first, &second] {
            let outs = r.from_app(c, msg(raw.clone()));
            assert!(outs.is_empty(), "{outs:?}");
        }
        let outs = r.from_up(c, msg(reply_to(reg, ":1.5", "", vec![])));
        assert_eq!(
            unnumbered(ups(&outs, c)),
            unnumbered(vec![first.clone(), second.clone()])
        );
        // The answer is no: the waiting calls are refused.
        let mut r = R::new(config());
        let (c, reg) = hello_pending(&mut r, 5);
        assert!(r.from_app(c, msg(notify(10))).is_empty());
        let outs = r.from_up(
            c,
            msg(error_to(reg, ":1.5", "org.freedesktop.portal.Error.Failed")),
        );
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 10),
            "{outs:?}"
        );
        // At most MAX_HELD wait; the next one is refused at once.
        let mut r = R::new(config());
        let (c, _reg) = hello_pending(&mut r, 5);
        for i in 0..MAX_HELD as u32 {
            assert!(r.from_app(c, msg(notify(100 + i))).is_empty());
        }
        let outs = r.from_app(c, msg(notify(200)));
        assert!(not_allowed(&outs, c, 200), "{outs:?}");
        // The connection ends while calls wait: nothing is left.
        r.client_gone(c);
        assert!(r.held.is_empty());
    }

    #[test]
    fn a_portal_without_the_call_leaves_the_rules_of_the_proxy_alone() {
        for e in [
            "org.freedesktop.DBus.Error.UnknownMethod",
            "org.freedesktop.DBus.Error.ServiceUnknown",
        ] {
            let mut r = R::new(config());
            let (c, reg) = hello_pending(&mut r, 5);
            r.from_up(c, msg(error_to(reg, ":1.5", e)));
            let raw = notify(10);
            let outs = r.from_app(c, msg(raw.clone()));
            assert_eq!(unnumbered(ups(&outs, c)), unnumbered(vec![raw]), "{e}");
        }
        // No id in the configuration: nothing was registered and nothing is closed.
        let mut r = R::new(Config {
            portal_id: None,
            ..config()
        });
        let c = connect(&mut r, 5);
        let outs = r.from_app(c, msg(notify(10)));
        assert_eq!(ups(&outs, c).len(), 1);
    }

    #[test]
    fn the_app_cannot_pass_for_the_answer_to_register() {
        // Its message with the number of the router's own call ends the connection; nothing reaches the host.
        let mut r = R::new(config());
        let (c, reg) = hello_pending(&mut r, 5);
        let _ = reg;
        let raw = call(
            ROUTER_SERIAL_BASE,
            BUS,
            BUS_PATH,
            BUS,
            "ListNames",
            "",
            vec![],
        );
        let outs = r.from_app(c, msg(raw));
        assert!(
            outs.iter().any(|o| matches!(o, Out::Close(..))) && ups(&outs, c).is_empty(),
            "{outs:?}"
        );
        // The closed portals are still closed (the answer to Register has not come).
        assert!(r.from_app(c, msg(notify(10))).is_empty());
    }

    #[test]
    fn a_call_before_the_answer_to_hello_waits_too() {
        let mut r = R::new(config());
        let c = r.new_client();
        r.from_app(c, msg(bus_call(1, "Hello", "", vec![])));
        assert!(
            r.from_app(c, msg(notify(2))).is_empty(),
            "a call sent with Hello must not reach the host"
        );
        let outs = r.from_up(c, msg(reply_to(1, ":1.5", "s", vec![Value::str(":1.5")])));
        let reg = ups(&outs, c)
            .iter()
            .map(|raw| parsed(raw))
            .find(|m| m.member.as_deref() == Some("Register"))
            .unwrap()
            .serial;
        let outs = r.from_up(
            c,
            msg(error_to(reg, ":1.5", "org.freedesktop.portal.Error.Failed")),
        );
        assert!(
            not_allowed(&outs, c, 2) && ups(&outs, c).is_empty(),
            "{outs:?}"
        );
    }

    #[test]
    fn a_call_without_an_interface_is_as_closed_as_the_interfaces() {
        let mut r = R::new(config());
        let (c, reg) = hello_pending(&mut r, 5);
        let mut m = parsed(&notify(10));
        m.interface = None;
        assert!(r.from_app(c, msg(encode_message(&m).unwrap())).is_empty());
        let outs = r.from_up(
            c,
            msg(error_to(reg, ":1.5", "org.freedesktop.portal.Error.Failed")),
        );
        assert!(not_allowed(&outs, c, 10), "{outs:?}");
        let mut m = parsed(&notify(11));
        m.interface = None;
        let outs = r.from_app(c, msg(encode_message(&m).unwrap()));
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 11),
            "{outs:?}"
        );
    }

    #[test]
    fn waiting_calls_are_bounded_in_bytes_and_carry_no_descriptors() {
        let mut r = R::new(config());
        let (c, _reg) = hello_pending(&mut r, 5);
        let big = call(
            30,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.portal.Notification",
            "AddNotification",
            "s",
            vec![Value::str(&"x".repeat(MAX_HELD_BYTES))],
        );
        assert!(not_allowed(&r.from_app(c, msg(big)), c, 30));
        let with_fd = Msg {
            raw: notify(31),
            fds: vec![()],
        };
        assert!(not_allowed(&r.from_app(c, with_fd), c, 31));
    }

    #[test]
    fn the_serial_of_register_stays_when_the_router_has_many_calls_out() {
        let mut r = R::new(Config {
            mpris_alias: Some(mpris_alias(
                &crate::space::Space::first("org.example.App").unwrap(),
            )),
            ..config()
        });
        let (c, reg) = hello_pending(&mut r, 5);
        for i in 0..40u32 {
            r.from_app(
                c,
                msg(bus_call(
                    100 + i,
                    "RequestName",
                    "su",
                    vec![
                        Value::str(&format!("org.mpris.MediaPlayer2.x{i}")),
                        Value::U32(NAME_DO_NOT_QUEUE),
                    ],
                )),
            );
        }
        assert!(r.from_app(c, msg(notify(10))).is_empty());
        let outs = r.from_up(
            c,
            msg(error_to(reg, ":1.5", "org.freedesktop.portal.Error.Failed")),
        );
        assert!(not_allowed(&outs, c, 10), "{outs:?}");
    }

    #[test]
    fn the_calls_after_a_waiting_one_wait_behind_it() {
        let mut r = R::new(config());
        let (c, reg) = hello_pending(&mut r, 5);
        let first = notify(10);
        let close = call(
            11,
            PORTAL,
            "/org/freedesktop/portal/desktop/request/1_5/t",
            "org.freedesktop.portal.Request",
            "Close",
            "",
            vec![],
        );
        assert!(r.from_app(c, msg(first.clone())).is_empty());
        assert!(
            r.from_app(c, msg(close.clone())).is_empty(),
            "an open call must not overtake the one that waits"
        );
        let outs = r.from_up(c, msg(reply_to(reg, ":1.5", "", vec![])));
        assert_eq!(unnumbered(ups(&outs, c)), unnumbered(vec![first, close]));
    }

    #[test]
    fn the_answer_to_register_is_known_by_its_number_on_the_way_up() {
        // The app has thousands of calls on their way before it waits for a portal (the table of numbers drops its oldest entry, which is the one of
        // Register): the answer is still the answer, and it is not given to the app.
        let mut r = R::new(config());
        let (c, reg) = hello_pending(&mut r, 5);
        // Calls to the bus daemon that is not asked to wait: they go up (a name that is not the app's), none is held (nothing waits yet) except the
        // portal ones, so they are bus calls here.
        let mut up = 0;
        for i in 0..(MAX_CALLS as u32 + 100) {
            let raw = bus_call(1000 + i, "NameHasOwner", "s", vec![Value::str("x.y")]);
            let outs = r.from_app(c, msg(raw));
            up += ups(&outs, c).len();
        }
        assert_eq!(up, MAX_CALLS + 100, "the calls were not held");
        assert!(r.from_app(c, msg(notify(10))).is_empty());
        let outs = r.from_up(
            c,
            msg(error_to(reg, ":1.5", "org.freedesktop.portal.Error.Failed")),
        );
        assert!(not_allowed(&outs, c, 10), "{outs:?}");
        assert_eq!(
            apps(&outs, c).len(),
            1,
            "the answer to Register is not for the app: {outs:?}"
        );
    }

    #[test]
    fn a_message_that_is_not_ours_is_passed_on_byte_for_byte() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let raw = call(
            9,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.portal.Settings",
            "ReadOne",
            "ss",
            vec![
                Value::str("org.freedesktop.appearance"),
                Value::str("color-scheme"),
            ],
        );
        let outs = r.from_app(c, msg(raw.clone()));
        assert_eq!(unnumbered(ups(&outs, c)), unnumbered(vec![raw]));
        assert_eq!(outs.len(), 1);
        // And what comes back is passed to the app unchanged.
        let back = reply_to(9, ":1.5", "s", vec![Value::str("x")]);
        let outs = r.from_up(c, msg(back.clone()));
        assert!(matches!(&outs[0], Out::App(id, m) if *id == c && m.raw == back));
    }

    #[test]
    fn the_app_cannot_register_an_identity_itself() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        for dest in [PORTAL, ":1.74"] {
            let raw = call(
                12,
                dest,
                PORTAL_PATH,
                REGISTRY_IFACE,
                "Register",
                "sa{sv}",
                vec![
                    Value::str("org.mozilla.firefox"),
                    Value::Array("{sv}".into(), vec![]),
                ],
            );
            let outs = r.from_app(c, msg(raw));
            assert!(
                ups(&outs, c).is_empty(),
                "the call reached the host: {outs:?}"
            );
            let e = &apps(&outs, c)[0];
            assert_eq!(
                (e.kind, e.error_name.as_deref()),
                (ERROR, Some("org.freedesktop.DBus.Error.AccessDenied"))
            );
        }
    }

    #[test]
    fn a_name_of_the_app_stays_in_the_app() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let (code, outs) = request(&mut r, c, 2, "com.example.Other", NAME_DO_NOT_QUEUE);
        assert_eq!(code, 1);
        assert!(
            ups(&outs, c).is_empty(),
            "a name must not be asked from the host: {outs:?}"
        );
        assert_eq!(r.local_names(), vec!["com.example.Other"]);
        // Who owns it: answered here. Another name: the host is asked.
        let outs = r.from_app(
            c,
            msg(bus_call(
                3,
                "GetNameOwner",
                "s",
                vec![Value::str("com.example.Other")],
            )),
        );
        assert_eq!(apps(&outs, c)[0].body[0], Value::str(":1.5"));
        let raw = bus_call(
            4,
            "GetNameOwner",
            "s",
            vec![Value::str("com.example.Foreign")],
        );
        let outs = r.from_app(c, msg(raw.clone()));
        assert_eq!(ups(&outs, c), vec![raw]);
        // A call to a name of the app is never sent to the host, even from another connection of the app.
        let d = connect(&mut r, 6);
        let outs = r.from_app(
            d,
            msg(call(
                5,
                "com.example.Other",
                "/x",
                "com.example.I",
                "Ping",
                "",
                vec![],
            )),
        );
        assert!(ups(&outs, d).is_empty());
        let delivered = apps(&outs, c);
        assert_eq!(delivered.len(), 1);
        assert_eq!(
            (
                delivered[0].sender.as_deref(),
                delivered[0].member.as_deref(),
                delivered[0].serial
            ),
            (Some(":1.6"), Some("Ping"), 5)
        );
        // The answer goes back to the caller by its unique name.
        let outs = r.from_app(c, msg(reply_to(5, ":1.6", "", vec![])));
        assert!(ups(&outs, c).is_empty());
        assert_eq!(apps(&outs, d)[0].sender.as_deref(), Some(":1.5"));
    }

    #[test]
    fn a_name_is_taken_once_and_queued_and_released() {
        let mut r = R::new(config());
        let (a, b) = (connect(&mut r, 5), connect(&mut r, 6));
        assert_eq!(request(&mut r, a, 2, "org.example.App", 0).0, 1);
        assert_eq!(
            request(&mut r, b, 2, "org.example.App", NAME_DO_NOT_QUEUE).0,
            3,
            "single instance: the second copy is refused"
        );
        assert_eq!(request(&mut r, a, 3, "org.example.App", 0).0, 4);
        assert_eq!(request(&mut r, b, 3, "org.example.App", 0).0, 2, "queued");
        // The owner goes: the next one gets the name.
        let outs = r.client_gone(a);
        let got = apps(&outs, b);
        assert!(
            got.iter()
                .any(|m| m.member.as_deref() == Some("NameAcquired")
                    && m.body[0] == Value::str("org.example.App")),
            "{got:?}"
        );
        let outs = r.from_app(
            b,
            msg(bus_call(
                4,
                "GetNameOwner",
                "s",
                vec![Value::str("org.example.App")],
            )),
        );
        assert_eq!(apps(&outs, b)[0].body[0], Value::str(":1.6"));
        // The last one goes: the name is free and nothing is left.
        r.client_gone(b);
        assert!(r.local_names().is_empty());
        assert_eq!(r.client_count(), 0);
    }

    #[test]
    fn replacing_an_owner_that_allows_it() {
        let mut r = R::new(config());
        let (a, b) = (connect(&mut r, 5), connect(&mut r, 6));
        assert_eq!(
            request(&mut r, a, 2, "org.example.R", NAME_ALLOW_REPLACEMENT).0,
            1
        );
        let (code, outs) = request(&mut r, b, 2, "org.example.R", NAME_REPLACE_EXISTING);
        assert_eq!(code, 1);
        assert!(apps(&outs, a)
            .iter()
            .any(|m| m.member.as_deref() == Some("NameLost")));
        // The old owner stays in the queue (it did not say do-not-queue).
        let outs = r.client_gone(b);
        assert!(apps(&outs, a)
            .iter()
            .any(|m| m.member.as_deref() == Some("NameAcquired")));
        // Without the permission to be replaced: refused, queued or not.
        let (c, d) = (connect(&mut r, 7), connect(&mut r, 8));
        assert_eq!(request(&mut r, c, 2, "org.example.S", 0).0, 1);
        assert_eq!(
            request(
                &mut r,
                d,
                2,
                "org.example.S",
                NAME_REPLACE_EXISTING | NAME_DO_NOT_QUEUE
            )
            .0,
            3
        );
    }

    #[test]
    fn match_rules_decide_what_other_connections_of_the_app_get() {
        let mut r = R::new(config());
        let (a, b) = (connect(&mut r, 5), connect(&mut r, 6));
        let add = bus_call(
            2,
            "AddMatch",
            "s",
            vec![Value::str(
                "type='signal',interface='com.example.I',member='Changed',arg0='yes'",
            )],
        );
        let outs = r.from_app(b, msg(add.clone()));
        assert_eq!(
            unnumbered(ups(&outs, b)),
            unnumbered(vec![add]),
            "the host gets the rule too"
        );
        let hit = signal(
            3,
            "/x",
            "com.example.I",
            "Changed",
            "s",
            vec![Value::str("yes")],
        );
        let miss = signal(
            4,
            "/x",
            "com.example.I",
            "Changed",
            "s",
            vec![Value::str("no")],
        );
        let other = signal(
            5,
            "/x",
            "com.example.J",
            "Changed",
            "s",
            vec![Value::str("yes")],
        );
        let outs = r.from_app(a, msg(hit.clone()));
        assert_eq!(apps(&outs, b).len(), 1);
        assert_eq!(apps(&outs, b)[0].sender.as_deref(), Some(":1.5"));
        assert_eq!(
            unnumbered(ups(&outs, a)),
            unnumbered(vec![hit]),
            "a broadcast also goes to the host, which filters it"
        );
        for raw in [miss, other] {
            let outs = r.from_app(a, msg(raw));
            assert!(apps(&outs, b).is_empty());
        }
        // A rule that was removed does not match any more.
        r.from_app(
            b,
            msg(bus_call(
                6,
                "RemoveMatch",
                "s",
                vec![Value::str(
                    "type='signal',interface='com.example.I',member='Changed',arg0='yes'",
                )],
            )),
        );
        let outs = r.from_app(
            a,
            msg(signal(
                7,
                "/x",
                "com.example.I",
                "Changed",
                "s",
                vec![Value::str("yes")],
            )),
        );
        assert!(apps(&outs, b).is_empty());
    }

    #[test]
    fn name_changes_reach_the_connections_that_watch_for_them() {
        let mut r = R::new(config());
        let (a, b) = (connect(&mut r, 5), connect(&mut r, 6));
        r.from_app(b, msg(bus_call(2, "AddMatch", "s", vec![Value::str("type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0namespace='org.example'")])));
        let (_, outs) = request(&mut r, a, 2, "org.example.App", 0);
        let seen: Vec<Message> = apps(&outs, b)
            .into_iter()
            .filter(|m| m.member.as_deref() == Some("NameOwnerChanged"))
            .collect();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].body,
            vec![
                Value::str("org.example.App"),
                Value::str(""),
                Value::str(":1.5")
            ]
        );
        let (_, outs) = request(&mut r, a, 3, "com.other.X", 0);
        assert!(
            apps(&outs, b)
                .iter()
                .all(|m| m.member.as_deref() != Some("NameOwnerChanged")),
            "outside the namespace"
        );
        let outs = r.client_gone(a);
        assert!(apps(&outs, b).iter().any(
            |m| m.member.as_deref() == Some("NameOwnerChanged") && m.body[2] == Value::str("")
        ));
    }

    #[test]
    fn a_media_player_name_gets_an_alias_on_the_host() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let (code, outs) = request(
            &mut r,
            c,
            2,
            "org.mpris.MediaPlayer2.vlc",
            NAME_DO_NOT_QUEUE,
        );
        assert_eq!(code, 1);
        let u = ups(&outs, c);
        assert_eq!(u.len(), 1, "one call to the host");
        let m = parsed(&u[0]);
        assert_eq!(
            (m.destination.as_deref(), m.member.as_deref()),
            (Some(BUS), Some("RequestName"))
        );
        assert_eq!(
            m.body[0],
            Value::str("org.mpris.MediaPlayer2.panpak.org_example_App")
        );
        assert_eq!(m.body[1], Value::U32(NAME_DO_NOT_QUEUE));
        // The answer from the host is not for the app.
        let outs = r.from_up(c, msg(reply_to(m.serial, ":1.5", "u", vec![Value::U32(1)])));
        assert!(apps(&outs, c).is_empty());
        // A second name of the same family, or a name of another family: no second alias / none.
        let (_, outs) = request(&mut r, c, 3, "com.example.Plain", 0);
        assert!(ups(&outs, c).is_empty());
        // Without the permission there is no alias.
        let mut r2 = R::new(Config {
            mpris_alias: None,
            ..config()
        });
        let c2 = connect(&mut r2, 5);
        let (_, outs) = request(&mut r2, c2, 2, "org.mpris.MediaPlayer2.vlc", 0);
        assert!(ups(&outs, c2).is_empty());
    }

    #[test]
    fn serials_toward_the_host_grow_and_replies_get_the_number_of_the_sender() {
        // xdg-dbus-proxy 0.1.5 closes a connection whose serials do not grow; the router's own messages (the identity, the owner of the portal) come between the app's.
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let mut last = 0;
        let mut ups_seen = Vec::new();
        for (serial, member) in [(2u32, "Ping"), (3, "Ping"), (9, "Ping")] {
            let raw = call(
                serial,
                "org.example.Other",
                "/",
                "org.freedesktop.DBus.Peer",
                member,
                "",
                vec![],
            );
            for raw in ups(&r.from_app(c, msg(raw)), c) {
                let m = parsed(&raw);
                assert!(m.serial > last, "serial {} after {last}", m.serial);
                last = m.serial;
                ups_seen.push((serial, m.serial));
            }
        }
        // The reply to the call the app numbered 9 comes back with the router's number and reaches the app with 9.
        let (_, up9) = *ups_seen.last().unwrap();
        let outs = r.from_up(c, msg(reply_to(up9, ":1.5", "", vec![])));
        let got = apps(&outs, c);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].reply_serial, Some(9));
    }

    #[test]
    fn the_version_of_openuri_is_answered_and_nothing_else_of_the_portal() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        for (member, sig, args) in [
            (
                "Get",
                "ss",
                vec![Value::str(OPENURI_IFACE), Value::str("version")],
            ),
            ("GetAll", "s", vec![Value::str(OPENURI_IFACE)]),
        ] {
            let raw = call(
                30,
                PORTAL,
                PORTAL_PATH,
                "org.freedesktop.DBus.Properties",
                member,
                sig,
                args,
            );
            let outs = r.from_app(c, msg(raw));
            assert!(
                outs.iter().all(|o| !matches!(o, Out::Up(..))),
                "{member}: {outs:?}"
            );
            assert_eq!(apps(&outs, c).len(), 1, "{member}");
        }
        // An open interface (Settings): the properties go to the host, which answers them.
        let raw = call(
            31,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            "ss",
            vec![Value::str(SETTINGS_IFACE), Value::str("version")],
        );
        let outs = r.from_app(c, msg(raw));
        assert!(outs.iter().any(|o| matches!(o, Out::Up(..))), "{outs:?}");
        assert!(!not_allowed(&outs, c, 31), "{outs:?}");
        // A property of OpenURI other than version: the router refuses it and it never reaches the host (OpenURI properties are answered here).
        let raw = call(
            32,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            "ss",
            vec![Value::str(OPENURI_IFACE), Value::str("other")],
        );
        let outs = r.from_app(c, msg(raw));
        assert!(ups(&outs, c).is_empty(), "{outs:?}");
        assert!(not_allowed(&outs, c, 32), "{outs:?}");
    }

    #[test]
    fn print_and_screencast_reach_the_host_for_an_app_with_identity() {
        let mut r = R::new(config());
        let c = registered(&mut r, 5);
        for iface in [PRINT_IFACE, SCREENCAST_IFACE] {
            let raw = call(
                10,
                PORTAL,
                PORTAL_PATH,
                iface,
                "CreateSession",
                "a{sv}",
                vec![Value::Array("{sv}".into(), vec![])],
            );
            let outs = r.from_app(c, msg(raw));
            assert!(!ups(&outs, c).is_empty(), "{iface}: forwarded to the host");
            assert!(!not_allowed(&outs, c, 10), "{iface}");
        }
    }

    #[test]
    fn the_properties_of_print_and_screencast_need_the_identity() {
        // Pending: the call waits for the answer to Register.
        let mut r = R::new(config());
        let (c, reg) = hello_pending(&mut r, 5);
        let outs = r.from_app(c, msg(prop_get(30, PRINT_IFACE)));
        assert!(
            ups(&outs, c).is_empty() && apps(&outs, c).is_empty(),
            "held: {outs:?}"
        );
        // The portal accepts the identity: the held call then goes to the host.
        let outs = r.from_up(c, msg(reply_to(reg, ":1.5", "", vec![])));
        assert!(
            ups(&outs, c)
                .iter()
                .any(|raw| parsed(raw).member.as_deref() == Some("Get")),
            "the held properties call is sent on: {outs:?}"
        );
        // Registered: ScreenCast properties go straight to the host.
        let outs = r.from_app(c, msg(prop_get(31, SCREENCAST_IFACE)));
        assert!(
            !ups(&outs, c).is_empty() && !not_allowed(&outs, c, 31),
            "{outs:?}"
        );
    }

    #[test]
    fn the_camera_is_open_only_when_the_config_lists_it_and_needs_the_identity() {
        let with_camera = || {
            let mut cfg = config();
            cfg.portal_open.insert(CAMERA_IFACE.into());
            cfg
        };
        // With the category: the properties and the calls reach the host once the portal knows the app.
        let mut r = R::new(with_camera());
        let c = registered(&mut r, 5);
        let outs = r.from_app(c, msg(prop_get(30, CAMERA_IFACE)));
        assert!(
            !ups(&outs, c).is_empty() && !not_allowed(&outs, c, 30),
            "{outs:?}"
        );
        // Without it (the config of every other app): the router refuses the properties itself.
        let mut r = R::new(config());
        let c = registered(&mut r, 5);
        let outs = r.from_app(c, msg(prop_get(31, CAMERA_IFACE)));
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 31),
            "{outs:?}"
        );
        // With the category but an identity the portal refused: closed, as for every portal outside OPEN_WITHOUT_IDENTITY.
        let mut r = R::new(with_camera());
        let (c, reg) = hello_pending(&mut r, 5);
        r.from_up(
            c,
            msg(error_to(reg, ":1.5", "org.freedesktop.portal.Error.Failed")),
        );
        let outs = r.from_app(c, msg(prop_get(32, CAMERA_IFACE)));
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 32),
            "{outs:?}"
        );
        let access = call(
            33,
            PORTAL,
            PORTAL_PATH,
            CAMERA_IFACE,
            "AccessCamera",
            "a{sv}",
            vec![Value::Array("{sv}".into(), vec![])],
        );
        let outs = r.from_app(c, msg(access));
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 33),
            "{outs:?}"
        );
    }

    #[test]
    fn a_refused_identity_refuses_the_properties_of_print() {
        let mut r = R::new(config());
        let (c, reg) = hello_pending(&mut r, 5);
        r.from_up(
            c,
            msg(error_to(reg, ":1.5", "org.freedesktop.portal.Error.Failed")),
        );
        let outs = r.from_app(c, msg(prop_get(30, PRINT_IFACE)));
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 30),
            "{outs:?}"
        );
    }

    #[test]
    fn set_and_malformed_properties_on_the_portal_are_refused() {
        let mut r = R::new(config());
        let c = registered(&mut r, 5);
        // Set is never answered.
        let set = call(
            30,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.DBus.Properties",
            "Set",
            "ssv",
            vec![
                Value::str(SETTINGS_IFACE),
                Value::str("x"),
                Value::variant(Value::U32(1)),
            ],
        );
        let outs = r.from_app(c, msg(set));
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 30),
            "set: {outs:?}"
        );
        // A signature that is not the one of Get.
        let bad_sig = call(
            31,
            PORTAL,
            PORTAL_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            "s",
            vec![Value::str(SETTINGS_IFACE)],
        );
        let outs = r.from_app(c, msg(bad_sig));
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 31),
            "signature: {outs:?}"
        );
        // An empty interface name.
        let outs = r.from_app(c, msg(prop_get(32, "")));
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 32),
            "empty interface: {outs:?}"
        );
        // No interface field, member Get.
        let mut m = parsed(&prop_get(33, SETTINGS_IFACE));
        m.interface = None;
        let outs = r.from_app(c, msg(encode_message(&m).unwrap()));
        assert!(
            ups(&outs, c).is_empty() && not_allowed(&outs, c, 33),
            "no interface field: {outs:?}"
        );
    }

    /// The handle has the token of the app up to `MAX_TOKEN` bytes; for a longer one it is ours, and nothing long is kept while the address waits.
    #[test]
    fn a_long_token_of_an_address_is_not_kept() {
        for (long, ours) in [(MAX_TOKEN, false), (MAX_TOKEN + 1, true)] {
            let mut r = R::new(config());
            let c = connect(&mut r, 5);
            let token = "t".repeat(long);
            let opts = vec![Value::Entry(
                Box::new(Value::str("handle_token")),
                Box::new(Value::variant(Value::str(&token))),
            )];
            let args = vec![
                Value::str(""),
                Value::str("https://example.org/a"),
                Value::Array("{sv}".into(), opts),
            ];
            let raw = call(
                20,
                PORTAL,
                PORTAL_PATH,
                OPENURI_IFACE,
                "OpenURI",
                "ssa{sv}",
                args,
            );
            r.from_app(c, msg(raw));
            let handle = &r.opens.values().next().expect("no address waits").2;
            let end = if ours {
                "/panpak20".into()
            } else {
                format!("/{token}")
            };
            assert!(handle.ends_with(&end), "{long}: {handle}");
        }
    }

    #[test]
    fn links_go_to_the_opener_and_the_app_is_told_the_truth() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let opts = Value::Array(
            "{sv}".into(),
            vec![Value::Entry(
                Box::new(Value::str("handle_token")),
                Box::new(Value::variant(Value::str("tk1"))),
            )],
        );
        let raw = call(
            20,
            PORTAL,
            PORTAL_PATH,
            OPENURI_IFACE,
            "OpenURI",
            "ssa{sv}",
            vec![
                Value::str(""),
                Value::str("https://example.org/a"),
                opts.clone(),
            ],
        );
        let outs = r.from_app(c, msg(raw));
        assert!(ups(&outs, c).is_empty(), "OpenURI is not the portal's here");
        let Some(Out::Open { token, uri, client }) = outs.into_iter().next() else {
            panic!("no Open")
        };
        assert_eq!((client, uri.as_str()), (c, "https://example.org/a"));
        let outs = r.open_done(token, Ok(()));
        let got = apps(&outs, c);
        assert_eq!(got[0].kind, RETURN);
        assert_eq!(
            got[0].sender.as_deref(),
            Some(":1.74"),
            "answers carry the unique name of the portal's owner"
        );
        assert_eq!(got[1].sender.as_deref(), Some(":1.74"));
        assert_eq!(
            got[0].body[0],
            Value::Path("/org/freedesktop/portal/desktop/request/1_5/tk1".into())
        );
        assert_eq!(
            (got[1].member.as_deref(), got[1].path.as_deref()),
            (
                Some("Response"),
                Some("/org/freedesktop/portal/desktop/request/1_5/tk1")
            )
        );
        assert_eq!(got[1].body[0], Value::U32(0));
        // A refusal: the code is 2 and the reason is logged.
        let raw = call(
            21,
            PORTAL,
            PORTAL_PATH,
            OPENURI_IFACE,
            "OpenURI",
            "ssa{sv}",
            vec![Value::str(""), Value::str("file:///etc/passwd"), opts],
        );
        let outs = r.from_app(c, msg(raw));
        let Some(Out::Open { token, .. }) = outs.into_iter().next() else {
            panic!()
        };
        let outs = r.open_done(token, Err("scheme file is not allowed".into()));
        assert_eq!(apps(&outs, c)[1].body[0], Value::U32(2));
        assert!(outs
            .iter()
            .any(|o| matches!(o, Out::Log(l) if l.contains("not allowed"))));
        // The other calls of the interface are not served.
        let raw = call(
            22,
            PORTAL,
            PORTAL_PATH,
            OPENURI_IFACE,
            "OpenFile",
            "sha{sv}",
            vec![
                Value::str(""),
                Value::Fd(0),
                Value::Array("{sv}".into(), vec![]),
            ],
        );
        let mut x = msg(raw);
        x.fds.push(());
        let outs = r.from_app(c, x);
        assert_eq!(
            apps(&outs, c)[0].error_name.as_deref(),
            Some("org.freedesktop.DBus.Error.NotSupported")
        );
        // With OpenURI not served by the router the call goes to the host unchanged.
        let mut r2 = R::new(Config {
            open_uri: false,
            ..config()
        });
        let c2 = connect(&mut r2, 5);
        let raw = call(
            23,
            PORTAL,
            PORTAL_PATH,
            OPENURI_IFACE,
            "OpenURI",
            "ssa{sv}",
            vec![
                Value::str(""),
                Value::str("https://example.org"),
                Value::Array("{sv}".into(), vec![]),
            ],
        );
        assert_eq!(
            unnumbered(ups(&r2.from_app(c2, msg(raw.clone())), c2)),
            unnumbered(vec![raw])
        );
    }

    fn chooser_call(
        r: &mut R,
        c: ClientId,
        serial: u32,
        member: &str,
        token: &str,
    ) -> Vec<Out<()>> {
        let opts = Value::Array(
            "{sv}".into(),
            vec![Value::Entry(
                Box::new(Value::str("handle_token")),
                Box::new(Value::variant(Value::str(token))),
            )],
        );
        let raw = call(
            serial,
            PORTAL,
            PORTAL_PATH,
            crate::filechooser::IFACE,
            member,
            "ssa{sv}",
            vec![Value::str("x11:1a2b"), Value::str("Open"), opts],
        );
        r.from_app(c, msg(raw))
    }

    fn dict(uris: &[&str]) -> Value {
        crate::filechooser::result_dict(
            &uris.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
            &[],
        )
    }

    #[test]
    fn the_version_of_the_file_chooser_is_answered_when_it_is_served() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let args = vec![Value::str(crate::filechooser::IFACE), Value::str("version")];
        let outs = r.from_app(
            c,
            msg(call(
                30,
                PORTAL,
                PORTAL_PATH,
                "org.freedesktop.DBus.Properties",
                "Get",
                "ss",
                args.clone(),
            )),
        );
        assert!(ups(&outs, c).is_empty());
        assert_eq!(
            apps(&outs, c)[0].body[0],
            Value::Variant(Box::new(Value::U32(4)))
        );
        // Another interface of the portal is the host's business.
        let other = vec![
            Value::str("org.freedesktop.portal.Settings"),
            Value::str("version"),
        ];
        assert_eq!(
            ups(
                &r.from_app(
                    c,
                    msg(call(
                        31,
                        PORTAL,
                        PORTAL_PATH,
                        "org.freedesktop.DBus.Properties",
                        "Get",
                        "ss",
                        other
                    ))
                ),
                c
            )
            .len(),
            1
        );
        // Not served: the router refuses the call, and it never reaches the host (so GTK cannot be steered to the host's file chooser, KL-7).
        let mut r2 = R::new(Config {
            file_chooser: None,
            ..config()
        });
        let c2 = connect(&mut r2, 5);
        let outs = r2.from_app(
            c2,
            msg(call(
                32,
                PORTAL,
                PORTAL_PATH,
                "org.freedesktop.DBus.Properties",
                "Get",
                "ss",
                args,
            )),
        );
        assert!(ups(&outs, c2).is_empty(), "{outs:?}");
        assert!(not_allowed(&outs, c2, 32), "{outs:?}");
    }

    #[test]
    fn a_file_dialog_gets_its_handle_at_once_and_its_answer_later() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let outs = chooser_call(&mut r, c, 40, "OpenFile", "tk7");
        assert!(
            ups(&outs, c).is_empty(),
            "the dialog is not the portal's here"
        );
        let got = apps(&outs, c);
        assert_eq!(got.len(), 1, "only the handle until the user has chosen");
        assert_eq!(
            (got[0].kind, got[0].sender.as_deref()),
            (RETURN, Some(":1.74"))
        );
        assert_eq!(
            got[0].body[0],
            Value::Path("/org/freedesktop/portal/desktop/request/1_5/tk7".into())
        );
        let Some(Out::Choose {
            token,
            client,
            call: raw,
        }) = outs.into_iter().find(|o| matches!(o, Out::Choose { .. }))
        else {
            panic!("no Choose")
        };
        assert_eq!(client, c);
        assert_eq!(
            parse_message(&raw, 0, &Limits::default())
                .unwrap()
                .member
                .as_deref(),
            Some("OpenFile")
        );
        let outs = r.choose_done(
            token,
            0,
            Some(dict(&["file:///run/user/1000/doc/ab12/a.txt"])),
        );
        let sig = &apps(&outs, c)[0];
        assert_eq!(
            (sig.member.as_deref(), sig.path.as_deref()),
            (
                Some("Response"),
                Some("/org/freedesktop/portal/desktop/request/1_5/tk7")
            )
        );
        assert_eq!(sig.body[0], Value::U32(0));
        let Value::Array(_, e) = &sig.body[1] else {
            panic!()
        };
        assert_eq!(e.len(), 1);
        // The user closed the dialog: 1, no files.
        let outs = chooser_call(&mut r, c, 41, "SaveFile", "tk8");
        let Some(Out::Choose { token, .. }) =
            outs.into_iter().find(|o| matches!(o, Out::Choose { .. }))
        else {
            panic!()
        };
        let sig = apps(&r.choose_done(token, 1, None), c).remove(0);
        assert_eq!(
            (sig.body[0].clone(), sig.body[1].clone()),
            (Value::U32(1), crate::filechooser::result_dict(&[], &[]))
        );
    }

    /// Whatever the actor says went wrong (2, or a code that does not exist), the app is told "cancelled" with an empty dictionary, never 2 and never a
    /// dictionary: this is what GTK 4.18 handles (it crashed on 2 with an empty dictionary for a Save, found on the VM).
    #[test]
    fn a_dialog_that_gave_no_file_is_answered_as_cancelled_whatever_the_reason() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        for (i, code) in [1u32, 2, 3, 99].into_iter().enumerate() {
            let outs = chooser_call(&mut r, c, 70 + i as u32, "SaveFile", &format!("c{i}"));
            let Some(Out::Choose { token, .. }) =
                outs.into_iter().find(|o| matches!(o, Out::Choose { .. }))
            else {
                panic!()
            };
            let sig = apps(&r.choose_done(token, code, None), c).remove(0);
            assert_eq!(
                (sig.body[0].clone(), sig.body[1].clone()),
                (Value::U32(1), crate::filechooser::result_dict(&[], &[])),
                "code {code}"
            );
        }
    }

    /// The call GNOME sends for Ctrl+S in a new document, with the real handle of the window (see `filechooser::tests`): the router hands it to the actor.
    #[test]
    fn the_save_call_of_gnome_with_its_real_handle_reaches_the_actor() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let opts = Value::Array(
            "{sv}".into(),
            vec![
                Value::Entry(
                    Box::new(Value::str("handle_token")),
                    Box::new(Value::variant(Value::str("gtk94249923"))),
                ),
                Value::Entry(
                    Box::new(Value::str("current_name")),
                    Box::new(Value::variant(Value::str(""))),
                ),
            ],
        );
        let raw = call(
            80,
            PORTAL,
            PORTAL_PATH,
            crate::filechooser::IFACE,
            "SaveFile",
            "ssa{sv}",
            vec![
                Value::str("wayland:WR59{Q`_1R>B nNso%~-Y8FWc1!a)gD~"),
                Value::str("Salva un file"),
                opts,
            ],
        );
        let outs = r.from_app(c, msg(raw));
        let Some(Out::Choose { call: sent, .. }) =
            outs.into_iter().find(|o| matches!(o, Out::Choose { .. }))
        else {
            panic!("not handed to the actor")
        };
        let parsed = crate::filechooser::parse_call(&sent, "/run/user/1000/doc/").unwrap();
        assert_eq!(parsed.parent, "wayland:WR59{Q`_1R>B nNso%~-Y8FWc1!a)gD~");
    }

    /// The largest call goes to the actor as it is; one byte more, and the actor gets the word for it, with the handle given to the app as for any dialog.
    #[test]
    fn a_call_that_is_too_large_is_told_to_the_actor() {
        use crate::filechooser::{MAX_CALL, TOO_LARGE};
        for (n, large) in [
            (MAX_CALL - 1, false),
            (MAX_CALL, false),
            (MAX_CALL + 1, true),
        ] {
            let mut r = R::new(config());
            let c = connect(&mut r, 5);
            let filled = |k: usize| {
                let pad = Value::Entry(
                    Box::new(Value::str("pad")),
                    Box::new(Value::variant(Value::str(&"x".repeat(k)))),
                );
                let opts = Value::Array("{sv}".into(), vec![pad]);
                let body = vec![Value::str(""), Value::str("Open"), opts];
                let iface = crate::filechooser::IFACE;
                call(40, PORTAL, PORTAL_PATH, iface, "OpenFile", "ssa{sv}", body)
            };
            let raw = filled(n - filled(0).len());
            assert_eq!(raw.len(), n);
            let outs = r.from_app(c, msg(raw.clone()));
            assert!(matches!(apps(&outs, c)[0].body[0], Value::Path(_)));
            let (_, got) = choose_of(outs).unwrap();
            assert!(got == if large { TOO_LARGE.to_vec() } else { raw }, "{n}");
        }
    }

    fn choose_of(outs: Vec<Out<()>>) -> Option<(u64, Vec<u8>)> {
        outs.into_iter().find_map(|o| {
            if let Out::Choose { token, call, .. } = o {
                Some((token, call))
            } else {
                None
            }
        })
    }

    fn close_call(serial: u32, handle_token: &str) -> Vec<u8> {
        call(
            serial,
            PORTAL,
            &format!("/org/freedesktop/portal/desktop/request/1_5/{handle_token}"),
            "org.freedesktop.portal.Request",
            "Close",
            "",
            vec![],
        )
    }

    #[test]
    fn a_second_dialog_waits_for_the_first_and_only_one_may_wait() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let (t1, _) = choose_of(chooser_call(&mut r, c, 50, "OpenFile", "a1"))
            .expect("the first goes to the actor");
        // The second: its handle at once, nothing to the actor, no answer yet.
        let outs = chooser_call(&mut r, c, 51, "SaveFile", "a2");
        assert!(!outs.iter().any(|o| matches!(o, Out::Choose { .. })));
        let got = apps(&outs, c);
        assert_eq!(
            (got.len(), got[0].kind),
            (1, RETURN),
            "only the handle: the request waits"
        );
        // The third: the handle, and "cancelled" at once (one may wait).
        let outs = chooser_call(&mut r, c, 52, "OpenFile", "a3");
        assert!(!outs.iter().any(|o| matches!(o, Out::Choose { .. })));
        let got = apps(&outs, c);
        assert_eq!(
            (
                got[0].kind,
                got[1].member.as_deref(),
                got[1].body[0].clone()
            ),
            (RETURN, Some("Response"), Value::U32(1))
        );
        // The first ends: its answer, and the second goes to the actor with its own call and a new token.
        let outs = r.choose_done(t1, 0, Some(dict(&["file:///run/user/1000/doc/ab12/a.txt"])));
        assert_eq!(apps(&outs, c)[0].body[0], Value::U32(0));
        let (t2, raw) = choose_of(outs).expect("the waiting dialog starts");
        assert_ne!(t1, t2);
        assert_eq!(
            parse_message(&raw, 0, &Limits::default())
                .unwrap()
                .member
                .as_deref(),
            Some("SaveFile")
        );
        // And the answer of the second reaches the handle of the second.
        let sig = apps(&r.choose_done(t2, 1, None), c).remove(0);
        assert_eq!(
            (sig.path.as_deref(), sig.body[0].clone()),
            (
                Some("/org/freedesktop/portal/desktop/request/1_5/a2"),
                Value::U32(1)
            )
        );
        // Nothing is left: the next one goes straight to the actor.
        assert!(choose_of(chooser_call(&mut r, c, 53, "OpenFile", "a4")).is_some());
    }

    #[test]
    fn the_files_of_a_dialog_come_in_parts_and_have_a_ceiling() {
        let filter = (
            "current_filter".to_string(),
            Value::Struct(vec![Value::str("All"), Value::Array("(us)".into(), vec![])]),
        );
        let part = |from: usize, n: usize, last: bool| {
            let uris: Vec<_> = (from..from + n)
                .map(|i| format!("file:///run/user/1000/doc/d{i}/f{i}"))
                .collect();
            let rest = if last { vec![filter.clone()] } else { vec![] };
            crate::filechooser::result_dict(&uris, &rest)
        };
        let more = crate::filechooser::PART;
        for n in [65usize, 100, 1000, 4096, 4097] {
            let mut r = R::new(config());
            let c = connect(&mut r, 5);
            let (t, _) = choose_of(chooser_call(&mut r, c, 50, "OpenFile", "a1")).unwrap();
            let (mut at, mut got) = (0, Vec::new());
            while n - at > 64 {
                got.extend(apps(&r.choose_done(t, more, Some(part(at, 64, false))), c));
                at += 64;
            }
            assert!(got.is_empty(), "{n}: a part is no answer");
            got.extend(apps(&r.choose_done(t, 0, Some(part(at, n - at, true))), c));
            assert_eq!(got.len(), 1, "{n}");
            if n > crate::chooserhost::MAX_AT_ONCE {
                assert_eq!(got[0].body[0], Value::U32(1), "{n}");
                continue;
            }
            assert_eq!(got[0].body, vec![Value::U32(0), part(0, n, true)], "{n}");
            // The next dialog of the app is served.
            assert!(choose_of(chooser_call(&mut r, c, 51, "OpenFile", "a2")).is_some());
        }
        // A part that is not valid ends the dialog, and what comes after it is dropped.
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let (t, _) = choose_of(chooser_call(&mut r, c, 50, "OpenFile", "a1")).unwrap();
        let got = apps(&r.choose_done(t, more, Some(part(0, 65, false))), c);
        assert_eq!(got[0].body[0], Value::U32(1));
        assert!(apps(&r.choose_done(t, 0, Some(part(0, 1, true))), c).is_empty());
    }

    #[test]
    fn a_closed_request_is_not_answered_and_a_closed_waiting_request_leaves_the_queue() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let (t1, _) = choose_of(chooser_call(&mut r, c, 60, "OpenFile", "a1")).unwrap();
        assert!(choose_of(chooser_call(&mut r, c, 61, "OpenFile", "a2")).is_none());
        // The app closes the request that waits: the call is answered, it is never shown, and the next one may wait again.
        let outs = r.from_app(c, msg(close_call(62, "a2")));
        assert_eq!(apps(&outs, c)[0].kind, RETURN);
        assert!(ups(&outs, c).is_empty() && !outs.iter().any(|o| matches!(o, Out::Choose { .. })));
        assert!(
            choose_of(chooser_call(&mut r, c, 63, "OpenFile", "a3")).is_none(),
            "it waits (and does not start)"
        );
        // The first ends: the one that waits is a3, not a2.
        let (t3, raw) = choose_of(r.choose_done(t1, 1, None)).expect("a3 starts");
        let m = parse_message(&raw, 0, &Limits::default()).unwrap();
        assert!(
            matches!(&m.body[2], Value::Array(_, e) if e.iter().any(|x| matches!(x, Value::Entry(_, v) if matches!(&**v, Value::Variant(i) if **i == Value::str("a3")))))
        ); // the handle token of a3
           // The app closes the open dialog while one waits: the call is answered, the result that comes later is dropped, and the waiting one starts.
        assert!(choose_of(chooser_call(&mut r, c, 64, "OpenFile", "a5")).is_none());
        let outs = r.from_app(c, msg(close_call(65, "a3")));
        assert_eq!(apps(&outs, c)[0].kind, RETURN);
        let (t5, _) = choose_of(outs).expect("a5 starts when a3 is closed");
        assert!(
            r.choose_done(t3, 0, Some(dict(&["file:///x"]))).is_empty(),
            "the result of a closed dialog is dropped"
        );
        // The connection ends while one waits: nothing goes to the actor for it.
        assert!(choose_of(chooser_call(&mut r, c, 66, "OpenFile", "a6")).is_none());
        r.client_gone(c);
        assert!(r.choose_done(t5, 0, Some(dict(&["file:///x"]))).is_empty());
        // A Close for something else goes to the host.
        let c2 = connect(&mut r, 6);
        let other = call(
            67,
            PORTAL,
            "/org/freedesktop/portal/desktop/request/1_6/zz",
            "org.freedesktop.portal.Request",
            "Close",
            "",
            vec![],
        );
        assert_eq!(ups(&r.from_app(c2, msg(other)), c2).len(), 1);
    }

    #[test]
    fn a_bad_call_or_a_bad_answer_never_reaches_the_app_as_files() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        // Wrong arguments.
        let raw = call(
            60,
            PORTAL,
            PORTAL_PATH,
            crate::filechooser::IFACE,
            "OpenFile",
            "s",
            vec![Value::str("x")],
        );
        assert_eq!(
            apps(&r.from_app(c, msg(raw)), c)[0].error_name.as_deref(),
            Some("org.freedesktop.DBus.Error.InvalidArgs")
        );
        // A method the router does not serve.
        let raw = call(
            61,
            PORTAL,
            PORTAL_PATH,
            crate::filechooser::IFACE,
            "Other",
            "ssa{sv}",
            vec![
                Value::str(""),
                Value::str(""),
                Value::Array("{sv}".into(), vec![]),
            ],
        );
        assert_eq!(
            apps(&r.from_app(c, msg(raw)), c)[0].error_name.as_deref(),
            Some("org.freedesktop.DBus.Error.NotSupported")
        );
        // An answer with a key the router does not know, or too many files, is Response 1 (cancelled): GTK does not survive a 2 with an empty dictionary.
        let outs = chooser_call(&mut r, c, 62, "OpenFile", "b1");
        let Some(Out::Choose { token, .. }) =
            outs.into_iter().find(|o| matches!(o, Out::Choose { .. }))
        else {
            panic!()
        };
        let evil = Value::Array(
            "{sv}".into(),
            vec![
                Value::Entry(
                    Box::new(Value::str("uris")),
                    Box::new(Value::variant(Value::Array("s".into(), vec![]))),
                ),
                Value::Entry(
                    Box::new(Value::str("writable")),
                    Box::new(Value::variant(Value::Bool(true))),
                ),
            ],
        );
        let outs = r.choose_done(token, 0, Some(evil));
        assert_eq!(apps(&outs, c)[0].body[0], Value::U32(1));
        let outs = chooser_call(&mut r, c, 63, "OpenFile", "b2");
        let Some(Out::Choose { token, .. }) =
            outs.into_iter().find(|o| matches!(o, Out::Choose { .. }))
        else {
            panic!()
        };
        let many: Vec<String> = (0..65).map(|i| format!("file:///x/{i}")).collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(
            apps(&r.choose_done(token, 0, Some(dict(&refs))), c)[0].body[0],
            Value::U32(1)
        );
        // A success without a dictionary is not a success.
        let outs = chooser_call(&mut r, c, 64, "SaveFile", "b3");
        let Some(Out::Choose { token, .. }) =
            outs.into_iter().find(|o| matches!(o, Out::Choose { .. }))
        else {
            panic!()
        };
        assert_eq!(
            apps(&r.choose_done(token, 0, None), c)[0].body[0],
            Value::U32(1)
        );
        // A connection that went away takes its dialog with it.
        let outs = chooser_call(&mut r, c, 65, "OpenFile", "b4");
        let Some(Out::Choose { token, .. }) =
            outs.into_iter().find(|o| matches!(o, Out::Choose { .. }))
        else {
            panic!()
        };
        r.client_gone(c);
        assert!(r
            .choose_done(token, 0, Some(dict(&["file:///x"])))
            .is_empty());
    }

    #[test]
    fn a_message_that_is_not_dbus_ends_the_connection() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        for bad in [vec![0u8; 3], vec![b'x'; 40], {
            let mut v = bus_call(2, "ListNames", "", vec![]);
            v[0] = b'B';
            v
        }] {
            let outs = r.from_app(c, msg(bad));
            assert!(matches!(outs[0], Out::Close(id, _) if id == c), "{outs:?}");
        }
        // Too many names are refused, not granted.
        let d = connect(&mut r, 6);
        for i in 0..MAX_NAMES_PER_CLIENT {
            assert_eq!(
                request(&mut r, d, 10 + i as u32, &format!("com.example.N{i}"), 0).0,
                1
            );
        }
        let outs = r.from_app(
            d,
            msg(bus_call(
                99,
                "RequestName",
                "su",
                vec![Value::str("com.example.Extra"), Value::U32(0)],
            )),
        );
        assert_eq!(
            apps(&outs, d)[0].error_name.as_deref(),
            Some("org.freedesktop.DBus.Error.InvalidArgs")
        );
        // A unique name cannot be requested.
        let outs = r.from_app(
            d,
            msg(bus_call(
                100,
                "RequestName",
                "su",
                vec![Value::str(":1.99"), Value::U32(0)],
            )),
        );
        assert_eq!(apps(&outs, d)[0].kind, ERROR);
    }

    #[test]
    fn a_unique_name_that_cannot_be_one_is_not_taken() {
        // Found by the fuzzer: the host side answered Hello with a string that is no connection name, and replies built for it did not read.
        let mut r = R::new(config());
        let c = r.new_client();
        r.from_app(c, msg(bus_call(1, "Hello", "", vec![])));
        let outs = r.from_up(c, msg(reply_to(1, "x", "s", vec![Value::str("x")])));
        assert!(matches!(outs[0], Out::Close(id, _) if id == c), "{outs:?}");
        // And two connections cannot have the same name.
        let a = connect(&mut r, 5);
        let b = r.new_client();
        r.from_app(b, msg(bus_call(1, "Hello", "", vec![])));
        let outs = r.from_up(b, msg(reply_to(1, ":1.5", "s", vec![Value::str(":1.5")])));
        assert!(matches!(outs[0], Out::Close(id, _) if id == b));
        assert_eq!(r.unique_of(a), Some(":1.5"));
    }

    #[test]
    fn a_message_for_an_unknown_connection_goes_to_the_host() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        // The host may answer a call to a unique name that is not ours (an error, or a reply to a call from the host).
        let raw = reply_to(3, ":1.77", "", vec![]);
        assert_eq!(
            unnumbered(ups(&r.from_app(c, msg(raw.clone())), c)),
            unnumbered(vec![raw])
        );
    }

    const IBUS: &str = "org.freedesktop.portal.IBus";
    const FCITX: &str = "org.freedesktop.portal.Fcitx";
    const IBUS_IC: &str = "/org/freedesktop/IBus/InputContext_3";
    const FCITX_IC: &str = "/org/freedesktop/portal/inputcontext/7";

    /// The unique name of the owner of the IBus (or Fcitx) portal.
    fn owner_of(ibus: bool) -> &'static str {
        if ibus {
            ":1.40"
        } else {
            ":1.41"
        }
    }

    fn create_call(serial: u32, ibus: bool, dest: &str) -> Vec<u8> {
        if ibus {
            let body = vec![Value::str("gtk")];
            call(
                serial,
                dest,
                "/org/freedesktop/IBus",
                IBUS_PORTAL_IFACE,
                "CreateInputContext",
                "s",
                body,
            )
        } else {
            let body = vec![Value::Array("(ss)".into(), vec![])];
            let path = "/org/freedesktop/portal/inputmethod";
            call(
                serial,
                dest,
                path,
                FCITX_IM_IFACE,
                "CreateInputContext",
                "a(ss)",
                body,
            )
        }
    }

    /// The portal's answer to the call that went up with `up`, from its owner: the path of a context (with the uuid for Fcitx).
    fn context_answer(r: &mut R, c: ClientId, up: u32, ibus: bool, path: &str) -> Vec<Out<()>> {
        let mut m = new_message(RETURN, 79);
        m.reply_serial = Some(up);
        m.destination = r.unique_of(c).map(String::from);
        m.sender = Some(owner_of(ibus).into());
        m.signature = if ibus { "o" } else { "oay" }.into();
        m.body = vec![Value::Path(path.into())];
        if !ibus {
            m.body.push(Value::Array("y".into(), vec![]));
        }
        r.from_up(c, msg(encode_message(&m).unwrap()))
    }

    /// `c` makes an input context, addressed to `dest`; the portal answers with `path`.
    fn make_context(r: &mut R, c: ClientId, serial: u32, ibus: bool, dest: &str, path: &str) {
        let up = parsed(&ups(&r.from_app(c, msg(create_call(serial, ibus, dest))), c)[0]).serial;
        let outs = context_answer(r, c, up, ibus, path);
        assert!(apps(&outs, c)
            .iter()
            .any(|m| m.reply_serial == Some(serial)));
    }

    /// Calls of an input method client on its context, the last one its end.
    fn context_calls(ibus: bool, dest: &str, path: &str) -> Vec<Vec<u8>> {
        let c = |s, iface, member, sig, body| call(s, dest, path, iface, member, sig, body);
        let props = |s, member, sig, body| c(s, PROPERTIES_IFACE, member, sig, body);
        if ibus {
            let ctx = "org.freedesktop.IBus.InputContext";
            vec![
                props(20, "Get", "ss", vec![Value::str(ctx), Value::str("x")]),
                props(
                    21,
                    "Set",
                    "ssv",
                    vec![
                        Value::str(ctx),
                        Value::str("y"),
                        Value::variant(Value::U32(0)),
                    ],
                ),
                c(22, ctx, "FocusIn", "", vec![]),
                c(23, "org.freedesktop.IBus.Service", "Destroy", "", vec![]),
            ]
        } else {
            let ctx = "org.fcitx.Fcitx.InputContext1";
            vec![
                c(
                    20,
                    "org.freedesktop.DBus.Introspectable",
                    "Introspect",
                    "",
                    vec![],
                ),
                c(21, ctx, "FocusIn", "", vec![]),
                c(22, ctx, "FocusOut", "", vec![]),
                c(23, ctx, "DestroyIC", "", vec![]),
            ]
        }
    }

    fn access_denied(outs: &[Out<()>], c: ClientId, serial: u32) -> bool {
        apps(outs, c).iter().any(|m| {
            m.reply_serial == Some(serial)
                && m.error_name.as_deref() == Some("org.freedesktop.DBus.Error.AccessDenied")
        })
    }

    #[test]
    fn an_input_context_answers_only_the_connection_that_made_it() {
        // Addressed to the portal's name, and to the unique name of its owner (fcitx5-gtk calls its contexts so).
        for (ibus, name, path) in [(true, IBUS, IBUS_IC), (false, FCITX, FCITX_IC)] {
            for dest in [name, owner_of(ibus)] {
                let mut r = R::new(config());
                let a = registered(&mut r, 5);
                let b = registered(&mut r, 6);
                make_context(&mut r, a, 9, ibus, dest, path);
                let calls = context_calls(ibus, dest, path);
                let end = calls.len() - 1;
                for (i, raw) in calls.into_iter().enumerate() {
                    let serial = parsed(&raw).serial;
                    // The other connection, before the maker ends the context.
                    if i < end {
                        let outs = r.from_app(b, msg(raw.clone()));
                        assert!(
                            ups(&outs, b).is_empty(),
                            "{dest} {serial}: another connection reached the context"
                        );
                        assert!(access_denied(&outs, b, serial), "{dest} {serial}");
                    }
                    // The call of the maker goes to the portal that made the context, whatever name it was addressed to.
                    let up = ups(&r.from_app(a, msg(raw.clone())), a);
                    assert_eq!(
                        up.len(),
                        1,
                        "{dest} {serial}: the maker of the context did not reach it"
                    );
                    assert_eq!(parsed(&up[0]).destination.as_deref(), Some(owner_of(ibus)));
                    let (sent, went) = (parsed(&raw), parsed(&up[0]));
                    assert_eq!(
                        (went.path, went.member, went.body),
                        (sent.path, sent.member, sent.body)
                    );
                }
                // Its end takes the context away from its maker too.
                let again = context_calls(ibus, dest, path).remove(0);
                assert!(access_denied(&r.from_app(a, msg(again)), a, 20));
                // The main objects stay open: the other connection makes a context of its own.
                make_context(&mut r, b, 30, ibus, dest, &format!("{path}0"));
            }
        }
    }

    fn notify_call(serial: u32, dest: &str, iface: Option<&str>, app: &str, n: u32) -> Vec<u8> {
        let mut m = new_message(CALL, serial);
        m.destination = Some(dest.into());
        m.path = Some("/org/freedesktop/Notifications".into());
        m.interface = iface.map(String::from);
        m.member = Some("Notify".into());
        m.signature = NOTIFY_SIG.into();
        m.body = vec![
            Value::str(app),
            Value::U32(n),
            Value::str("icon"),
            Value::str("title"),
            Value::str("text"),
            Value::Array("s".into(), vec![Value::str("yes"), Value::str("Play")]),
            Value::Array("{sv}".into(), vec![]),
            Value::I32(-1),
        ];
        encode_message(&m).unwrap()
    }

    fn close_note(serial: u32, dest: &str, n: u32) -> Vec<u8> {
        call(
            serial,
            dest,
            "/org/freedesktop/Notifications",
            NOTIFY_IFACE,
            "CloseNotification",
            "u",
            vec![Value::U32(n)],
        )
    }

    /// The service `owner` answers the call that went up with `up`: a number, or an error.
    fn notify_answer(r: &mut R, c: ClientId, up: u32, owner: &str, said: Result<u32, &str>) {
        let mut m = new_message(if said.is_ok() { RETURN } else { ERROR }, 80);
        m.reply_serial = Some(up);
        m.destination = r.unique_of(c).map(String::from);
        m.sender = Some(owner.into());
        match said {
            Ok(n) => (m.signature, m.body) = ("u".into(), vec![Value::U32(n)]),
            Err(e) => m.error_name = Some(e.into()),
        }
        r.from_up(c, msg(encode_message(&m).unwrap()));
    }

    /// What goes up for `raw`: where to, the number in it, and the number of the call. `None`: nothing goes up.
    fn note_up(r: &mut R, c: ClientId, raw: Vec<u8>) -> Option<(String, u32, u32)> {
        let m = parsed(ups(&r.from_app(c, msg(raw)), c).first()?);
        let n = m.body.iter().find_map(|v| match v {
            Value::U32(n) => Some(*n),
            _ => None,
        });
        Some((m.destination.unwrap(), n.unwrap(), m.serial))
    }

    #[test]
    fn an_app_reaches_only_the_notifications_that_it_made() {
        const S: &str = ":1.28";
        let mut r = R::new(config());
        let (a, b) = (registered(&mut r, 5), registered(&mut r, 6));
        // A notification of another program, by the name of the service, by its unique name, with no interface, with names of each length: it is made new.
        for (i, app) in ["", "a", "ab", "abc", "abcd"].into_iter().enumerate() {
            for (dest, iface) in [
                (NOTIFY_IFACE, Some(NOTIFY_IFACE)),
                (S, Some(NOTIFY_IFACE)),
                (NOTIFY_IFACE, None),
            ] {
                let raw = notify_call(10 + i as u32, dest, iface, app, 41);
                let went = parsed(&ups(&r.from_app(a, msg(raw.clone())), a)[0]);
                let mut sent = parsed(&raw);
                sent.body[1] = Value::U32(0);
                assert_eq!(went.body, sent.body, "{app} {dest}");
            }
        }
        // Closing it is refused, with an answer.
        for dest in [NOTIFY_IFACE, S] {
            let outs = r.from_app(a, msg(close_note(20, dest, 41)));
            assert!(ups(&outs, a).is_empty() && access_denied(&outs, a, 20));
        }
        // Its own: changed and closed, from another copy too, and always at the service that gave the number.
        let (_, _, up) = note_up(&mut r, a, notify_call(21, NOTIFY_IFACE, None, "m", 0)).unwrap();
        notify_answer(&mut r, a, up, S, Ok(42));
        for (c, serial) in [(a, 22), (b, 22)] {
            let raw = notify_call(serial, NOTIFY_IFACE, Some(NOTIFY_IFACE), "m", 42);
            let (to, n, up) = note_up(&mut r, c, raw).unwrap();
            assert_eq!((to.as_str(), n), (S, 42));
            notify_answer(&mut r, c, up, S, Ok(42));
        }
        let (to, n, _) = note_up(&mut r, b, close_note(23, NOTIFY_IFACE, 42)).unwrap();
        assert_eq!((to.as_str(), n), (S, 42));
        // An answer with 0 is no number: a new notification still goes to whoever has the name.
        let (_, _, up) = note_up(&mut r, a, notify_call(27, NOTIFY_IFACE, None, "m", 0)).unwrap();
        notify_answer(&mut r, a, up, S, Ok(0));
        let (to, n, _) = note_up(&mut r, a, notify_call(28, NOTIFY_IFACE, None, "m", 0)).unwrap();
        assert_eq!((to.as_str(), n), (NOTIFY_IFACE, 0));
        // With no destination, and with no answer wanted.
        let mut m = parsed(&notify_call(29, NOTIFY_IFACE, None, "m", 41));
        (m.destination, m.flags) = (None, FLAG_NO_REPLY);
        let went = ups(&r.from_app(a, msg(encode_message(&m).unwrap())), a);
        assert_eq!(parsed(&went[0]).body[1], Value::U32(0));
        let mut m = parsed(&close_note(30, NOTIFY_IFACE, 41));
        (m.destination, m.flags) = (None, FLAG_NO_REPLY);
        assert!(r
            .from_app(a, msg(encode_message(&m).unwrap()))
            .iter()
            .all(|o| matches!(o, Out::Log(_))));
        // Arguments of another shape, and a name longer than the message: refused.
        let odd = call(
            25,
            NOTIFY_IFACE,
            "/x",
            NOTIFY_IFACE,
            "Notify",
            "su",
            vec![Value::str("m"), Value::U32(41)],
        );
        assert!(note_up(&mut r, a, odd).is_none());
        let mut long = notify_call(26, NOTIFY_IFACE, Some(NOTIFY_IFACE), "m", 41);
        let at = parse_head(&long, 0, &Limits::default()).unwrap().body_start;
        for l in [u32::MAX, 1 << 20, 0x7fff_ffff] {
            long[at..at + 4].copy_from_slice(&l.to_le_bytes());
            assert!(ups(&r.from_app(a, msg(long.clone())), a).is_empty());
        }
    }

    #[test]
    fn the_numbers_of_a_notification_service_that_is_gone_are_of_nobody() {
        let mut r = R::new(config());
        let a = registered(&mut r, 5);
        let make = |r: &mut R, serial, n| {
            note_up(r, a, notify_call(serial, NOTIFY_IFACE, None, "m", n)).unwrap()
        };
        let (_, _, up) = make(&mut r, 10, 0);
        notify_answer(&mut r, a, up, ":1.28", Ok(3));
        // The service starts again: the call still goes to the old one, which is gone, and the next one makes a new notification.
        let (to, _, up) = make(&mut r, 11, 3);
        assert_eq!(to, ":1.28");
        notify_answer(&mut r, a, up, BUS, Err(OWNER_GONE[0]));
        assert_eq!(make(&mut r, 12, 3).1, 0);
        // The same when the new service is known by its first answer; another error takes nothing away.
        let (_, _, up) = make(&mut r, 13, 0);
        notify_answer(&mut r, a, up, ":1.28", Ok(3));
        let (_, _, up) = make(&mut r, 14, 3);
        notify_answer(
            &mut r,
            a,
            up,
            ":1.28",
            Err("org.freedesktop.DBus.Error.InvalidArgs"),
        );
        let (_, _, up) = make(&mut r, 15, 0);
        assert_eq!(make(&mut r, 16, 3).1, 3);
        notify_answer(&mut r, a, up, ":1.99", Ok(1));
        assert_eq!(make(&mut r, 17, 3).1, 0);
        // An answer to another call is no number of a notification, and the numbers are bounded.
        let other = note_up(
            &mut r,
            a,
            call(
                18,
                "org.example.X",
                "/x",
                "org.example.X",
                "Get",
                "u",
                vec![Value::U32(7)],
            ),
        )
        .unwrap()
        .2;
        notify_answer(&mut r, a, other, ":1.99", Ok(41));
        assert_eq!(make(&mut r, 19, 41).1, 0);
        for n in 100..100 + 2 * MAX_NOTES as u32 {
            let (_, _, up) = make(&mut r, n, 0);
            notify_answer(&mut r, a, up, ":1.99", Ok(n));
        }
        assert_eq!(r.notes.ids.len(), MAX_NOTES);
        for n in 0..3 * MAX_MAKING as u32 {
            make(&mut r, 5000 + n, 0);
        }
        assert!(r.clients[&a].making.len() <= MAX_MAKING);
    }

    #[test]
    fn a_context_is_reached_only_on_the_portal_that_made_it() {
        // The portal starts again under a new unique name. Addressed to the portal's name, the call of `a` on its old path still goes to the
        // old owner, which is gone; addressed to the new one, it is refused.
        let mut r = R::new(config());
        let a = registered(&mut r, 5);
        make_context(&mut r, a, 9, true, IBUS, IBUS_IC);
        let focus = |s, dest| {
            call(
                s,
                dest,
                IBUS_IC,
                "org.freedesktop.IBus.InputContext",
                "FocusIn",
                "",
                vec![],
            )
        };
        let up = ups(&r.from_app(a, msg(focus(10, IBUS))), a);
        assert_eq!(parsed(&up[0]).destination.as_deref(), Some(":1.40"));
        let outs = r.from_app(a, msg(focus(11, ":1.50")));
        assert!(ups(&outs, a).is_empty() && access_denied(&outs, a, 11));
        // A call with no destination goes to the owner too.
        let mut m = parsed(&focus(12, IBUS));
        m.destination = None;
        let up = ups(&r.from_app(a, msg(encode_message(&m).unwrap())), a);
        assert_eq!(parsed(&up[0]).destination.as_deref(), Some(":1.40"));
        // The IBus module of Qt ends its context with the Destroy of the input context interface: the context is gone after it.
        let end = call(
            13,
            IBUS,
            IBUS_IC,
            "org.freedesktop.IBus.InputContext",
            "Destroy",
            "",
            vec![],
        );
        assert_eq!(ups(&r.from_app(a, msg(end)), a).len(), 1);
        assert!(access_denied(&r.from_app(a, msg(focus(14, IBUS))), a, 14));
    }

    #[test]
    fn only_the_answer_to_create_input_context_gives_a_context() {
        let mut r = R::new(config());
        let (a, reg) = hello_pending(&mut r, 5);
        // While the identity is pending, a ping and a CreateInputContext with the same number wait behind a call to the portal and go up together:
        // the answer to the ping, with a path, is not taken for a context.
        r.from_app(a, msg(notify(10)));
        let ping = call(
            11,
            IBUS,
            "/org/freedesktop/IBus",
            "org.freedesktop.DBus.Peer",
            "Ping",
            "",
            vec![],
        );
        r.from_app(a, msg(ping));
        r.from_app(a, msg(create_call(11, true, IBUS)));
        let outs = r.from_up(a, msg(reply_to(reg, ":1.5", "", vec![])));
        let up: Vec<u32> = ups(&outs, a).iter().map(|raw| parsed(raw).serial).collect();
        assert_eq!(up.len(), 3);
        context_answer(
            &mut r,
            a,
            up[1],
            true,
            "/org/freedesktop/IBus/InputContext_1",
        );
        context_answer(
            &mut r,
            a,
            up[2],
            true,
            "/org/freedesktop/IBus/InputContext_2",
        );
        let get = |s, path| {
            call(
                s,
                IBUS,
                path,
                PROPERTIES_IFACE,
                "GetAll",
                "s",
                vec![Value::str("x")],
            )
        };
        let refused = |r: &mut R, s, path| access_denied(&r.from_app(a, msg(get(s, path))), a, s);
        assert!(refused(&mut r, 12, "/org/freedesktop/IBus/InputContext_1"));
        assert_eq!(
            ups(
                &r.from_app(a, msg(get(13, "/org/freedesktop/IBus/InputContext_2"))),
                a
            )
            .len(),
            1
        );
        // An answer with a path where that portal does not keep its contexts, the node of the Fcitx contexts, and an error, give nothing.
        for (s, path) in [
            (14, "/org/freedesktop/IBus/InputContext_4"),
            (15, FCITX_CONTEXTS),
        ] {
            let up = parsed(&ups(&r.from_app(a, msg(create_call(s, false, FCITX))), a)[0]).serial;
            context_answer(&mut r, a, up, false, path);
            assert!(refused(&mut r, s + 10, path), "{path}");
        }
        let up = parsed(&ups(&r.from_app(a, msg(create_call(16, true, IBUS))), a)[0]).serial;
        let mut e = parsed(&error_to(up, ":1.5", "org.example.Error.Failed"));
        (e.sender, e.signature, e.body) = (
            Some(":1.40".into()),
            "o".into(),
            vec![Value::Path("/org/freedesktop/IBus/InputContext_5".into())],
        );
        r.from_up(a, msg(encode_message(&e).unwrap()));
        assert!(refused(&mut r, 26, "/org/freedesktop/IBus/InputContext_5"));
        // An answer whose sender is not a unique name gives nothing either.
        let up = parsed(&ups(&r.from_app(a, msg(create_call(27, true, IBUS))), a)[0]).serial;
        let path = Value::Path("/org/freedesktop/IBus/InputContext_6".into());
        r.from_up(a, msg(reply_to(up, ":1.5", "o", vec![path])));
        assert!(refused(&mut r, 28, "/org/freedesktop/IBus/InputContext_6"));
        // The node of the Fcitx contexts is never a context.
        make_context(&mut r, a, 17, false, FCITX, FCITX_IC);
        let node = call(
            18,
            FCITX,
            FCITX_CONTEXTS,
            "org.freedesktop.DBus.Introspectable",
            "Introspect",
            "",
            vec![],
        );
        assert!(access_denied(&r.from_app(a, msg(node)), a, 18));
        // A call to a name of the app is the app's own business, whatever its path.
        let (code, _) = request(&mut r, a, 19, "org.example.App", 0);
        assert_eq!(code, 1);
        let local = call(
            20,
            "org.example.App",
            IBUS_IC,
            PROPERTIES_IFACE,
            "GetAll",
            "s",
            vec![Value::str("x")],
        );
        assert!(!access_denied(&r.from_app(a, msg(local)), a, 20));
    }

    #[test]
    fn the_contexts_and_the_calls_that_make_them_are_bounded() {
        let mut r = R::new(config());
        let a = registered(&mut r, 5);
        let path = |n: usize| format!("/org/freedesktop/IBus/InputContext_{n}");
        let get = |s: u32, p: &str| {
            call(
                s,
                IBUS,
                p,
                PROPERTIES_IFACE,
                "GetAll",
                "s",
                vec![Value::str("x")],
            )
        };
        // MAX_CONTEXTS are kept; the next one is not, and its maker cannot reach it (closed, not open).
        for n in 0..MAX_CONTEXTS {
            make_context(&mut r, a, 100 + n as u32, true, IBUS, &path(n));
        }
        make_context(&mut r, a, 1000, true, IBUS, &path(MAX_CONTEXTS));
        assert!(access_denied(
            &r.from_app(a, msg(get(1001, &path(MAX_CONTEXTS)))),
            a,
            1001
        ));
        assert_eq!(ups(&r.from_app(a, msg(get(1002, &path(0)))), a).len(), 1);
        // MAX_MAKING calls wait for their answer; one more pushes out the oldest, whose late answer gives no context.
        let b = registered(&mut r, 6);
        let ups_of: Vec<u32> = (0..=MAX_MAKING as u32)
            .map(|n| {
                parsed(&ups(&r.from_app(b, msg(create_call(10 + n, true, IBUS))), b)[0]).serial
            })
            .collect();
        context_answer(&mut r, b, ups_of[0], true, &path(500));
        context_answer(&mut r, b, ups_of[MAX_MAKING], true, &path(501));
        assert!(access_denied(
            &r.from_app(b, msg(get(40, &path(500)))),
            b,
            40
        ));
        assert_eq!(ups(&r.from_app(b, msg(get(41, &path(501)))), b).len(), 1);
    }

    // ---- drag and drop ----

    fn retrieve_call(serial: u32, dest: &str, member: &str, key: &str) -> Vec<u8> {
        call(
            serial,
            dest,
            DOCUMENTS_PATH,
            FILE_TRANSFER_IFACE,
            member,
            "sa{sv}",
            vec![Value::str(key), Value::Array("{sv}".into(), vec![])],
        )
    }

    fn retrieves(outs: &[Out<()>]) -> Vec<(u64, String)> {
        outs.iter()
            .filter_map(|o| match o {
                Out::Retrieve { token, key, .. } => Some((*token, key.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_document_portal_is_there_for_a_drag_only_when_the_dialog_is_served() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let outs = r.from_app(
            c,
            msg(bus_call(
                30,
                "NameHasOwner",
                "s",
                vec![Value::str(DOCUMENTS)],
            )),
        );
        assert!(ups(&outs, c).is_empty());
        assert_eq!(apps(&outs, c)[0].body, vec![Value::Bool(true)]);
        let outs = r.from_app(
            c,
            msg(bus_call(
                31,
                "GetNameOwner",
                "s",
                vec![Value::str(DOCUMENTS)],
            )),
        );
        assert_eq!(apps(&outs, c)[0].body, vec![Value::str(DOCUMENTS_OWNER)]);
        // Without the document portal the question goes to the host (where the proxy hides the name).
        let mut r = R::new(Config {
            file_chooser: None,
            ..config()
        });
        let c = connect(&mut r, 6);
        let outs = r.from_app(
            c,
            msg(bus_call(
                30,
                "NameHasOwner",
                "s",
                vec![Value::str(DOCUMENTS)],
            )),
        );
        assert_eq!(ups(&outs, c).len(), 1);
    }

    #[test]
    fn retrieve_files_goes_to_the_actor_and_its_paths_come_back() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        for (serial, dest) in [(40, DOCUMENTS), (41, DOCUMENTS_OWNER)] {
            let outs = r.from_app(
                c,
                msg(retrieve_call(serial, dest, "RetrieveFiles", "AbC_12")),
            );
            assert!(ups(&outs, c).is_empty(), "{dest}");
            let got = retrieves(&outs);
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].1, "AbC_12");
            let outs = r.choose_done(
                got[0].0,
                0,
                Some(dict(&["file:///run/user/1000/doc/ab12/a%20b.txt"])),
            );
            let reply = &apps(&outs, c)[0];
            assert_eq!(reply.reply_serial, Some(serial));
            assert_eq!(
                reply.body,
                vec![Value::Array(
                    "s".into(),
                    vec![Value::str("/run/user/1000/doc/ab12/a b.txt")]
                )]
            );
        }
        // The actor could not give the files: an error, not an empty list.
        let outs = r.from_app(c, msg(retrieve_call(42, DOCUMENTS, "RetrieveFiles", "k")));
        let t = retrieves(&outs)[0].0;
        let outs = r.choose_done(t, 2, None);
        assert_eq!(apps(&outs, c)[0].kind, ERROR);
    }

    #[test]
    fn only_retrieve_files_of_the_document_portal_is_served() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        for (serial, member, key) in [
            (50, "StartTransfer", "k"),
            (51, "AddFiles", "k"),
            (52, "StopTransfer", "k"),
            (53, "RetrieveFiles", "a/b"),
            (54, "RetrieveFiles", ""),
            (55, "RetrieveFiles", &"k".repeat(65)),
        ] {
            let outs = r.from_app(c, msg(retrieve_call(serial, DOCUMENTS, member, key)));
            assert!(retrieves(&outs).is_empty(), "{member} {key}");
            assert!(ups(&outs, c).is_empty(), "{member} {key}");
            assert_eq!(apps(&outs, c)[0].kind, ERROR, "{member} {key}");
        }
        // Another interface of the document portal goes its old way: to the host, where the proxy decides.
        let outs = r.from_app(
            c,
            msg(call(
                56,
                DOCUMENTS,
                DOCUMENTS_PATH,
                "org.freedesktop.portal.Documents",
                "Add",
                "s",
                vec![Value::str("x")],
            )),
        );
        assert_eq!(ups(&outs, c).len(), 1);
        assert!(retrieves(&outs).is_empty());
    }

    #[test]
    fn a_connection_has_few_drags_waiting() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        for i in 0..MAX_RETRIEVALS as u32 {
            let outs = r.from_app(
                c,
                msg(retrieve_call(60 + i, DOCUMENTS, "RetrieveFiles", "k")),
            );
            assert_eq!(retrieves(&outs).len(), 1);
        }
        let outs = r.from_app(c, msg(retrieve_call(70, DOCUMENTS, "RetrieveFiles", "k")));
        assert!(retrieves(&outs).is_empty());
        assert_eq!(apps(&outs, c)[0].kind, ERROR);
    }

    #[test]
    fn the_files_of_a_drag_come_in_parts_and_have_a_ceiling() {
        let mut r = R::new(config());
        let c = connect(&mut r, 5);
        let outs = r.from_app(c, msg(retrieve_call(80, DOCUMENTS, "RetrieveFiles", "k")));
        let t = retrieves(&outs)[0].0;
        let part = |n: usize, from: usize| {
            dict(
                &(from..from + n)
                    .map(|i| format!("file:///run/user/1000/doc/d{i}/f{i}"))
                    .collect::<Vec<_>>()
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            )
        };
        // Parts give nothing to the app; the last one gives every path, in order.
        assert!(apps(
            &r.choose_done(t, crate::filechooser::PART, Some(part(64, 0))),
            c
        )
        .is_empty());
        assert!(apps(
            &r.choose_done(t, crate::filechooser::PART, Some(part(64, 64))),
            c
        )
        .is_empty());
        let outs = r.choose_done(t, 0, Some(part(3, 128)));
        let Value::Array(_, got) = &apps(&outs, c)[0].body[0] else {
            panic!("not a list")
        };
        assert_eq!(got.len(), 131);
        assert_eq!(got[130], Value::str("/run/user/1000/doc/d130/f130"));
        // More than the ceiling: an error, and the parts after it are dropped.
        let outs = r.from_app(c, msg(retrieve_call(81, DOCUMENTS, "RetrieveFiles", "k")));
        let t = retrieves(&outs)[0].0;
        let mut seen = Vec::new();
        for k in 0..crate::chooserhost::MAX_AT_ONCE / 64 + 1 {
            seen.extend(apps(
                &r.choose_done(t, crate::filechooser::PART, Some(part(64, k * 64))),
                c,
            ));
        }
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].kind, ERROR);
        assert!(apps(&r.choose_done(t, 0, Some(part(1, 0))), c).is_empty());
    }
}
