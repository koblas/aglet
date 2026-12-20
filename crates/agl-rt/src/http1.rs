//! HTTP/1.1 messages for `std.http` under the real `Io` (DOC-SPEC 13
//! `std.http`; design 849, AR-52 to AR-56): the request and response
//! writers and an incremental reader for either side. Pure: no I/O, no
//! allocation, no platform code. `agl-rt` and `agl-interp` (through
//! `#[path]`) compile this one file, so both backends write the same
//! bytes and give the same `Protocol` words.
//!
//! A reader works over the caller's append-only buffer of received bytes
//! and hands the body to a [`Sink`]; the head stays in the buffer, where
//! [`Reader::head`] finds it.

/// The longest head, start line and header lines, read (AR-54).
pub(crate) const MAX_HEAD: usize = 64 * 1024;
/// The most header lines read (AR-54).
pub(crate) const MAX_FIELDS: usize = 100;
/// The largest body read (AR-54).
pub(crate) const MAX_BODY: u64 = 16 * 1024 * 1024;
/// The longest chunk-size line, extensions and CR included, LF not.
const MAX_CHUNK_LINE: usize = 4096;
/// The most bytes of one message held, head, framing and body: past it a
/// body is too large however little of it is data, so a peer cannot grow
/// the buffer without bound.
const MAX_HELD: u64 = MAX_HEAD as u64 + 2 * MAX_BODY;
/// The most bytes a graceful close reads and drops, and for how long, in
/// nanoseconds (design 849, "Closing gracefully").
pub(crate) const MAX_DRAIN: usize = 64 * 1024;
pub(crate) const DRAIN_NS: i64 = 1_000_000_000;

/// `Protocol` reasons (AR-51, AR-55, NH-9).
pub(crate) const HTTPS: &str = "https is not supported";
pub(crate) const REQUEST_HEADER: &str = "a request header is not valid HTTP/1.1";
pub(crate) const RESPONSE_HEADER: &str = "a response header is not valid HTTP/1.1";
/// The log line of a serve whose handler's response has a header NH-9
/// rejects (AR-60).
pub(crate) const BAD_HANDLER_LINE: &str =
    "{\"level\":\"error\",\"message\":\"the handler's response is not valid HTTP/1.1\"}";

/// What is wrong with a message read; [`Fault::reason`] gives a client's
/// `Protocol` words, [`Fault::status`] a server's answer (AR-55, AR-56).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The start line does not parse.
    StartLine,
    /// A header line does not parse, or holds a byte a `String` cannot.
    Header,
    /// The head is over [`MAX_HEAD`] bytes or [`MAX_FIELDS`] lines.
    HeadTooLarge,
    /// The body is, or says it is, over [`MAX_BODY`] bytes.
    BodyTooLarge,
    /// The chunked body does not parse.
    Chunked,
    /// The peer ended before the message did.
    Early,
    /// A response status outside `http.Status`.
    Status,
    /// A transfer coding other than chunked.
    Coding,
    /// A `content-length` that is not digits, or copies that differ.
    Length,
    /// A request method outside `http.Method`.
    Method,
    /// An HTTP/1.1 request with no `host`, or with more than one.
    Host,
    /// A request of an HTTP version other than 1.0 and 1.1.
    Version,
}

impl Fault {
    /// The client's `Protocol` reason for a response with this fault.
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Fault::StartLine | Fault::Method | Fault::Host | Fault::Version => {
                "the response is not HTTP/1.1"
            }
            Fault::Header => RESPONSE_HEADER,
            Fault::HeadTooLarge => "the response head is too large",
            Fault::BodyTooLarge => "the response body is too large",
            Fault::Chunked => "the response body is not valid chunked encoding",
            Fault::Early => "the response ended early",
            Fault::Status => "the response status is out of range",
            Fault::Coding => "the response uses a transfer coding other than chunked",
            Fault::Length => "the response content-length is not valid",
        }
    }

    /// The server's status for a request with this fault (AR-56).
    pub(crate) fn status(self) -> u16 {
        match self {
            Fault::HeadTooLarge => 431,
            Fault::BodyTooLarge => 413,
            Fault::Method | Fault::Coding => 501,
            Fault::Version => 505,
            Fault::StartLine
            | Fault::Header
            | Fault::Chunked
            | Fault::Early
            | Fault::Status
            | Fault::Length
            | Fault::Host => 400,
        }
    }
}

/// `http.Method`, its variants in declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

/// Every method, at its variant index in `http.Method`.
pub(crate) const METHODS: [Method; 7] = [
    Method::Get,
    Method::Post,
    Method::Put,
    Method::Patch,
    Method::Delete,
    Method::Head,
    Method::Options,
];

impl Method {
    /// The method at variant index `i` of `http.Method`.
    pub(crate) fn of_index(i: usize) -> Option<Method> {
        METHODS.get(i).copied()
    }

    /// Its variant index in `http.Method`.
    pub(crate) fn index(self) -> usize {
        METHODS.iter().position(|m| *m == self).unwrap_or(0)
    }

    /// The variant's name, as `http.Method` writes it.
    pub(crate) fn variant(self) -> &'static str {
        match self {
            Method::Get => "Get",
            Method::Post => "Post",
            Method::Put => "Put",
            Method::Patch => "Patch",
            Method::Delete => "Delete",
            Method::Head => "Head",
            Method::Options => "Options",
        }
    }

    /// The method as a request line writes it.
    pub(crate) fn wire(self) -> &'static [u8] {
        match self {
            Method::Get => b"GET",
            Method::Post => b"POST",
            Method::Put => b"PUT",
            Method::Patch => b"PATCH",
            Method::Delete => b"DELETE",
            Method::Head => b"HEAD",
            Method::Options => b"OPTIONS",
        }
    }

    /// The method a request line names, upper case only (AR-56).
    pub(crate) fn of_wire(w: &[u8]) -> Option<Method> {
        METHODS.iter().copied().find(|m| m.wire() == w)
    }

    /// Whether a request of this method always says its length (AR-52).
    fn sized(self) -> bool {
        matches!(self, Method::Post | Method::Put | Method::Patch)
    }
}

/// Where bytes written go.
pub(crate) trait Sink {
    fn put(&mut self, bytes: &[u8]);
}

/// The parts of an `http` or `https` URL that NH-1 accepts, as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target<'a> {
    /// The host and port, as written (the default `host` header).
    pub(crate) authority: &'a [u8],
    /// The path and query, the fragment dropped.
    pub(crate) path_query: &'a [u8],
    pub(crate) https: bool,
}

/// The parts of `url`, which NH-1's check has passed; `None` without a
/// scheme.
pub(crate) fn target(url: &[u8]) -> Option<Target<'_>> {
    let sep = url.windows(3).position(|w| w == b"://")?;
    let scheme = url.get(..sep)?;
    let rest = url.get(sep + 3..)?;
    let end = rest
        .iter()
        .position(|b| matches!(b, b'/' | b'?' | b'#'))
        .unwrap_or(rest.len());
    let tail = rest.get(end..)?;
    let pq_end = tail.iter().position(|b| *b == b'#').unwrap_or(tail.len());
    Some(Target {
        authority: rest.get(..end)?,
        path_query: tail.get(..pq_end)?,
        https: scheme.eq_ignore_ascii_case(b"https"),
    })
}

/// Whether header `name` frames the message, so the runtime writes it
/// and a program never sees or writes it (AR-52, AR-54).
pub(crate) fn framing(name: &[u8]) -> bool {
    [&b"content-length"[..], b"transfer-encoding", b"connection"]
        .iter()
        .any(|f| name.eq_ignore_ascii_case(f))
}

/// Whether received header `name` is given to the program: not a
/// framing header, nor, on the server, `host` (AR-54).
pub(crate) fn shown(name: &[u8], request: bool) -> bool {
    !(framing(name) || request && name.eq_ignore_ascii_case(b"host"))
}

/// Whether `b` may appear in a token (RFC 9110, 5.6.2).
fn tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

fn token(s: &[u8]) -> bool {
    !s.is_empty() && s.iter().all(|b| tchar(*b))
}

/// Whether `name` can name a header (NH-9): a token.
pub(crate) fn name_ok(name: &[u8]) -> bool {
    token(name)
}

/// Whether `value` can be a header's value under NH-9: no CR or LF.
pub(crate) fn value_ok(value: &[u8]) -> bool {
    !value.iter().any(|b| *b == b'\r' || *b == b'\n')
}

/// Whether a header can be written in HTTP/1.1 (NH-9).
pub(crate) fn header_ok(name: &[u8], value: &[u8]) -> bool {
    name_ok(name) && value_ok(value)
}

/// A control byte other than tab, which no header value read holds
/// (AR-54).
fn control(b: &u8) -> bool {
    (*b < 0x20 && *b != b'\t') || *b == 0x7f
}

/// Whether the real `Io` writes a header: NH-9, and a value that AR-54
/// would read back, with no control byte but tab.
pub(crate) fn header_ok_real(name: &[u8], value: &[u8]) -> bool {
    name_ok(name) && !value.iter().any(control)
}

/// Whether a server writes a handler's response (AR-60): not an interim
/// status, which would not end the exchange, and each header one
/// [`header_ok_real`] passes.
pub(crate) fn response_ok<'h>(
    status: u16,
    mut headers: impl Iterator<Item = (&'h [u8], &'h [u8])>,
) -> bool {
    status >= 200 && headers.all(|(k, v)| header_ok_real(k, v))
}

fn decimal(mut n: u64, out: &mut impl Sink) {
    let mut buf = [0u8; 20];
    let mut at = buf.len();
    loop {
        at -= 1;
        if let Some(d) = buf.get_mut(at) {
            *d = b'0' + (n % 10) as u8;
        }
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.put(buf.get(at..).unwrap_or_default());
}

fn field(name: &[u8], value: &[u8], out: &mut impl Sink) {
    out.put(name);
    out.put(b": ");
    out.put(value);
    out.put(b"\r\n");
}

fn hex(n: u8) -> u8 {
    if n < 10 { b'0' + n } else { b'A' + n - 10 }
}

/// A request for `url`'s target (AR-52): the request line, `host` unless
/// the program gave one, the program's headers but the framing ones,
/// `content-length` and `connection: close`, then the body.
pub(crate) fn write_request<'h, I>(
    m: Method,
    t: &Target<'_>,
    headers: I,
    body: &[u8],
    out: &mut impl Sink,
) where
    I: Iterator<Item = (&'h [u8], &'h [u8])> + Clone,
{
    out.put(m.wire());
    out.put(b" ");
    if !t.path_query.starts_with(b"/") {
        out.put(b"/");
    }
    for b in t.path_query {
        if (0x21..=0x7e).contains(b) {
            out.put(core::slice::from_ref(b));
        } else {
            out.put(&[b'%', hex(b >> 4), hex(b & 15)]);
        }
    }
    out.put(b" HTTP/1.1\r\n");
    if !headers
        .clone()
        .any(|(k, _)| k.eq_ignore_ascii_case(b"host"))
    {
        field(b"host", t.authority, out);
    }
    for (k, v) in headers {
        if !framing(k) {
            field(k, v, out);
        }
    }
    if !body.is_empty() || m.sized() {
        out.put(b"content-length: ");
        decimal(body.len() as u64, out);
        out.put(b"\r\n");
    }
    out.put(b"connection: close\r\n\r\n");
    out.put(body);
}

/// Whether a response of `status` has a body (RFC 9112, 6.3).
fn has_body(status: u16) -> bool {
    !(100..200).contains(&status) && status != 204 && status != 304
}

/// The standard reason phrase of `status`, or empty.
fn reason_phrase(status: u16) -> &'static [u8] {
    match status {
        200 => b"OK",
        201 => b"Created",
        202 => b"Accepted",
        204 => b"No Content",
        301 => b"Moved Permanently",
        302 => b"Found",
        303 => b"See Other",
        304 => b"Not Modified",
        307 => b"Temporary Redirect",
        308 => b"Permanent Redirect",
        400 => b"Bad Request",
        401 => b"Unauthorized",
        403 => b"Forbidden",
        404 => b"Not Found",
        405 => b"Method Not Allowed",
        409 => b"Conflict",
        413 => b"Content Too Large",
        415 => b"Unsupported Media Type",
        422 => b"Unprocessable Content",
        429 => b"Too Many Requests",
        431 => b"Request Header Fields Too Large",
        500 => b"Internal Server Error",
        501 => b"Not Implemented",
        502 => b"Bad Gateway",
        503 => b"Service Unavailable",
        504 => b"Gateway Timeout",
        505 => b"HTTP Version Not Supported",
        _ => b"",
    }
}

/// A server's response (AR-56): the status line, the handler's headers
/// but the framing ones, `content-length` when the status has a body,
/// `connection: close`, then the body unless `head` (a `Head` request).
pub(crate) fn write_response<'h, I>(
    status: u16,
    headers: I,
    body: &[u8],
    head: bool,
    out: &mut impl Sink,
) where
    I: Iterator<Item = (&'h [u8], &'h [u8])>,
{
    out.put(b"HTTP/1.1 ");
    decimal(u64::from(status), out);
    out.put(b" ");
    out.put(reason_phrase(status));
    out.put(b"\r\n");
    for (k, v) in headers {
        if !framing(k) {
            field(k, v, out);
        }
    }
    let sized = has_body(status);
    if sized {
        out.put(b"content-length: ");
        decimal(body.len() as u64, out);
        out.put(b"\r\n");
    }
    out.put(b"connection: close\r\n\r\n");
    if sized && !head {
        out.put(body);
    }
}

/// A server's answer to a request it does not hand on (AR-56).
pub(crate) fn write_refusal(status: u16, out: &mut impl Sink) {
    write_response(status, core::iter::empty(), b"", false, out);
}

/// Splits `s` at its first line feed: the line, without a CR before the
/// feed, and what follows; `None` with no feed.
fn line(s: &[u8]) -> Option<(&[u8], &[u8])> {
    let nl = s.iter().position(|b| *b == b'\n')?;
    let l = s.get(..nl)?;
    let l = l.strip_suffix(b"\r").unwrap_or(l);
    Some((l, s.get(nl + 1..)?))
}

fn trim(mut s: &[u8]) -> &[u8] {
    while let [b' ' | b'\t', rest @ ..] = s {
        s = rest;
    }
    while let [rest @ .., b' ' | b'\t'] = s {
        s = rest;
    }
    s
}

/// The name and trimmed value of header line `l`, or `None` when it is
/// not one a program can be given: a token, a colon, then a value of
/// UTF-8 with no control byte but tab.
fn split_field(l: &[u8]) -> Option<(&[u8], &[u8])> {
    let colon = l.iter().position(|b| *b == b':')?;
    let name = l.get(..colon)?;
    let value = trim(l.get(colon + 1..)?);
    if !token(name) || value.iter().any(control) || core::str::from_utf8(value).is_err() {
        return None;
    }
    Some((name, value))
}

/// The header lines of a head, each a name and trimmed value, in order.
pub(crate) struct Fields<'a> {
    rest: &'a [u8],
}

impl<'a> Iterator for Fields<'a> {
    type Item = (&'a [u8], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let (l, rest) = line(self.rest)?;
            self.rest = rest;
            if l.is_empty() {
                return None;
            }
            if let Some(f) = split_field(l) {
                return Some(f);
            }
        }
    }
}

/// The header lines of `head`, a head [`Reader::head`] gave.
pub(crate) fn fields(head: &[u8]) -> Fields<'_> {
    let rest = line(head).map_or(&b""[..], |(_, r)| r);
    Fields { rest }
}

/// Which side a reader reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    /// A response to a request; `head` when the request was `Head`.
    Response { head: bool },
    /// A request, read by a server.
    Request,
}

/// What [`Reader::feed`] made of the bytes so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The message goes on: read more.
    More,
    /// The message is whole.
    Done,
    /// The message is bad; nothing more of it is read.
    Bad(Fault),
}

/// A chunked body's state (RFC 9112, 7.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chunk {
    /// At a chunk-size line.
    Size,
    /// In a chunk's data.
    Data(u64),
    /// After a chunk's data, at its CRLF.
    End,
    /// In the trailer lines, this many bytes of them read.
    Trailer(usize),
}

/// How a body ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Body {
    Empty,
    Length(u64),
    ToEnd,
    Chunked(Chunk),
}

/// Reads one message from an append-only buffer, fed as it grows.
#[derive(Debug)]
pub(crate) struct Reader {
    side: Side,
    /// Where the current head starts: past any interim responses.
    start: usize,
    /// Where the search for the head's end goes on.
    scan: usize,
    /// The final head, `start..end`, once read.
    head: Option<(usize, usize)>,
    /// Where the body's unread bytes start.
    at: usize,
    body: Body,
    /// Body bytes given so far.
    got: u64,
    status: u16,
    method: Option<Method>,
    http10: bool,
}

impl Reader {
    pub(crate) fn new(side: Side) -> Reader {
        Reader {
            side,
            start: 0,
            scan: 0,
            head: None,
            at: 0,
            body: Body::Empty,
            got: 0,
            status: 0,
            method: None,
            http10: false,
        }
    }

    /// Reads on in `buf`, which holds every byte received so far, `eof`
    /// when the peer has sent its last; body bytes go to `out`.
    pub(crate) fn feed(&mut self, buf: &[u8], eof: bool, out: &mut impl Sink) -> Step {
        match self.feed_head(buf, eof) {
            Ok(true) => {}
            Ok(false) => return Step::More,
            Err(f) => return Step::Bad(f),
        }
        match self.feed_body(buf, eof, out) {
            Ok(true) => Step::Done,
            Ok(false) if eof => Step::Bad(Fault::Early),
            Ok(false) if buf.len() as u64 > MAX_HELD => Step::Bad(Fault::BodyTooLarge),
            Ok(false) => Step::More,
            Err(f) => Step::Bad(f),
        }
    }

    /// Reads the head once it is all here: true when it is. Interim
    /// responses count toward [`MAX_HEAD`] with the head that follows.
    fn feed_head(&mut self, buf: &[u8], eof: bool) -> Result<bool, Fault> {
        while self.head.is_none() {
            let Some(end) = self.head_end(buf) else {
                if buf.len() > MAX_HEAD {
                    return Err(Fault::HeadTooLarge);
                }
                if eof {
                    return Err(Fault::Early);
                }
                return Ok(false);
            };
            if end > MAX_HEAD {
                return Err(Fault::HeadTooLarge);
            }
            let head = buf.get(self.start..end).unwrap_or_default();
            let interim = self.parse_head(head)?;
            if interim {
                self.start = end;
                self.scan = end;
            } else {
                self.head = Some((self.start, end));
                self.at = end;
            }
        }
        Ok(true)
    }

    /// The end of the head from `start`, just past its blank line.
    fn head_end(&mut self, buf: &[u8]) -> Option<usize> {
        loop {
            let rest = buf.get(self.scan..)?;
            let nl = rest.iter().position(|b| *b == b'\n')?;
            let l = rest.get(..nl)?;
            let first = self.scan == self.start;
            self.scan += nl + 1;
            if !first && (l.is_empty() || l == b"\r") {
                return Some(self.scan);
            }
        }
    }

    /// Checks a whole head and sets the body's framing: true for an
    /// interim response, which is skipped (AR-54).
    fn parse_head(&mut self, head: &[u8]) -> Result<bool, Fault> {
        let (start, mut rest) = line(head).ok_or(Fault::StartLine)?;
        match self.side {
            Side::Response { .. } => self.status_line(start)?,
            Side::Request => self.request_line(start)?,
        }
        let mut count = 0;
        let mut hosts = 0;
        let mut te: Option<&[u8]> = None;
        let mut cl: Option<&[u8]> = None;
        let mut cl_bad = false;
        while let Some((l, r)) = line(rest) {
            rest = r;
            if l.is_empty() {
                break;
            }
            count += 1;
            if count > MAX_FIELDS {
                return Err(Fault::HeadTooLarge);
            }
            let (name, value) = split_field(l).ok_or(Fault::Header)?;
            if name.eq_ignore_ascii_case(b"host") {
                hosts += 1;
            } else if name.eq_ignore_ascii_case(b"transfer-encoding") {
                // The last coding of the last header (RFC 9112, 6.1).
                if let Some(c) = value
                    .rsplit(|b| *b == b',')
                    .map(trim)
                    .find(|c| !c.is_empty())
                {
                    te = Some(c);
                } else {
                    te = Some(b"");
                }
            } else if name.eq_ignore_ascii_case(b"content-length") {
                let digits = !value.is_empty() && value.iter().all(u8::is_ascii_digit);
                if !digits || cl.is_some_and(|c| c != value) {
                    cl_bad = true;
                }
                cl = Some(value);
            }
        }
        if let Side::Response { .. } = self.side
            && (100..200).contains(&self.status)
        {
            return Ok(true);
        }
        if self.side == Side::Request {
            if self.method.is_none() {
                return Err(Fault::Method);
            }
            if hosts > 1 || hosts == 0 && !self.http10 {
                return Err(Fault::Host);
            }
        }
        self.body = match self.side {
            Side::Response { head } if head || !has_body(self.status) => Body::Empty,
            _ => match (te, cl) {
                (Some(c), _) if c.eq_ignore_ascii_case(b"chunked") => Body::Chunked(Chunk::Size),
                (Some(_), _) => return Err(Fault::Coding),
                (None, Some(_)) if cl_bad => return Err(Fault::Length),
                (None, Some(c)) => Body::Length(length(c)?),
                (None, None) if self.side == Side::Request => Body::Empty,
                (None, None) => Body::ToEnd,
            },
        };
        Ok(false)
    }

    /// `HTTP/1.x <status> <reason>`.
    fn status_line(&mut self, l: &[u8]) -> Result<(), Fault> {
        let rest = l
            .strip_prefix(b"HTTP/1.1 ")
            .or_else(|| l.strip_prefix(b"HTTP/1.0 "))
            .ok_or(Fault::StartLine)?;
        let n = rest
            .iter()
            .position(|b| !b.is_ascii_digit())
            .unwrap_or(rest.len());
        let (digits, after) = rest.split_at(n);
        if digits.is_empty() || !(after.is_empty() || after.starts_with(b" ")) {
            return Err(Fault::StartLine);
        }
        let status = digits.iter().fold(0u32, |a, d| {
            a.saturating_mul(10).saturating_add(u32::from(d - b'0'))
        });
        if !(100..=599).contains(&status) {
            return Err(Fault::Status);
        }
        self.status = u16::try_from(status).unwrap_or(0);
        Ok(())
    }

    /// `<method> <target> HTTP/1.x`, the target origin- or absolute-form
    /// and printable ASCII.
    fn request_line(&mut self, l: &[u8]) -> Result<(), Fault> {
        let mut parts = l.split(|b| *b == b' ');
        let (Some(m), Some(t), Some(v), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(Fault::StartLine);
        };
        let absolute = |s: &[u8]| {
            ["http://", "https://"].iter().any(|p| {
                s.get(..p.len())
                    .is_some_and(|h| h.eq_ignore_ascii_case(p.as_bytes()))
            })
        };
        let target_ok =
            (t.starts_with(b"/") || absolute(t)) && t.iter().all(|b| (0x21..=0x7e).contains(b));
        // `HTTP/<digit>.<digit>` (RFC 9112, 2.3).
        let version = matches!(v, [b'H', b'T', b'T', b'P', b'/', a, b'.', b]
            if a.is_ascii_digit() && b.is_ascii_digit());
        if !token(m) || !target_ok || !version {
            return Err(Fault::StartLine);
        }
        if v != b"HTTP/1.1" && v != b"HTTP/1.0" {
            return Err(Fault::Version);
        }
        self.http10 = v == b"HTTP/1.0";
        self.method = Method::of_wire(m);
        Ok(())
    }

    /// Reads the body on: true at its end.
    fn feed_body(&mut self, buf: &[u8], eof: bool, out: &mut impl Sink) -> Result<bool, Fault> {
        loop {
            let avail = buf.get(self.at..).unwrap_or_default();
            match self.body {
                Body::Empty => return Ok(true),
                Body::Length(left) => {
                    let n = avail.len().min(usize::try_from(left).unwrap_or(usize::MAX));
                    out.put(avail.get(..n).unwrap_or_default());
                    self.at += n;
                    let left = left - n as u64;
                    self.body = Body::Length(left);
                    return Ok(left == 0);
                }
                Body::ToEnd => {
                    self.got = self.got.saturating_add(avail.len() as u64);
                    if self.got > MAX_BODY {
                        return Err(Fault::BodyTooLarge);
                    }
                    out.put(avail);
                    self.at += avail.len();
                    return Ok(eof);
                }
                Body::Chunked(Chunk::Size) => {
                    let Some((l, _)) = line(avail) else {
                        return short_line(avail);
                    };
                    let n = line_len(avail);
                    if n - 1 > MAX_CHUNK_LINE {
                        return Err(Fault::Chunked);
                    }
                    let size = chunk_size(l)?;
                    self.at += n;
                    self.got = self.got.saturating_add(size);
                    if self.got > MAX_BODY {
                        return Err(Fault::BodyTooLarge);
                    }
                    self.body = Body::Chunked(if size == 0 {
                        Chunk::Trailer(0)
                    } else {
                        Chunk::Data(size)
                    });
                }
                Body::Chunked(Chunk::Data(left)) => {
                    let n = avail.len().min(usize::try_from(left).unwrap_or(usize::MAX));
                    out.put(avail.get(..n).unwrap_or_default());
                    self.at += n;
                    let left = left - n as u64;
                    if left > 0 {
                        self.body = Body::Chunked(Chunk::Data(left));
                        return Ok(false);
                    }
                    self.body = Body::Chunked(Chunk::End);
                }
                Body::Chunked(Chunk::End) => {
                    match avail {
                        [b'\r', b'\n', ..] => self.at += 2,
                        [b'\n', ..] => self.at += 1,
                        [] | [b'\r'] => return Ok(false),
                        _ => return Err(Fault::Chunked),
                    }
                    self.body = Body::Chunked(Chunk::Size);
                }
                Body::Chunked(Chunk::Trailer(seen)) => {
                    let Some((l, _)) = line(avail) else {
                        if seen + avail.len() > MAX_HEAD {
                            return Err(Fault::Chunked);
                        }
                        return Ok(false);
                    };
                    let n = line_len(avail);
                    self.at += n;
                    if l.is_empty() {
                        self.body = Body::Empty;
                        return Ok(true);
                    }
                    if seen + n > MAX_HEAD {
                        return Err(Fault::Chunked);
                    }
                    self.body = Body::Chunked(Chunk::Trailer(seen + n));
                }
            }
        }
    }

    /// The head read, from `buf`: the start line and header lines.
    pub(crate) fn head<'b>(&self, buf: &'b [u8]) -> &'b [u8] {
        self.head
            .and_then(|(s, e)| buf.get(s..e))
            .unwrap_or_default()
    }

    /// A response's status.
    pub(crate) fn status(&self) -> u16 {
        self.status
    }

    /// A request's method.
    pub(crate) fn method(&self) -> Option<Method> {
        self.method
    }

    /// The URL a server's handler is given (AR-56): `http://<host><target>`
    /// for an origin-form target, the target itself for an absolute-form
    /// one; `fallback` (`<host>:<port>` of the serve) stands for the host
    /// of an HTTP/1.0 request that names none.
    pub(crate) fn url(&self, buf: &[u8], fallback: &[u8], out: &mut impl Sink) {
        let head = self.head(buf);
        let start = line(head).map_or(&b""[..], |(l, _)| l);
        let target = start.split(|b| *b == b' ').nth(1).unwrap_or_default();
        if !target.starts_with(b"/") {
            out.put(target);
            return;
        }
        let host = fields(head)
            .find(|(k, _)| k.eq_ignore_ascii_case(b"host"))
            .map_or(fallback, |(_, v)| v);
        out.put(b"http://");
        out.put(host);
        out.put(target);
    }
}

/// The bytes of `s`'s first line, its feed included.
fn line_len(s: &[u8]) -> usize {
    s.iter()
        .position(|b| *b == b'\n')
        .map_or(s.len(), |n| n + 1)
}

/// A chunk-size line not yet ended: more to read, unless it is already
/// too long to be one.
fn short_line(s: &[u8]) -> Result<bool, Fault> {
    if s.len() > MAX_CHUNK_LINE {
        Err(Fault::Chunked)
    } else {
        Ok(false)
    }
}

/// A chunk-size line's size: 1 to 16 hex digits, then optional blanks and
/// an extension, which is ignored (RFC 9112, 7.1.1).
fn chunk_size(l: &[u8]) -> Result<u64, Fault> {
    let n = l
        .iter()
        .position(|b| !b.is_ascii_hexdigit())
        .unwrap_or(l.len());
    let (digits, after) = l.split_at(n);
    let after = trim(after);
    if digits.is_empty() || digits.len() > 16 || !(after.is_empty() || after.starts_with(b";")) {
        return Err(Fault::Chunked);
    }
    Ok(digits.iter().fold(0u64, |a, d| {
        let v = match d {
            b'0'..=b'9' => d - b'0',
            b'a'..=b'f' => d - b'a' + 10,
            _ => d.wrapping_sub(b'A').wrapping_add(10),
        };
        (a << 4) | u64::from(v)
    }))
}

/// A `content-length` of digits: its value, too large past [`MAX_BODY`]
/// or past any integer.
fn length(c: &[u8]) -> Result<u64, Fault> {
    let mut n: u64 = 0;
    for d in c {
        n = n
            .checked_mul(10)
            .and_then(|n| n.checked_add(u64::from(d - b'0')))
            .ok_or(Fault::BodyTooLarge)?;
    }
    if n > MAX_BODY {
        return Err(Fault::BodyTooLarge);
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Buf(Vec<u8>);

    impl Sink for Buf {
        fn put(&mut self, bytes: &[u8]) {
            self.0.extend_from_slice(bytes);
        }
    }

    /// Reads `msg` whole: the step and the body.
    fn read(side: Side, msg: &[u8]) -> (Step, Vec<u8>) {
        let mut out = Buf(Vec::new());
        let mut r = Reader::new(side);
        let mut step = r.feed(msg, false, &mut out);
        if step == Step::More {
            step = r.feed(msg, true, &mut out);
        }
        (step, out.0)
    }

    /// Reads `msg` a byte at a time.
    fn read_bytewise(side: Side, msg: &[u8]) -> (Step, Vec<u8>) {
        let mut out = Buf(Vec::new());
        let mut r = Reader::new(side);
        for n in 1..=msg.len() {
            match r.feed(&msg[..n], false, &mut out) {
                Step::More => {}
                s => return (s, out.0),
            }
        }
        (r.feed(msg, true, &mut out), out.0)
    }

    const RESP: Side = Side::Response { head: false };

    const GOOD: [&[u8]; 6] = [
        b"HTTP/1.1 200 OK\r\nx-a: 1\r\ncontent-length: 5\r\n\r\nhello",
        b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\ncontent-length: 5\r\n\r\nhello",
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5;x=y\r\nhello\r\n6\r\n world\r\n0\r\nx-t: 1\r\n\r\n",
        b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok",
        b"HTTP/1.1 204 No Content\r\nx-e: 5\r\n\r\n",
        b"HTTP/1.0 200 OK\n\nold",
    ];

    #[test]
    fn good_responses_read_whole_and_byte_by_byte() {
        let bodies: [&[u8]; 6] = [b"hello", b"hello", b"hello world", b"ok", b"", b"old"];
        for (msg, want) in GOOD.iter().zip(bodies) {
            assert_eq!(read(RESP, msg), (Step::Done, want.to_vec()), "{msg:?}");
            assert_eq!(
                read_bytewise(RESP, msg),
                (Step::Done, want.to_vec()),
                "{msg:?}"
            );
        }
    }

    #[test]
    fn every_proper_prefix_of_a_framed_response_wants_more() {
        for msg in GOOD.iter().take(5) {
            for n in 0..msg.len() {
                let mut r = Reader::new(RESP);
                let step = r.feed(&msg[..n], false, &mut Buf(Vec::new()));
                assert_eq!(step, Step::More, "{msg:?} at {n}");
            }
        }
    }

    #[test]
    fn headers_come_trimmed_and_in_order() {
        let msg = b"HTTP/1.1 200 OK\r\nx-a:  1 \r\nX-B:\t2\r\ncontent-length: 0\r\n\r\n";
        let mut r = Reader::new(RESP);
        assert_eq!(r.feed(msg, false, &mut Buf(Vec::new())), Step::Done);
        let got: Vec<_> = fields(r.head(msg))
            .filter(|(k, _)| shown(k, false))
            .collect();
        assert_eq!(
            got,
            vec![(&b"x-a"[..], &b"1"[..]), (&b"X-B"[..], &b"2"[..])]
        );
        assert_eq!(r.status(), 200);
    }

    #[test]
    fn a_head_response_and_a_304_have_no_body() {
        let msg = b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\n";
        assert_eq!(
            read(Side::Response { head: true }, msg),
            (Step::Done, Vec::new())
        );
        let msg = b"HTTP/1.1 304 Not Modified\r\ncontent-length: 5\r\n\r\n";
        assert_eq!(read(RESP, msg), (Step::Done, Vec::new()));
    }

    #[test]
    fn each_bad_response_gives_its_reason() {
        let ok = "HTTP/1.1 200 OK\r\n";
        let cases: Vec<(String, &str)> = vec![
            (
                "SSH-2.0-OpenSSH_9.0\r\n\r\n".into(),
                "the response is not HTTP/1.1",
            ),
            (format!("{ok}no colon here\r\n\r\n"), RESPONSE_HEADER),
            (
                format!("{ok}content-length: 10\r\n\r\nabc"),
                "the response ended early",
            ),
            (
                format!("{ok}transfer-encoding: chunked\r\n\r\nzz\r\nabc\r\n0\r\n\r\n"),
                "the response body is not valid chunked encoding",
            ),
            (
                format!(
                    "{ok}transfer-encoding: chunked\r\n\r\n10000000000000000\r\nabc\r\n0\r\n\r\n"
                ),
                "the response body is not valid chunked encoding",
            ),
            (
                "HTTP/1.1 99 Odd\r\n\r\n".into(),
                "the response status is out of range",
            ),
            (
                "HTTP/1.1 600 Odd\r\n\r\n".into(),
                "the response status is out of range",
            ),
            (
                format!("{ok}transfer-encoding: gzip\r\n\r\nabc"),
                "the response uses a transfer coding other than chunked",
            ),
            (
                format!("{ok}content-length: 3\r\ncontent-length: 4\r\n\r\nabcd"),
                "the response content-length is not valid",
            ),
            (
                format!("{ok}content-length: 3x\r\n\r\nabc"),
                "the response content-length is not valid",
            ),
            (
                format!("{ok}content-length: 99999999999999999999\r\n\r\nabc"),
                "the response body is too large",
            ),
            (
                format!("{ok}content-length: 16777217\r\n\r\n"),
                "the response body is too large",
            ),
            (
                format!("{ok}x-big: {}\r\n\r\n", "a".repeat(MAX_HEAD)),
                "the response head is too large",
            ),
            (
                format!("{ok}{}\r\n", "x: 1\r\n".repeat(101)),
                "the response head is too large",
            ),
            ("".into(), "the response ended early"),
        ];
        for (msg, why) in cases {
            match read(RESP, msg.as_bytes()).0 {
                Step::Bad(f) => assert_eq!(f.reason(), why, "{msg:?}"),
                s => panic!("{msg:?}: {s:?}"),
            }
        }
    }

    #[test]
    fn a_head_too_large_is_seen_before_its_end_arrives() {
        let msg = format!("HTTP/1.1 200 OK\r\nx: {}", "a".repeat(MAX_HEAD));
        let mut r = Reader::new(RESP);
        let step = r.feed(msg.as_bytes(), false, &mut Buf(Vec::new()));
        assert_eq!(step, Step::Bad(Fault::HeadTooLarge));
    }

    #[test]
    fn a_body_read_to_the_end_past_the_limit_is_too_large() {
        let mut msg = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        msg.resize(msg.len() + MAX_BODY as usize + 1, b'a');
        let mut r = Reader::new(RESP);
        let step = r.feed(&msg, false, &mut Buf(Vec::new()));
        assert_eq!(step, Step::Bad(Fault::BodyTooLarge));
    }

    /// Feeds `side` a head, then `unit` again and again, 64 KiB at a time
    /// as a socket would: the step that ends it and the bytes then held.
    fn endless(side: Side, head: &[u8], unit: &[u8]) -> (Step, usize) {
        let mut r = Reader::new(side);
        let mut buf = head.to_vec();
        let mut out = Buf(Vec::new());
        let read = unit.repeat((64 * 1024 / unit.len()).max(1));
        loop {
            match r.feed(&buf, false, &mut out) {
                Step::More => buf.extend_from_slice(&read),
                s => return (s, buf.len()),
            }
            assert!(buf.len() < 64 * 1024 * 1024, "unbounded");
        }
    }

    #[test]
    fn endless_framing_is_refused_with_the_buffer_bounded() {
        let ext = format!("1;{}\r\na\r\n", "x".repeat(4000));
        let cases: [(Side, &[u8], &[u8], Fault); 3] = [
            (
                RESP,
                b"",
                b"HTTP/1.1 100 Continue\r\n\r\n",
                Fault::HeadTooLarge,
            ),
            (
                RESP,
                b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n",
                ext.as_bytes(),
                Fault::BodyTooLarge,
            ),
            (
                Side::Request,
                b"POST / HTTP/1.1\r\nhost: a\r\ntransfer-encoding: chunked\r\n\r\n",
                ext.as_bytes(),
                Fault::BodyTooLarge,
            ),
        ];
        for (side, head, unit, fault) in cases {
            let limit = if fault == Fault::HeadTooLarge {
                MAX_HEAD
            } else {
                MAX_HELD as usize
            };
            let (step, held) = endless(side, head, unit);
            assert_eq!(step, Step::Bad(fault), "{side:?}");
            assert!(held <= limit + 64 * 1024, "{side:?} held {held}");
        }
    }

    #[test]
    fn chunked_framing_is_read_to_its_limits() {
        let ok = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n";
        // A chunk-size line of `MAX_CHUNK_LINE` bytes, its CR included.
        let longest = format!("1;{}\r\n", "x".repeat(MAX_CHUNK_LINE - 3));
        let longer = format!("1;{}\r\n", "x".repeat(MAX_CHUNK_LINE - 2));
        let cases: Vec<(String, Step)> = vec![
            (format!("{ok}{longest}a\r\n0\r\n\r\n"), Step::Done),
            (
                format!("{ok}{longer}a\r\n0\r\n\r\n"),
                Step::Bad(Fault::Chunked),
            ),
            (
                format!("{ok}1;{}", "x".repeat(MAX_CHUNK_LINE)),
                Step::Bad(Fault::Chunked),
            ),
            (
                format!("{ok}3\r\nabcXY0\r\n\r\n"),
                Step::Bad(Fault::Chunked),
            ),
            (format!("{ok}3\r\nabc\n0\r\n\r\n"), Step::Done),
            (
                format!("{ok}0\r\nx-t: {}\r\n\r\n", "a".repeat(MAX_HEAD)),
                Step::Bad(Fault::Chunked),
            ),
            (
                format!("{ok}0\r\n{}\r\n", "x-t: 1\r\n".repeat(MAX_HEAD / 8 + 1)),
                Step::Bad(Fault::Chunked),
            ),
        ];
        for (msg, want) in cases {
            let m = msg.as_bytes();
            assert_eq!(read(RESP, m).0, want, "{:.80}", msg);
            if m.len() < 3 * MAX_CHUNK_LINE {
                assert_eq!(read_bytewise(RESP, m).0, want, "{:.80}", msg);
            }
        }
    }

    #[test]
    fn several_interim_responses_are_skipped() {
        let msg = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nlink: x\r\n\r\nHTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";
        assert_eq!(read(RESP, msg), (Step::Done, b"ok".to_vec()));
        assert_eq!(read_bytewise(RESP, msg), (Step::Done, b"ok".to_vec()));
        let mut r = Reader::new(RESP);
        r.feed(msg, false, &mut Buf(Vec::new()));
        assert_eq!(r.status(), 200);
    }

    fn request_status(msg: &[u8]) -> Option<u16> {
        match read(Side::Request, msg).0 {
            Step::Bad(f) => Some(f.status()),
            _ => None,
        }
    }

    #[test]
    fn bad_requests_get_their_statuses() {
        let cases: Vec<(Vec<u8>, u16)> =
            vec![
            (b"hello there\r\n\r\n".to_vec(), 400),
            (b"TRACE / HTTP/1.1\r\nhost: a\r\n\r\n".to_vec(), 501),
            (b"get / HTTP/1.1\r\nhost: a\r\n\r\n".to_vec(), 501),
            (b"GET / HTTP/1.1\r\n\r\n".to_vec(), 400),
            (
                b"GET / HTTP/1.1\r\nhost: a\r\nbad line\r\n\r\n".to_vec(),
                400,
            ),
            (
                format!("GET / HTTP/1.1\r\nx: {}\r\n\r\n", "a".repeat(MAX_HEAD)).into_bytes(),
                431,
            ),
            (
                format!(
                    "GET / HTTP/1.1\r\nhost: a\r\n{}\r\n",
                    "x: 1\r\n".repeat(100)
                )
                .into_bytes(),
                431,
            ),
            (
                b"POST / HTTP/1.1\r\nhost: a\r\ncontent-length: 20000000\r\n\r\n".to_vec(),
                413,
            ),
            (
                b"POST / HTTP/1.1\r\nhost: a\r\ntransfer-encoding: gzip\r\n\r\n".to_vec(),
                501,
            ),
            (b"GET * HTTP/1.1\r\nhost: a\r\n\r\n".to_vec(), 400),
            (b"OPTIONS * HTTP/1.1\r\nhost: a\r\n\r\n".to_vec(), 400),
            (
                b"POST / HTTP/1.1\r\nhost: a\r\ncontent-length: 3x\r\n\r\nabc".to_vec(),
                400,
            ),
            (
                b"POST / HTTP/1.1\r\nhost: a\r\ncontent-length: 3\r\ncontent-length: 4\r\n\r\nabcd"
                    .to_vec(),
                400,
            ),
            (
                b"POST / HTTP/1.1\r\nhost: a\r\ntransfer-encoding: chunked\r\n\r\nzz\r\n".to_vec(),
                400,
            ),
            (
                b"POST / HTTP/1.1\r\nhost: a\r\ntransfer-encoding: chunked\r\n\r\n1000001\r\n"
                    .to_vec(),
                413,
            ),
            (b"GET / HTTP/1.1\r\nhost: a\r\nhost: a\r\n\r\n".to_vec(), 400),
            (
                b"POST / HTTP/1.1\r\nhost: a\r\ncontent-length: 10\r\n\r\nabc".to_vec(),
                400,
            ),
            (b"GET / HTTP/2.0\r\nhost: a\r\n\r\n".to_vec(), 505),
            (b"GET / HTTP/0.9\r\nhost: a\r\n\r\n".to_vec(), 505),
            (b"GET / HTTP/1.10\r\nhost: a\r\n\r\n".to_vec(), 400),
            (b"GET / http/1.1\r\nhost: a\r\n\r\n".to_vec(), 400),
            (b"GET / HTTP/1.1\r\nhost: a\r\nx: a\x01b\r\n\r\n".to_vec(), 400),
        ];
        for (msg, want) in cases {
            assert_eq!(
                request_status(&msg),
                Some(want),
                "{:?}",
                String::from_utf8_lossy(&msg)
            );
        }
    }

    #[test]
    fn requests_give_their_urls() {
        let cases: [(&[u8], &[u8]); 4] = [
            (b"GET /a?b HTTP/1.1\r\nHost: h:1\r\n\r\n", b"http://h:1/a?b"),
            (b"GET /old HTTP/1.0\r\n\r\n", b"http://s:2/old"),
            (b"GET http://x/y HTTP/1.1\r\nhost: h\r\n\r\n", b"http://x/y"),
            (b"POST /p HTTP/1.1\r\nhost: h\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n", b"http://h/p"),
        ];
        for (msg, want) in cases {
            let mut r = Reader::new(Side::Request);
            assert_eq!(r.feed(msg, false, &mut Buf(Vec::new())), Step::Done);
            let mut url = Buf(Vec::new());
            r.url(msg, b"s:2", &mut url);
            assert_eq!(url.0, want.to_vec());
        }
    }

    #[test]
    fn host_is_needed_from_http_1_1_on() {
        let cases: [(&[u8], Step); 4] = [
            (b"GET / HTTP/1.1\r\n\r\n", Step::Bad(Fault::Host)),
            (b"GET / HTTP/1.0\r\n\r\n", Step::Done),
            (b"GET http://x/y HTTP/1.0\r\n\r\n", Step::Done),
            (b"GET http://x/y HTTP/1.1\r\n\r\n", Step::Bad(Fault::Host)),
        ];
        for (msg, want) in cases {
            assert_eq!(
                read(Side::Request, msg).0,
                want,
                "{:?}",
                String::from_utf8_lossy(msg)
            );
        }
    }

    #[test]
    fn a_request_without_framing_has_no_body() {
        let msg = b"GET / HTTP/1.1\r\nhost: a\r\n\r\n";
        let mut r = Reader::new(Side::Request);
        assert_eq!(r.feed(msg, false, &mut Buf(Vec::new())), Step::Done);
        assert_eq!(r.method(), Some(Method::Get));
        let shown_: Vec<_> = fields(r.head(msg))
            .filter(|(k, _)| shown(k, true))
            .collect();
        assert!(shown_.is_empty());
    }

    #[test]
    fn requests_are_written_as_ar_52_says() {
        let t = target(b"HTTP://h:1/\xc3\xa9?q=1#frag").unwrap();
        let hs: [(&[u8], &[u8]); 2] = [(b"x-a", b"1"), (b"Content-Length", b"9")];
        let mut out = Buf(Vec::new());
        write_request(Method::Post, &t, hs.iter().copied(), b"abc", &mut out);
        assert_eq!(
            String::from_utf8(out.0).unwrap(),
            "POST /%C3%A9?q=1 HTTP/1.1\r\nhost: h:1\r\nx-a: 1\r\ncontent-length: 3\r\nconnection: close\r\n\r\nabc"
        );
        let t = target(b"http://h?x=1").unwrap();
        let hs: [(&[u8], &[u8]); 1] = [(b"Host", b"other")];
        let mut out = Buf(Vec::new());
        write_request(Method::Get, &t, hs.iter().copied(), b"", &mut out);
        assert_eq!(
            String::from_utf8(out.0).unwrap(),
            "GET /?x=1 HTTP/1.1\r\nHost: other\r\nconnection: close\r\n\r\n"
        );
        assert!(!t.https && target(b"https://h/").unwrap().https);
    }

    #[test]
    fn responses_are_written_as_ar_56_says() {
        let hs: [(&[u8], &[u8]); 2] = [(b"x-a", b"1"), (b"connection", b"keep-alive")];
        let mut out = Buf(Vec::new());
        write_response(201, hs.iter().copied(), b"hi", false, &mut out);
        assert_eq!(
            String::from_utf8(out.0).unwrap(),
            "HTTP/1.1 201 Created\r\nx-a: 1\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi"
        );
        let mut out = Buf(Vec::new());
        write_response(299, core::iter::empty(), b"hi", true, &mut out);
        assert_eq!(
            String::from_utf8(out.0).unwrap(),
            "HTTP/1.1 299 \r\ncontent-length: 2\r\nconnection: close\r\n\r\n"
        );
        for (status, line) in [(204, "204 No Content"), (304, "304 Not Modified")] {
            let mut out = Buf(Vec::new());
            write_response(status, hs.iter().copied(), b"nobody", false, &mut out);
            assert_eq!(
                String::from_utf8(out.0).unwrap(),
                format!("HTTP/1.1 {line}\r\nx-a: 1\r\nconnection: close\r\n\r\n")
            );
        }
    }

    #[test]
    fn headers_are_checked_as_nh_9_and_ar_54_say() {
        // (name, value, NH-9, the real `Io`)
        let cases: [(&[u8], &[u8], bool, bool); 9] = [
            (b"content-type", b"text/plain; charset=utf-8", true, true),
            (b"x!#$%&'*+-.^_`|~9", b"", true, true),
            (b"x-tab", b"a\tb", true, true),
            (b"x-c", b"a\x01b", true, false),
            (b"x-del", b"a\x7fb", true, false),
            (b"x-cr", b"a\rb", false, false),
            (b"x-lf", b"a\nb", false, false),
            (b"a b", b"x", false, false),
            (b"", b"x", false, false),
        ];
        for (k, v, nh9, real) in cases {
            assert_eq!(header_ok(k, v), nh9, "{k:?} {v:?}");
            assert_eq!(header_ok_real(k, v), real, "{k:?} {v:?}");
            assert_eq!(response_ok(200, [(k, v)].into_iter()), real, "{k:?}");
        }
        for name in [&b"x:y"[..], b"x(y)", b"\xc3\xa9", b"x@y"] {
            assert!(!name_ok(name), "{name:?}");
        }
        for status in [100, 101, 199] {
            assert!(!response_ok(status, core::iter::empty()), "{status}");
        }
        assert!(response_ok(204, core::iter::empty()));
    }

    #[test]
    fn methods_keep_the_order_of_http_method() {
        let names: Vec<_> = METHODS.iter().map(|m| m.variant()).collect();
        assert_eq!(
            names,
            ["Get", "Post", "Put", "Patch", "Delete", "Head", "Options"]
        );
        for (i, m) in METHODS.iter().enumerate() {
            assert_eq!(Method::of_index(i), Some(*m));
            assert_eq!(m.index(), i);
        }
    }
}
