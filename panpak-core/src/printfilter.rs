// SPDX-License-Identifier: MIT OR Apache-2.0
//! The print filter of the router (docs/PRINTING.md): what an app with the permission `printing` writes to the CUPS socket of its view is read
//! here, and only the requests that print go on to the cupsd of the system.
//!
//! The bytes come from the app and are not trusted. The reader works without I/O (so that it can be fuzzed): it is fed what the app sent and
//! gives back what goes to cupsd, what goes back to the app, and a refusal when the request is not one of the few it knows. Nothing of a
//! request goes to cupsd before the request is known to be allowed: the request line, the headers, the first 8 bytes of the IPP body
//! (version, operation, request id) and all its attributes, up to the end-of-attributes tag. The attributes are read for their groups
//! only: operation, job and document attributes go on; a subscription group is refused (with one, cupsd would send notices of the job
//! to an address the app chose, `rss://` over the network for one), so is any other group. cupsd takes the owner of a job from the
//! attribute `requesting-user-name` of a request that comes without authentication: every such attribute of the app is taken out, and
//! the name of the user (given by the stub) is put at the end of the operation attributes. The headers that go up are written here (`Host`, `Content-Type`, the framing); the app's own
//! headers, `Authorization` included, never reach cupsd. A refusal is answered (libcups 2.4.7 reports a closed connection as a success) and
//! the connection ends.

/// Longest request line, header line or chunk size line, without its CRLF.
pub const MAX_LINE: usize = 1024;
/// Most header lines in one request.
pub const MAX_HEADERS: usize = 32;
/// Largest chunk of a chunked body.
pub const MAX_CHUNK: usize = 16 << 20;
/// Longest path in a request line.
const MAX_PATH: usize = 512;
/// Most bytes of IPP attributes in one request (the version, operation, request id and the attributes, before the document).
pub const MAX_ATTRS: usize = 1 << 20;

/// The IPP operations that go to cupsd: printing, and reading the printers and their options.
pub const ALLOWED: &[(u16, &str)] = &[
    (0x0002, "Print-Job"),
    (0x0004, "Validate-Job"),
    (0x0005, "Create-Job"),
    (0x0006, "Send-Document"),
    (0x000B, "Get-Printer-Attributes"),
    (0x4001, "CUPS-Get-Default"),
    (0x4002, "CUPS-Get-Printers"),
    (0x4005, "CUPS-Get-Classes"),
];

/// The name of an allowed operation.
pub fn allowed_op(op: u16) -> Option<&'static str> {
    ALLOWED.iter().find(|(o, _)| *o == op).map(|(_, n)| *n)
}

/// A request that went to cupsd.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forwarded {
    pub method: &'static str,
    pub path: String,
    /// The IPP operation (a POST).
    pub op: Option<u16>,
}

/// A request that was refused: the answer for the app, then the connection ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub answer: Vec<u8>,
    /// For the log of the router (`PANPAK_DEBUG`).
    pub why: String,
}

/// What one call of `Filter::feed` gives back.
#[derive(Debug, Default)]
pub struct Fed {
    /// Bytes for cupsd.
    pub up: Vec<u8>,
    /// Bytes for the app, before anything cupsd answers next (the `100 Continue` that the filter gives in place of cupsd).
    pub app: Vec<u8>,
    pub forwarded: Vec<Forwarded>,
    pub refusal: Option<Refusal>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Head,
    Length(u64),
    ChunkSize,
    ChunkData(usize),
    ChunkEnd,
    Trailer,
    Closed,
}

/// The request being read.
#[derive(Debug, Default)]
struct Req {
    post: bool,
    path: String,
    headers: usize,
    host: Option<String>,
    length: Option<String>,
    encoding: Option<String>,
    expect: Option<String>,
    ctype: Option<String>,
    cenc: Option<String>,
}

/// A POST whose head waits for the operation.
#[derive(Debug)]
struct Body {
    /// The request line, `Host` and `Content-Type`; the framing is written when the attributes are known.
    head: String,
    /// The length that the app gave (`None`: chunked).
    length: Option<u64>,
    path: String,
    chunked: bool,
    pending: Vec<u8>,
    /// Where the next attribute (or tag) of `pending` starts, and how many collections deep, for a reading that goes on with the next piece.
    scan: usize,
    depth: u8,
    decided: bool,
}

/// How far the attributes of an IPP request (after its first 8 bytes) have been read.
#[derive(Debug, PartialEq, Eq)]
enum Attrs {
    /// The end-of-attributes tag ends at this offset.
    End(usize),
    /// More bytes are needed; the next attribute starts at this offset, inside this many collections.
    More(usize, u8),
}

/// Deepest collection in a request (libcups reads each level with a call of its own).
const MAX_DEPTH: u8 = 8;

/// Read the attributes of `b` (the IPP body without its first 8 bytes) from `from`, a place where an attribute or a tag starts, `depth`
/// collections deep. The first group must be the operation attributes; the groups that may follow are job and document attributes.
///
/// The reading follows the one of libcups 2.4.7 (`ippReadIO`), which cupsd uses: inside a collection an end-of-attributes tag only ends the
/// collection and the reading goes on at the top, so here a tag or a group inside a collection is refused, and the end tag counts only
/// outside; the members of a collection have no name, `endCollection` has neither name nor value (libcups does not read the name of an
/// `endCollection`: a name there would make the two readings split the bytes differently).
fn read_attrs(b: &[u8], from: usize, depth: u8) -> Result<Attrs, Refusal> {
    let (mut i, mut depth) = (from, depth);
    loop {
        let Some(&t) = b.get(i) else {
            return Ok(Attrs::More(i, depth));
        };
        if i == 0 && t != 0x01 {
            return Err(bad("the attributes do not begin with the operation group"));
        }
        if t < 0x10 {
            if depth > 0 {
                return Err(bad("a tag inside a collection"));
            }
            if t == 0x03 {
                return Ok(Attrs::End(i + 1));
            }
            if !matches!(t, 0x01 | 0x02 | 0x09) {
                return Err(Refusal {
                    answer: Vec::new(),
                    why: format!("attribute group 0x{t:02x}"),
                });
            }
            i += 1;
            continue;
        }
        if t == 0x7f {
            return Err(bad("extended value tag"));
        }
        let len_at = |at: usize| {
            b.get(at..at + 2)
                .map(|l| u16::from_be_bytes([l[0], l[1]]) as usize)
        };
        let Some(name) = len_at(i + 1) else {
            return Ok(Attrs::More(i, depth));
        };
        if name > 0 && (depth > 0 || matches!(t, 0x37 | 0x4a)) {
            return Err(bad("a name inside a collection"));
        }
        let Some(value) = len_at(i + 3 + name) else {
            return Ok(Attrs::More(i, depth));
        };
        let next = i + 5 + name + value;
        if next > b.len() {
            return Ok(Attrs::More(i, depth));
        }
        // libcups keeps a name as a C string: a NUL would make cupsd read another name than the one the filter sees.
        if b[i + 3..i + 3 + name].contains(&0) {
            return Err(bad("a NUL byte in an attribute name"));
        }
        match t {
            0x34 if value > 0 => return Err(bad("begCollection with a value")),
            0x34 if depth >= MAX_DEPTH => return Err(bad("collections too deep")),
            0x34 => depth += 1,
            0x37 if value > 0 || depth == 0 => return Err(bad("endCollection")),
            0x37 => depth -= 1,
            0x4a if depth == 0 => return Err(bad("memberAttrName outside a collection")),
            _ => {}
        }
        i = next;
    }
}

/// The state of one connection of the app.
#[derive(Debug)]
pub struct Filter {
    state: State,
    buf: Vec<u8>,
    req: Option<Req>,
    body: Option<Body>,
    /// The name of the user, put in every request as `requesting-user-name`; `None`: the requests go up without one (cupsd then says
    /// "anonymous").
    user: Option<Vec<u8>>,
}

/// The longest user name the filter puts in a request (an IPP name is at most 255 bytes).
pub const MAX_USER: usize = 255;

/// A user name that can go into a request: 1 to 255 bytes, no control characters.
pub fn valid_user(name: &str) -> bool {
    (1..=MAX_USER).contains(&name.len()) && !name.chars().any(char::is_control)
}

/// The attributes `a` (complete, read by `read_attrs`, the end tag included) without any top-level attribute named
/// `requesting-user-name` or `job-originating-user-name` (with its other values, also a collection; names compared as libcups compares
/// them, ignoring ASCII case), and with `requesting-user-name = user` at the end of the operation group when there is a user.
fn with_user(a: &[u8], user: Option<&[u8]>) -> Vec<u8> {
    const NAME: &[u8] = b"requesting-user-name";
    const OWNER: [&[u8]; 2] = [NAME, b"job-originating-user-name"];
    let mut out = Vec::with_capacity(a.len() + 5 + NAME.len() + user.map_or(0, <[u8]>::len));
    let (mut i, mut depth, mut skip, mut in_op, mut done) = (0usize, 0u8, false, false, false);
    while let Some(&t) = a.get(i) {
        if t < 0x10 {
            if in_op && !done {
                if let Some(u) = user {
                    out.push(0x42);
                    out.extend_from_slice(&(NAME.len() as u16).to_be_bytes());
                    out.extend_from_slice(NAME);
                    out.extend_from_slice(&(u.len() as u16).to_be_bytes());
                    out.extend_from_slice(u);
                }
                done = true;
            }
            in_op = t == 0x01 && !done;
            skip = false;
            out.push(t);
            i += 1;
            if t == 0x03 {
                break;
            }
            continue;
        }
        let len = |at: usize| u16::from_be_bytes([a[at], a[at + 1]]) as usize;
        let name = len(i + 1);
        let value = len(i + 3 + name);
        let next = i + 5 + name + value;
        if depth == 0 && name > 0 {
            let n = &a[i + 3..i + 3 + name];
            skip = OWNER.iter().any(|o| n.eq_ignore_ascii_case(o));
        }
        match t {
            0x34 => depth += 1,
            0x37 => depth -= 1,
            _ => {}
        }
        if !skip {
            out.extend_from_slice(&a[i..next]);
        }
        i = next;
    }
    out
}

impl Default for Filter {
    fn default() -> Self {
        Self::new()
    }
}

fn http(code: u16, reason: &str) -> Vec<u8> {
    format!("HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .into_bytes()
}

fn refuse(code: u16, reason: &str, why: impl Into<String>) -> Refusal {
    Refusal {
        answer: http(code, reason),
        why: why.into(),
    }
}

fn bad(why: impl Into<String>) -> Refusal {
    refuse(400, "Bad Request", why)
}

/// The answer when cupsd cannot be reached: the app is told at once.
pub fn unavailable() -> Vec<u8> {
    http(503, "Service Unavailable")
}

/// The answer when a request stops coming before it is complete (the router's time limit).
pub fn timed_out() -> Vec<u8> {
    http(408, "Request Timeout")
}

/// An IPP answer `client-error-forbidden` for a request of `version` with `request_id` (the first 8 bytes of its body).
fn forbidden(first8: &[u8]) -> Vec<u8> {
    let version = if matches!(first8[0], 1 | 2) {
        [first8[0], first8[1]]
    } else {
        [1, 1]
    };
    let mut ipp = vec![version[0], version[1], 0x04, 0x01];
    ipp.extend_from_slice(&first8[4..8]);
    ipp.push(0x01); // operation-attributes-tag
    for (tag, name, value) in [
        (0x47u8, "attributes-charset", "utf-8"),
        (0x48, "attributes-natural-language", "en"),
    ] {
        ipp.push(tag);
        ipp.extend_from_slice(&(name.len() as u16).to_be_bytes());
        ipp.extend_from_slice(name.as_bytes());
        ipp.extend_from_slice(&(value.len() as u16).to_be_bytes());
        ipp.extend_from_slice(value.as_bytes());
    }
    ipp.push(0x03); // end-of-attributes-tag
    let mut out = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        ipp.len()
    )
    .into_bytes();
    out.extend_from_slice(&ipp);
    out
}

/// A printer or class name in a path: letters, digits, `_.@+~-`, and `%XX` only for the bytes of a name that is not ASCII (the name, decoded,
/// is UTF-8).
fn valid_name(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 384 {
        return false;
    }
    let mut decoded = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'@' | b'+' | b'~' | b'-' => {
                decoded.push(b[i]);
                i += 1
            }
            b'%' => {
                let Some(h) = b
                    .get(i + 1..i + 3)
                    .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
                else {
                    return false;
                };
                let v = u8::from_str_radix(std::str::from_utf8(h).unwrap_or("0"), 16).unwrap_or(0);
                if v < 0x80 {
                    return false;
                }
                decoded.push(v);
                i += 3;
            }
            _ => return false,
        }
    }
    std::str::from_utf8(&decoded).is_ok()
}

fn post_path_ok(p: &str) -> bool {
    p == "/"
        || p.strip_prefix("/printers/").is_some_and(valid_name)
        || p.strip_prefix("/classes/").is_some_and(valid_name)
}

fn get_path_ok(p: &str) -> bool {
    let name = p
        .strip_prefix("/printers/")
        .or_else(|| p.strip_prefix("/classes/"))
        .and_then(|n| n.strip_suffix(".ppd"));
    name.is_some_and(valid_name)
}

fn host_ok(h: &str) -> bool {
    match h.strip_prefix("localhost") {
        Some("") => true,
        Some(port) => port
            .strip_prefix(':')
            .is_some_and(|d| (1..=5).contains(&d.len()) && d.bytes().all(|c| c.is_ascii_digit())),
        None => false,
    }
}

impl Req {
    fn start(line: &[u8]) -> Result<Req, Refusal> {
        let s = std::str::from_utf8(line).map_err(|_| bad("request line is not ASCII"))?;
        let mut w = s.split(' ');
        let (m, p, v, more) = (w.next(), w.next(), w.next(), w.next());
        let (Some(m), Some(p), Some("HTTP/1.1"), None) = (m, p, v, more) else {
            return Err(bad("request line"));
        };
        if p.is_empty() || p.len() > MAX_PATH || !p.starts_with('/') {
            return Err(bad("request path"));
        }
        let post = match m {
            "POST" => true,
            "GET" => false,
            _ => return Err(refuse(403, "Forbidden", format!("method {m}"))),
        };
        Ok(Req {
            post,
            path: p.to_string(),
            ..Req::default()
        })
    }

    fn header(&mut self, line: &[u8]) -> Result<(), Refusal> {
        self.headers += 1;
        if self.headers > MAX_HEADERS {
            return Err(bad("too many headers"));
        }
        let s = std::str::from_utf8(line).map_err(|_| bad("header is not ASCII"))?;
        let (k, v) = s
            .split_once(':')
            .ok_or_else(|| bad("header without a colon"))?;
        if k.is_empty()
            || k.len() > 64
            || !k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err(bad("header name"));
        }
        let v = v.trim_matches([' ', '\t']).to_string();
        let slot = match k.to_ascii_lowercase().as_str() {
            "host" => &mut self.host,
            "content-length" => &mut self.length,
            "transfer-encoding" => &mut self.encoding,
            "expect" => &mut self.expect,
            "content-type" => &mut self.ctype,
            "content-encoding" => &mut self.cenc,
            // Every other header stays here (Authorization, Cookie, Upgrade and the rest).
            _ => return Ok(()),
        };
        if slot.is_some() {
            return Err(bad(format!("header {k} twice")));
        }
        *slot = Some(v);
        Ok(())
    }
}

impl Filter {
    /// A filter that puts no user name in the requests (cupsd says "anonymous").
    pub fn new() -> Self {
        Self::for_user(None)
    }

    /// A filter that puts `user` in every request as `requesting-user-name`. A name that is not valid (`valid_user`) is not used.
    pub fn for_user(user: Option<&str>) -> Self {
        Filter {
            state: State::Head,
            buf: Vec::new(),
            req: None,
            body: None,
            user: user
                .filter(|u| valid_user(u))
                .map(|u| u.as_bytes().to_vec()),
        }
    }

    /// True while a request has started and is not complete: the router's time limit applies.
    pub fn mid_request(&self) -> bool {
        self.state != State::Head || !self.buf.is_empty() || self.req.is_some()
    }

    /// True while the request line, the headers and the IPP attributes of a request are being read (the router's limit on the whole head
    /// applies).
    pub fn in_head(&self) -> bool {
        (self.state == State::Head && (!self.buf.is_empty() || self.req.is_some()))
            || self.body.as_ref().is_some_and(|b| !b.decided)
    }

    /// True after a refusal: nothing more is read.
    pub fn closed(&self) -> bool {
        self.state == State::Closed
    }

    /// Read what the app sent.
    pub fn feed(&mut self, data: &[u8]) -> Fed {
        let mut fed = Fed::default();
        if self.state == State::Closed {
            return fed;
        }
        self.buf.extend_from_slice(data);
        let mut at = 0;
        let r = self.steps(&mut at, &mut fed);
        self.buf.drain(..at.min(self.buf.len()));
        if let Err(r) = r {
            self.state = State::Closed;
            self.buf = Vec::new();
            self.req = None;
            self.body = None;
            fed.refusal = Some(r);
        }
        fed
    }

    /// The next line (without its CRLF), when it is all there. A lone CR or LF is refused, so is a line that is too long.
    fn line(&self, at: &mut usize) -> Result<Option<Vec<u8>>, Refusal> {
        let rest = &self.buf[*at..];
        match rest.iter().position(|b| *b == b'\n') {
            Some(i) => {
                if i == 0 || rest[i - 1] != b'\r' {
                    return Err(bad("line feed without carriage return"));
                }
                let line = &rest[..i - 1];
                if line.len() > MAX_LINE {
                    return Err(bad("line too long"));
                }
                if line
                    .iter()
                    .any(|b| *b != b'\t' && !(0x20..0x7f).contains(b))
                {
                    return Err(bad("control character in a line"));
                }
                *at += i + 1;
                Ok(Some(line.to_vec()))
            }
            None => {
                if rest.len() > MAX_LINE + 1 {
                    return Err(bad("line too long"));
                }
                if rest
                    .iter()
                    .take(rest.len().saturating_sub(1))
                    .any(|b| *b == b'\r')
                {
                    return Err(bad("carriage return without line feed"));
                }
                Ok(None)
            }
        }
    }

    fn steps(&mut self, at: &mut usize, fed: &mut Fed) -> Result<(), Refusal> {
        loop {
            match self.state {
                State::Closed => return Ok(()),
                State::Head => {
                    let Some(line) = self.line(at)? else {
                        return Ok(());
                    };
                    match self.req.as_mut() {
                        None => self.req = Some(Req::start(&line)?),
                        Some(_) if line.is_empty() => {
                            let req = self.req.take().expect("a request");
                            self.head_done(req, fed)?;
                        }
                        Some(r) => r.header(&line)?,
                    }
                }
                State::Length(left) => {
                    let n = (self.buf.len() - *at).min(usize::try_from(left).unwrap_or(usize::MAX));
                    if n == 0 {
                        return Ok(());
                    }
                    let piece = self.buf[*at..*at + n].to_vec();
                    *at += n;
                    let left = left - n as u64;
                    self.state = State::Length(left);
                    self.piece(&piece, fed)?;
                    if left == 0 {
                        self.end_request(fed)?;
                    }
                }
                State::ChunkSize => {
                    let Some(line) = self.line(at)? else {
                        return Ok(());
                    };
                    if line.is_empty() || line.len() > 8 || !line.iter().all(u8::is_ascii_hexdigit)
                    {
                        return Err(bad("chunk size"));
                    }
                    let size = usize::from_str_radix(std::str::from_utf8(&line).unwrap_or("x"), 16)
                        .map_err(|_| bad("chunk size"))?;
                    if size > MAX_CHUNK {
                        return Err(bad("chunk too large"));
                    }
                    self.state = if size == 0 {
                        State::Trailer
                    } else {
                        State::ChunkData(size)
                    };
                }
                State::ChunkData(left) => {
                    let n = (self.buf.len() - *at).min(left);
                    if n == 0 {
                        return Ok(());
                    }
                    let piece = self.buf[*at..*at + n].to_vec();
                    *at += n;
                    self.state = if left == n {
                        State::ChunkEnd
                    } else {
                        State::ChunkData(left - n)
                    };
                    self.piece(&piece, fed)?;
                }
                State::ChunkEnd => {
                    if self.buf.len() - *at < 2 {
                        return Ok(());
                    }
                    if &self.buf[*at..*at + 2] != b"\r\n" {
                        return Err(bad("chunk end"));
                    }
                    *at += 2;
                    self.state = State::ChunkSize;
                }
                State::Trailer => {
                    let Some(line) = self.line(at)? else {
                        return Ok(());
                    };
                    if !line.is_empty() {
                        return Err(bad("trailers are not accepted"));
                    }
                    self.end_request(fed)?;
                }
            }
        }
    }

    fn head_done(&mut self, r: Req, fed: &mut Fed) -> Result<(), Refusal> {
        let host = r
            .host
            .as_deref()
            .filter(|h| host_ok(h))
            .unwrap_or("localhost");
        if r.cenc
            .as_deref()
            .is_some_and(|e| !e.eq_ignore_ascii_case("identity"))
        {
            return Err(bad("content encoding"));
        }
        if !r.post {
            if !get_path_ok(&r.path) {
                return Err(refuse(403, "Forbidden", format!("GET {}", r.path)));
            }
            if r.encoding.is_some() || r.length.as_deref().is_some_and(|l| l != "0") {
                return Err(bad("GET with a body"));
            }
            fed.up.extend_from_slice(
                format!("GET {} HTTP/1.1\r\nHost: {host}\r\n\r\n", r.path).as_bytes(),
            );
            fed.forwarded.push(Forwarded {
                method: "GET",
                path: r.path,
                op: None,
            });
            return Ok(());
        }
        if !post_path_ok(&r.path) {
            return Err(refuse(403, "Forbidden", format!("POST {}", r.path)));
        }
        if !r
            .ctype
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("application/ipp"))
        {
            return Err(bad("content type"));
        }
        if r.expect
            .as_deref()
            .is_some_and(|e| !e.eq_ignore_ascii_case("100-continue"))
        {
            return Err(bad("expect"));
        }
        let framing = match (r.length.as_deref(), r.encoding.as_deref()) {
            (Some(_), Some(_)) => return Err(bad("both Content-Length and Transfer-Encoding")),
            (None, Some(e)) if e.eq_ignore_ascii_case("chunked") => None,
            (Some(l), None)
                if (1..=12).contains(&l.len()) && l.bytes().all(|c| c.is_ascii_digit()) =>
            {
                let n: u64 = l.parse().map_err(|_| bad("content length"))?;
                if n < 8 {
                    return Err(bad("an IPP request has at least 8 bytes"));
                }
                Some(n)
            }
            _ => return Err(bad("framing")),
        };
        // cupsd sees nothing before the operation is known: the filter itself says to go on.
        if r.expect.is_some() {
            fed.app.extend_from_slice(b"HTTP/1.1 100 Continue\r\n\r\n");
        }
        self.body = Some(Body {
            head: format!(
                "POST {} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/ipp\r\n",
                r.path
            ),
            length: framing,
            path: r.path,
            chunked: framing.is_none(),
            pending: Vec::new(),
            scan: 0,
            depth: 0,
            decided: false,
        });
        self.state = match framing {
            Some(n) => State::Length(n),
            None => State::ChunkSize,
        };
        Ok(())
    }

    /// A piece of the body: held until the operation is known, then sent with the filter's own framing.
    fn piece(&mut self, piece: &[u8], fed: &mut Fed) -> Result<(), Refusal> {
        let b = self.body.as_mut().expect("a body");
        let data: Vec<u8> = if b.decided {
            piece.to_vec()
        } else {
            b.pending.extend_from_slice(piece);
            if b.pending.len() < 8 {
                return Ok(());
            }
            let op = u16::from_be_bytes([b.pending[2], b.pending[3]]);
            if allowed_op(op).is_none() {
                return Err(Refusal {
                    answer: forbidden(&b.pending[..8]),
                    why: format!("operation 0x{op:04x} at {}", b.path),
                });
            }
            let end = match read_attrs(&b.pending[8..], b.scan, b.depth) {
                Ok(Attrs::End(end)) if 8 + end > MAX_ATTRS => {
                    return Err(refuse(
                        413,
                        "Request Entity Too Large",
                        "attributes too long",
                    ));
                }
                Ok(Attrs::End(end)) => end,
                Ok(Attrs::More(at, depth)) => {
                    b.depth = depth;
                    if b.pending.len() > MAX_ATTRS {
                        return Err(refuse(
                            413,
                            "Request Entity Too Large",
                            "attributes too long",
                        ));
                    }
                    b.scan = at;
                    return Ok(());
                }
                Err(mut r) => {
                    if r.answer.is_empty() {
                        r.answer = forbidden(&b.pending[..8]);
                    }
                    r.why = format!("{} in 0x{op:04x} at {}", r.why, b.path);
                    return Err(r);
                }
            };
            b.decided = true;
            // The user name: the app's own taken out, the user's put in; the length that goes up follows.
            let attrs = with_user(&b.pending[8..8 + end], self.user.as_deref());
            let mut body = b.pending[..8].to_vec();
            body.extend_from_slice(&attrs);
            body.extend_from_slice(&b.pending[8 + end..]);
            b.pending = body;
            let frame = match b.length {
                Some(n) => format!(
                    "Content-Length: {}\r\n",
                    n - end as u64 + attrs.len() as u64
                ),
                None => "Transfer-Encoding: chunked\r\n".to_string(),
            };
            fed.up
                .extend_from_slice(format!("{}{frame}\r\n", b.head).as_bytes());
            fed.forwarded.push(Forwarded {
                method: "POST",
                path: b.path.clone(),
                op: Some(op),
            });
            std::mem::take(&mut b.pending)
        };
        if b.chunked {
            fed.up
                .extend_from_slice(format!("{:x}\r\n", data.len()).as_bytes());
            fed.up.extend_from_slice(&data);
            fed.up.extend_from_slice(b"\r\n");
        } else {
            fed.up.extend_from_slice(&data);
        }
        Ok(())
    }

    fn end_request(&mut self, fed: &mut Fed) -> Result<(), Refusal> {
        let b = self.body.take().expect("a body");
        if !b.decided {
            return Err(bad("an IPP request ends before its end-of-attributes tag"));
        }
        if b.chunked {
            fed.up.extend_from_slice(b"0\r\n\r\n");
        }
        self.state = State::Head;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ipp(op: u16, rest: &[u8]) -> Vec<u8> {
        let mut v = vec![2, 0];
        v.extend_from_slice(&op.to_be_bytes());
        v.extend_from_slice(&[0, 0, 0, 7]);
        v.extend_from_slice(rest);
        v
    }

    fn post(path: &str, extra: &str, body: &[u8]) -> Vec<u8> {
        let mut v = format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\n{extra}\r\n",
            body.len()
        )
        .into_bytes();
        v.extend_from_slice(body);
        v
    }

    fn feed_bytewise(f: &mut Filter, data: &[u8]) -> Fed {
        let mut all = Fed::default();
        for b in data {
            let r = f.feed(std::slice::from_ref(b));
            all.up.extend(r.up);
            all.app.extend(r.app);
            all.forwarded.extend(r.forwarded);
            if r.refusal.is_some() {
                all.refusal = r.refusal;
            }
        }
        all
    }

    #[test]
    fn an_allowed_operation_goes_up_with_the_filters_own_headers() {
        let body = ipp(0x4002, b"\x01\x03");
        let req = post(
            "/",
            "Authorization: Basic cm9vdDpyb290\r\nCookie: x=1\r\n",
            &body,
        );
        for bytewise in [false, true] {
            let mut f = Filter::new();
            let r = if bytewise {
                feed_bytewise(&mut f, &req)
            } else {
                f.feed(&req)
            };
            assert!(r.refusal.is_none());
            let mut want = b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/ipp\r\nContent-Length: 10\r\n\r\n".to_vec();
            want.extend_from_slice(&body);
            assert_eq!(r.up, want);
            assert_eq!(
                r.forwarded,
                vec![Forwarded {
                    method: "POST",
                    path: "/".into(),
                    op: Some(0x4002)
                }]
            );
            assert!(!f.mid_request());
        }
    }

    #[test]
    fn a_refused_operation_gets_an_ipp_answer_and_nothing_goes_up() {
        for op in [0x0008u16, 0x000A, 0x4003, 0x4004, 0x4028, 0x4027, 0x0016] {
            let mut f = Filter::new();
            let r = f.feed(&post("/printers/office", "", &ipp(op, b"\x01\x03")));
            assert!(r.up.is_empty(), "op {op:04x}");
            let ans = r.refusal.expect("refused").answer;
            let text = String::from_utf8_lossy(&ans);
            assert!(text.starts_with("HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\n"));
            let body = &ans[ans.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4..];
            assert_eq!(&body[..8], &[2, 0, 0x04, 0x01, 0, 0, 0, 7]);
            assert_eq!(*body.last().unwrap(), 0x03);
            assert!(f.closed());
            assert!(f.feed(&post("/", "", &ipp(0x4002, b""))).up.is_empty());
        }
    }

    #[test]
    fn the_head_waits_for_the_operation_and_expect_is_answered_here() {
        let mut f = Filter::new();
        let head = b"POST / HTTP/1.1\r\nContent-Type: application/ipp\r\nContent-Length: 10\r\nExpect: 100-continue\r\n\r\n";
        let r = f.feed(head);
        assert!(r.up.is_empty());
        assert_eq!(r.app, b"HTTP/1.1 100 Continue\r\n\r\n");
        assert!(f.mid_request() && f.in_head());
        let r = f.feed(&ipp(0x4001, b"")[..5]);
        assert!(r.up.is_empty());
        let r = f.feed(&[0, 0, 7, 1, 3]);
        assert!(r.refusal.is_none());
        assert!(!f.in_head(), "the attributes are all there");
        assert!(
            String::from_utf8_lossy(&r.up).starts_with("POST / HTTP/1.1\r\nHost: localhost\r\n")
        );
        assert!(!String::from_utf8_lossy(&r.up).contains("Expect"));
    }

    #[test]
    fn a_chunked_body_is_framed_again() {
        let mut f = Filter::new();
        let head = b"POST /printers/a HTTP/1.1\r\nContent-Type: application/ipp\r\nTransfer-Encoding: chunked\r\n\r\n";
        let body = ipp(0x0006, b"\x01\x03document");
        let mut req = head.to_vec();
        req.extend_from_slice(b"3\r\n");
        req.extend_from_slice(&body[..3]);
        req.extend_from_slice(format!("\r\n{:x}\r\n", body.len() - 3).as_bytes());
        req.extend_from_slice(&body[3..]);
        req.extend_from_slice(b"\r\n0\r\n\r\n");
        let r = feed_bytewise(&mut f, &req);
        assert!(r.refusal.is_none(), "{:?}", r.refusal);
        // Sent again through a new filter, the output is the same: it is in the filter's own form.
        let mut g = Filter::new();
        let r2 = g.feed(&r.up);
        assert!(r2.refusal.is_none());
        assert_eq!(r2.up, r.up);
        assert!(!f.mid_request() && !g.mid_request());
    }

    #[test]
    fn the_ppd_of_a_printer_can_be_read_and_nothing_else() {
        let mut f = Filter::new();
        let r = f.feed(b"GET /printers/Office_2.ppd HTTP/1.1\r\nHost: localhost:631\r\n\r\n");
        assert_eq!(
            r.up,
            b"GET /printers/Office_2.ppd HTTP/1.1\r\nHost: localhost:631\r\n\r\n"
        );
        for path in [
            "/admin/conf/cupsd.conf",
            "/jobs/1",
            "/printers/a",
            "/printers/../a.ppd",
            "/printers/a.ppd?x",
            "/",
        ] {
            let mut f = Filter::new();
            let r = f.feed(format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes());
            assert!(r.up.is_empty(), "{path}");
            assert!(String::from_utf8_lossy(&r.refusal.unwrap().answer).starts_with("HTTP/1.1 403"));
        }
    }

    #[test]
    fn paths_and_names_are_checked() {
        assert!(
            post_path_ok("/")
                && post_path_ok("/printers/HP_LaserJet-2")
                && post_path_ok("/classes/x@y")
        );
        assert!(post_path_ok("/printers/B%C3%BCro"));
        for p in [
            "/admin/",
            "/jobs/3",
            "/printers/",
            "/printers/a/b",
            "/printers/%2Fa",
            "/printers/a%00",
            "/printers/a b",
            "/printers/%C3",
        ] {
            assert!(!post_path_ok(p), "{p}");
        }
    }

    #[test]
    fn what_is_not_expected_is_refused() {
        let body = ipp(0x4002, b"");
        let cases: Vec<Vec<u8>> = vec![
            b"PUT / HTTP/1.1\r\n\r\n".to_vec(),
            b"POST / HTTP/1.0\r\n\r\n".to_vec(),
            b"POST /  HTTP/1.1\r\n\r\n".to_vec(),
            post("/", "Content-Length: 8\r\n", &body),
            post("/", "Transfer-Encoding: chunked\r\n", &body),
            post("/", "Expect: 200-ok\r\n", &body),
            post("/", "Content-Encoding: gzip\r\n", &body),
            post("/", "Host: a\r\nHost: b\r\n", &body),
            post("/", "Bad Header: x\r\n", &body),
            post("/", "NoColon\r\n", &body),
            b"POST / HTTP/1.1\r\nContent-Type: text/plain\r\nContent-Length: 8\r\n\r\n".to_vec(),
            b"POST / HTTP/1.1\r\nContent-Type: application/ipp\r\n\r\n".to_vec(),
            b"POST / HTTP/1.1\r\nContent-Type: application/ipp\r\nContent-Length: 7\r\n\r\n".to_vec(),
            b"POST / HTTP/1.1\r\nContent-Type: application/ipp\r\nContent-Length: +8\r\n\r\n".to_vec(),
            b"POST / HTTP/1.1\nHost: localhost\n\n".to_vec(),
            b"POST / HTTP/1.1\r\nHost: local\rhost\r\n\r\n".to_vec(),
            b"POST / HTTP/1.1\r\nHost: \x01\r\n\r\n".to_vec(),
            b"POST / HTTP/1.1\r\nContent-Type: application/ipp\r\nTransfer-Encoding: chunked\r\n\r\n8;x=1\r\n".to_vec(),
            b"POST / HTTP/1.1\r\nContent-Type: application/ipp\r\nTransfer-Encoding: chunked\r\n\r\n2000000\r\n".to_vec(),
            b"POST / HTTP/1.1\r\nContent-Type: application/ipp\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n0\r\n\r\n".to_vec(),
            b"POST / HTTP/1.1\r\nContent-Type: application/ipp\r\nTransfer-Encoding: gzip, chunked\r\n\r\n".to_vec(),
        ];
        for c in cases {
            let mut f = Filter::new();
            let r = feed_bytewise(&mut f, &c);
            assert!(r.refusal.is_some(), "{:?}", String::from_utf8_lossy(&c));
            assert!(r.up.is_empty(), "{:?}", String::from_utf8_lossy(&c));
        }
        let mut f = Filter::new();
        let mut many = b"POST / HTTP/1.1\r\n".to_vec();
        for i in 0..=MAX_HEADERS {
            many.extend_from_slice(format!("X-{i}: y\r\n").as_bytes());
        }
        assert!(f.feed(&many).refusal.is_some());
        let mut f = Filter::new();
        assert!(f.feed(&vec![b'a'; MAX_LINE + 2]).refusal.is_some());
    }

    /// One attribute: value tag, name, value.
    fn attr(tag: u8, name: &str, value: &[u8]) -> Vec<u8> {
        let mut v = vec![tag];
        v.extend_from_slice(&(name.len() as u16).to_be_bytes());
        v.extend_from_slice(name.as_bytes());
        v.extend_from_slice(&(value.len() as u16).to_be_bytes());
        v.extend_from_slice(value);
        v
    }

    #[test]
    fn the_attributes_are_read_before_anything_goes_up_and_a_subscription_is_refused() {
        let op = [
            vec![0x01],
            attr(0x47, "attributes-charset", b"utf-8"),
            attr(0x45, "printer-uri", b"ipp://localhost/printers/p"),
        ]
        .concat();
        let job = [vec![0x02], attr(0x42, "job-name", b"report"), vec![0x09]].concat();
        // A job with its attributes and a document: it goes up whole, also fed byte by byte.
        let good = ipp(
            0x0002,
            &[op.clone(), job.clone(), vec![0x03], b"%PDF-1.7".to_vec()].concat(),
        );
        for bytewise in [false, true] {
            let mut f = Filter::new();
            let req = post("/printers/p", "", &good);
            let r = if bytewise {
                feed_bytewise(&mut f, &req)
            } else {
                f.feed(&req)
            };
            assert!(r.refusal.is_none(), "{:?}", r.refusal);
            assert!(r.up.ends_with(&good));
        }
        // Nothing goes up while the attributes are not all there.
        let mut f = Filter::new();
        let req = post("/printers/p", "", &good);
        let cut = req.len() - good.len() + 8 + op.len() + job.len();
        assert!(f.feed(&req[..cut]).up.is_empty());
        assert!(!f.feed(&req[cut..]).up.is_empty());
        // A subscription group (cupsd would send notices to an address of the app), or a group that a client does not send: refused with an
        // IPP answer, and nothing goes up.
        let sub = [
            vec![0x06],
            attr(0x45, "notify-recipient-uri", b"rss://example.org:80/x"),
        ]
        .concat();
        for extra in [
            sub,
            vec![0x04],
            vec![0x05],
            vec![0x07],
            vec![0x00],
            vec![0x0a],
        ] {
            let body = ipp(0x0005, &[op.clone(), extra.clone(), vec![0x03]].concat());
            let mut f = Filter::new();
            let r = feed_bytewise(&mut f, &post("/printers/p", "", &body));
            assert!(r.up.is_empty(), "{extra:02x?}");
            let ans = r.refusal.expect("refused").answer;
            assert!(ans.starts_with(b"HTTP/1.1 200 OK\r\n"), "{extra:02x?}");
            assert!(f.closed());
        }
        // Not well formed: no operation group first, an extended tag, a body that ends before the end tag, attributes that do not end.
        for body in [
            ipp(0x0002, &[job.clone(), vec![0x03]].concat()),
            ipp(0x0002, &[vec![0x01, 0x7f, 0, 0, 0, 0], vec![0x03]].concat()),
            ipp(0x4002, b"\x01"),
            ipp(0x4002, b""),
        ] {
            let mut f = Filter::new();
            let r = f.feed(&post("/", "", &body));
            assert!(r.up.is_empty());
            assert!(r.refusal.is_some());
        }
        // Collections: members without names, read across pieces; inside one an end tag or a group is refused (libcups would go on at the
        // top after it, and take a subscription group that follows).
        let coll = [
            attr(0x34, "media-col", b""),
            attr(0x4a, "", b"media-size"),
            attr(0x34, "", b""),
            attr(0x4a, "", b"x-dimension"),
            attr(0x21, "", &21000u32.to_be_bytes()),
            attr(0x37, "", b""),
            attr(0x37, "", b""),
        ]
        .concat();
        let body = ipp(
            0x0002,
            &[
                op.clone(),
                vec![0x02],
                coll.clone(),
                vec![0x03],
                b"doc".to_vec(),
            ]
            .concat(),
        );
        let mut f = Filter::new();
        let r = feed_bytewise(&mut f, &post("/printers/p", "", &body));
        assert!(r.refusal.is_none(), "{:?}", r.refusal);
        assert!(r.up.ends_with(&body));
        let sub = [
            vec![0x06],
            attr(0x45, "notify-recipient-uri", b"rss://example.org:80/x"),
        ]
        .concat();
        let open = [vec![0x02], attr(0x34, "media-col", b"")].concat();
        for inner in [
            [vec![0x03], sub.clone(), vec![0x03]].concat(),
            [vec![0x02], attr(0x37, "", b""), vec![0x03]].concat(),
            [attr(0x44, "named", b"x"), attr(0x37, "", b""), vec![0x03]].concat(),
            [attr(0x37, "", b"v"), vec![0x03]].concat(),
        ] {
            let body = ipp(0x0005, &[op.clone(), open.clone(), inner].concat());
            let mut f = Filter::new();
            let r = feed_bytewise(&mut f, &post("/printers/p", "", &body));
            assert!(r.up.is_empty() && r.refusal.is_some());
        }
        for wrong in [
            attr(0x37, "", b""),
            attr(0x37, "abc", b""),
            attr(0x4a, "", b"member"),
            attr(0x34, "c", b"v"),
        ] {
            let body = ipp(
                0x0005,
                &[op.clone(), vec![0x02], wrong, vec![0x03]].concat(),
            );
            let mut f = Filter::new();
            let r = f.feed(&post("/printers/p", "", &body));
            assert!(r.up.is_empty() && r.refusal.is_some());
        }
        // The depth limit: 8 levels, opened and closed, go up; 9 do not (the depth would otherwise grow without end).
        for (levels, ok) in [(MAX_DEPTH as usize, true), (MAX_DEPTH as usize + 1, false)] {
            let nested = [
                attr(0x34, "c", b""),
                attr(0x34, "", b"").repeat(levels - 1),
                attr(0x37, "", b"").repeat(levels),
            ]
            .concat();
            let body = ipp(
                0x0005,
                &[op.clone(), vec![0x02], nested, vec![0x03]].concat(),
            );
            let mut f = Filter::new();
            let r = f.feed(&post("/printers/p", "", &body));
            assert_eq!(r.refusal.is_none(), ok, "{levels} levels");
            assert_eq!(r.up.ends_with(&body), ok, "{levels} levels");
        }
        // More than 1 MiB of attributes with the end tag in the same piece: refused too.
        let mut body = ipp(0x4002, b"\x01");
        let long = attr(0x41, "x", &[b'a'; 60000]);
        while body.len() <= MAX_ATTRS {
            body.extend_from_slice(&long);
        }
        body.push(0x03);
        let mut f = Filter::new();
        let r = f.feed(&post("/", "", &body));
        assert!(r.up.is_empty());
        assert!(String::from_utf8_lossy(&r.refusal.unwrap().answer).starts_with("HTTP/1.1 413"));
        let mut f = Filter::new();
        let long = attr(0x41, "x", &[b'a'; 60000]);
        let mut req = b"POST / HTTP/1.1\r\nContent-Type: application/ipp\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        let mut body = ipp(0x4002, b"\x01");
        while body.len() <= MAX_ATTRS {
            body.extend_from_slice(&long);
        }
        req.extend_from_slice(format!("{:x}\r\n", body.len()).as_bytes());
        req.extend_from_slice(&body);
        let r = f.feed(&req);
        assert!(r.up.is_empty());
        assert!(String::from_utf8_lossy(&r.refusal.unwrap().answer).starts_with("HTTP/1.1 413"));
    }

    #[test]
    fn the_user_name_that_goes_up_is_the_users_whatever_the_app_wrote() {
        let charset = attr(0x47, "attributes-charset", b"utf-8");
        let body = ipp(
            0x0005,
            &[
                vec![0x01],
                charset.clone(),
                attr(0x45, "printer-uri", b"ipp://localhost/printers/p"),
                attr(0x42, "Requesting-User-Name", b"carol"),
                attr(0x42, "requesting-user-name", b"alice"),
                attr(0x42, "", b"bob"),
                attr(0x42, "job-name", b"report"),
                vec![0x02],
                attr(0x42, "JOB-originating-user-name", b"dave"),
                attr(0x36, "requesting-user-name", b"\x00\x02en\x00\x07mallory"),
                attr(0x34, "requesting-user-name", b""),
                attr(0x4a, "", b"x"),
                attr(0x42, "", b"eve"),
                attr(0x37, "", b""),
                attr(0x21, "copies", &1u32.to_be_bytes()),
                vec![0x03],
                b"%PDF".to_vec(),
            ]
            .concat(),
        );
        // What must go up: the app's names out, the user's at the end of the operation group, the rest as it was.
        let want = ipp(
            0x0005,
            &[
                vec![0x01],
                charset,
                attr(0x45, "printer-uri", b"ipp://localhost/printers/p"),
                attr(0x42, "job-name", b"report"),
                attr(0x42, "requesting-user-name", b"user1"),
                vec![0x02],
                attr(0x21, "copies", &1u32.to_be_bytes()),
                vec![0x03],
                b"%PDF".to_vec(),
            ]
            .concat(),
        );
        let fixed = post("/printers/p", "", &body);
        let mut chunked = b"POST /printers/p HTTP/1.1\r\nContent-Type: application/ipp\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        for piece in body.chunks(7) {
            chunked.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
            chunked.extend_from_slice(piece);
            chunked.extend_from_slice(b"\r\n");
        }
        chunked.extend_from_slice(b"0\r\n\r\n");
        for req in [fixed, chunked] {
            let mut f = Filter::for_user(Some("user1"));
            let r = feed_bytewise(&mut f, &req);
            assert!(r.refusal.is_none(), "{:?}", r.refusal);
            // What went up, through the filter again: the same bytes.
            let mut g = Filter::for_user(Some("user1"));
            let again = g.feed(&r.up);
            assert!(again.refusal.is_none());
            assert_eq!(again.up, r.up, "the filter's own form");
            let text = String::from_utf8_lossy(&r.up).to_string();
            for name in ["alice", "bob", "carol", "dave", "mallory", "eve"] {
                assert!(!text.contains(name), "{name} went up");
            }
            if let Some(cl) = text.split("Content-Length: ").nth(1) {
                let n: usize = cl.split("\r\n").next().unwrap().parse().unwrap();
                assert_eq!(n, want.len());
                assert!(r.up.ends_with(&want));
            } else {
                assert_eq!(text.matches("requesting-user-name").count(), 1);
                assert!(text.contains("user1"));
            }
        }
        // No user known: the app's names go, none is put in (cupsd says "anonymous"). A name with a control character is not used.
        for f in [
            Filter::new(),
            Filter::for_user(Some("a\nb")),
            Filter::for_user(Some("")),
        ] {
            let mut f = f;
            let r = f.feed(&post("/printers/p", "", &body));
            assert!(r.refusal.is_none());
            assert!(!String::from_utf8_lossy(&r.up).contains("requesting-user-name"));
        }
        // A name with a NUL: libcups would read "requesting-user-name" and the filter another name. Refused, nothing goes up.
        let nul = ipp(
            0x0005,
            &[
                vec![0x01],
                attr(0x42, "requesting-user-name\0x", b"alice"),
                vec![0x03],
            ]
            .concat(),
        );
        let r = Filter::for_user(Some("user1")).feed(&post("/printers/p", "", &nul));
        assert!(r.up.is_empty());
        assert!(String::from_utf8_lossy(&r.refusal.unwrap().answer).starts_with("HTTP/1.1 400"));
    }

    #[test]
    fn two_requests_on_one_connection() {
        let mut f = Filter::new();
        assert!(!f.in_head());
        f.feed(b"POST");
        assert!(f.in_head());
        let mut f = Filter::new();
        let mut req = post("/", "", &ipp(0x4001, b"\x01\x03"));
        req.extend(post("/printers/p", "", &ipp(0x000B, b"\x01\x03")));
        let r = f.feed(&req);
        assert!(r.refusal.is_none());
        assert_eq!(r.forwarded.len(), 2);
        assert!(!f.mid_request());
    }

    #[test]
    fn an_unknown_host_becomes_localhost() {
        let mut f = Filter::new();
        let req = b"GET /printers/a.ppd HTTP/1.1\r\nHost: evil.example\r\n\r\n";
        assert_eq!(
            f.feed(req).up,
            b"GET /printers/a.ppd HTTP/1.1\r\nHost: localhost\r\n\r\n"
        );
    }
}
