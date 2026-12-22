//! `std.http` over host sockets under the real `Io` (DOC-SPEC 13
//! `std.http`; design 849): `send` and `get` as a client of one request
//! per connection, `https` over a rustls client (design 883), and
//! `http.serve`'s listener and connection task, all speaking HTTP/1.1
//! through the codec `agl-rt` shares ([`crate::http1`]).

use super::net::{self as n, Incoming, Outgoing, allows, call_handler, park, status_of, url_port};
use super::stream::{Res, take};
use crate::eval::{Eval, Interp};
use crate::host::net as host_net;
use crate::host::poll::Dir;
use crate::host::tls as host_tls;
use crate::http1::{self, Method, Reader, Side, Sink, Step};
use crate::value::{Cap, Text, Value};
use agl_ir::Loc;
use rustls::pki_types::ServerName;
use std::io::{Read as _, Write as _};
use std::sync::{Arc, OnceLock};

/// Bytes a codec writes or a reader's body.
struct Out(Vec<u8>);

impl Sink for Out {
    fn put(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
}

/// How a read or a write on a host connection went.
enum Moved {
    /// Bytes read.
    Bytes(Vec<u8>),
    /// The peer's end was read, or every byte written.
    End,
    /// The connection failed: `Reset` (AR-42).
    Failed,
    /// The TLS exchange failed: `Protocol` with this reason (AR-65).
    Tls(&'static str),
    /// The scope parked in was cancelled or ran past its deadline.
    Cancelled,
}

/// The most read at once.
const CHUNK: usize = 64 * 1024;

/// Up to [`CHUNK`] bytes from `c`, parking through `scope` while there
/// are none.
fn read_some(i: &mut Interp<'_>, c: &host_net::Conn, scope: u32, loc: Loc) -> Eval<Moved> {
    loop {
        match c.read(CHUNK) {
            Ok(b) if b.is_empty() => return Ok(Moved::End),
            Ok(b) => return Ok(Moved::Bytes(b)),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if park(i, c.level(), Dir::Read, scope, loc)? {
                    return Ok(Moved::Cancelled);
                }
            }
            Err(_) => return Ok(Moved::Failed),
        }
    }
}

/// Sends all of `data` on `c`, parking through `scope` while the host's
/// buffers are full: `End` once sent.
fn write_all(
    i: &mut Interp<'_>,
    c: &host_net::Conn,
    data: &[u8],
    scope: u32,
    loc: Loc,
) -> Eval<Moved> {
    let mut at = 0;
    while at < data.len() {
        match c.write(data.get(at..).unwrap_or_default()) {
            Ok(n) => at += n,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if park(i, c.level(), Dir::Write, scope, loc)? {
                    return Ok(Moved::Cancelled);
                }
            }
            Err(_) => return Ok(Moved::Failed),
        }
    }
    Ok(Moved::End)
}

/// The `Protocol` reasons of a TLS failure (AR-65).
const NOT_FOR_HOST: &str = "the server's certificate is not valid for the host";
const UNTRUSTED: &str = "the server's certificate is not trusted";
const TLS_FAILED: &str = "the TLS exchange failed";

/// The `Protocol` reason for a TLS failure `e` (AR-65).
fn tls_reason(e: &rustls::Error) -> &'static str {
    use rustls::CertificateError as C;
    match e {
        rustls::Error::InvalidCertificate(
            C::NotValidForName | C::NotValidForNameContext { .. },
        ) => NOT_FOR_HOST,
        rustls::Error::InvalidCertificate(_) => UNTRUSTED,
        _ => TLS_FAILED,
    }
}

/// The name a certificate must carry for `host` as a URL writes it: an IP
/// address (IPv6 without its brackets) or a DNS name; `None` for a host no
/// certificate can name, such as `127.1` (AR-64, AR-65).
fn server_name(host: &str) -> Option<ServerName<'static>> {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    ServerName::try_from(bare).ok().map(|n| n.to_owned())
}

/// The TLS client's configuration, made on the first `https` request
/// (AR-64): `ring`, TLS 1.2 and 1.3, the roots [`host_tls::roots`] reads;
/// `None` when rustls refuses it.
fn client_config() -> Option<Arc<rustls::ClientConfig>> {
    static CONFIG: OnceLock<Option<Arc<rustls::ClientConfig>>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let roots = host_tls::roots();
            // reason: `ring` is the chosen provider (AR-64); rustls
            // deprecates it for lacking post-quantum key exchange only.
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = rustls::ClientConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
                .ok()?
                .with_root_certificates(roots)
                .with_no_client_auth();
            Some(Arc::new(config))
        })
        .clone()
}

/// A TLS client over a connected socket, driven sans-I/O.
struct Tls {
    conn: rustls::ClientConnection,
    /// Bytes read from the socket that `conn` has not taken yet.
    pending: Vec<u8>,
}

/// A client's connection: the socket, or the socket under TLS. Every wait
/// parks through the caller's scope, the handshake's included (AR-57).
struct Wire<'c> {
    c: &'c host_net::Conn,
    tls: Option<Tls>,
}

impl Wire<'_> {
    /// Up to [`CHUNK`] bytes of the peer's (plain) text; the handshake runs
    /// first when it has not finished.
    fn read(&mut self, i: &mut Interp<'_>, scope: u32, loc: Loc) -> Eval<Moved> {
        let Some(t) = self.tls.as_mut() else {
            return read_some(i, self.c, scope, loc);
        };
        loop {
            let mut out = vec![0; CHUNK];
            match t.conn.reader().read(&mut out) {
                // `close_notify`, or the end without it (AR-66): the
                // HTTP framing judges what was read.
                Ok(0) => return Ok(Moved::End),
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(Moved::End),
                Ok(n) => {
                    out.truncate(n);
                    return Ok(Moved::Bytes(out));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => return Ok(Moved::Tls(TLS_FAILED)),
            }
            if let Some(m) = feed(i, self.c, t, scope, loc)? {
                return Ok(m);
            }
        }
    }

    /// Sends all of `data`: `End` once sent, after the handshake when it
    /// has not finished.
    fn write(&mut self, i: &mut Interp<'_>, data: &[u8], scope: u32, loc: Loc) -> Eval<Moved> {
        let Some(t) = self.tls.as_mut() else {
            return write_all(i, self.c, data, scope, loc);
        };
        if t.conn.writer().write_all(data).is_err() {
            return Ok(Moved::Tls(TLS_FAILED));
        }
        loop {
            match flush(i, self.c, t, scope, loc)? {
                Moved::End => {}
                m => return Ok(m),
            }
            if !t.conn.is_handshaking() {
                return Ok(Moved::End);
            }
            if let Some(m) = feed(i, self.c, t, scope, loc)? {
                return Ok(m);
            }
        }
    }
}

/// Sends what `t` has to send on `c`: `End` once sent.
fn flush(i: &mut Interp<'_>, c: &host_net::Conn, t: &mut Tls, scope: u32, loc: Loc) -> Eval<Moved> {
    while t.conn.wants_write() {
        let mut out = Vec::new();
        if t.conn.write_tls(&mut out).is_err() {
            return Ok(Moved::Tls(TLS_FAILED));
        }
        match write_all(i, c, &out, scope, loc)? {
            Moved::End => {}
            m => return Ok(m),
        }
    }
    Ok(Moved::End)
}

/// Gives `t` the next bytes from `c`, the pending ones first, and sends
/// what that makes it answer: `None` to go on, or how the exchange ended.
/// The peer's end is the end of the stream after the handshake and a
/// failed exchange during it (AR-65, AR-66).
fn feed(
    i: &mut Interp<'_>,
    c: &host_net::Conn,
    t: &mut Tls,
    scope: u32,
    loc: Loc,
) -> Eval<Option<Moved>> {
    if t.pending.is_empty() {
        match read_some(i, c, scope, loc)? {
            Moved::Bytes(b) => t.pending = b,
            Moved::End if t.conn.is_handshaking() => return Ok(Some(Moved::Tls(TLS_FAILED))),
            // An empty read tells rustls the stream ended.
            Moved::End => {}
            m => return Ok(Some(m)),
        }
    }
    let mut rest = t.pending.as_slice();
    let Ok(n) = t.conn.read_tls(&mut rest) else {
        return Ok(Some(Moved::Tls(TLS_FAILED)));
    };
    t.pending.drain(..n);
    if let Err(e) = t.conn.process_new_packets() {
        return Ok(Some(Moved::Tls(tls_reason(&e))));
    }
    match flush(i, c, t, scope, loc)? {
        Moved::End => Ok(None),
        m => Ok(Some(m)),
    }
}

/// Reads one message from `w` as `r` reads it, every byte into `buf` and
/// the body into `body`: the codec's last step (`Done` or `Bad`), or how
/// the connection failed.
fn read_message(
    i: &mut Interp<'_>,
    w: &mut Wire<'_>,
    r: &mut Reader,
    buf: &mut Vec<u8>,
    body: &mut Out,
    scope: u32,
    loc: Loc,
) -> Eval<Result<Step, Moved>> {
    let mut eof = false;
    loop {
        match r.feed(buf, eof, body) {
            Step::More => {}
            s => return Ok(Ok(s)),
        }
        match w.read(i, scope, loc)? {
            Moved::Bytes(b) => buf.extend_from_slice(&b),
            Moved::End => eof = true,
            m => return Ok(Err(m)),
        }
    }
}

/// Closes `c` after its last bytes were written (design 849, "Closing
/// gracefully"): finishes the write side, then reads and drops what the
/// peer still sends, to its end, at most 64 KiB and 1 s, so the close
/// sends no reset that could overtake the response.
fn close_gracefully(i: &mut Interp<'_>, c: &host_net::Conn, scope: u32, loc: Loc) -> Eval<()> {
    if c.shutdown_write().is_err() {
        return Ok(());
    }
    let waiting = i.world.child(scope, Some(i128::from(http1::DRAIN_NS)));
    let mut left = http1::MAX_DRAIN;
    let mut drained = Ok(());
    while left > 0 {
        match read_some(i, c, waiting, loc) {
            Ok(Moved::Bytes(b)) => left = left.saturating_sub(b.len()),
            Ok(_) => break,
            Err(e) => {
                drained = Err(e);
                break;
            }
        }
    }
    i.world.scopes.remove(waiting);
    drained
}

/// The headers of an `http` record as name and value bytes.
fn header_pairs(hs: &Value) -> Eval<Vec<(&[u8], &[u8])>> {
    let Value::List(hs) = hs else {
        return super::wrong();
    };
    hs.iter()
        .map(|h| match h {
            Value::Tuple(kv) => match (kv.first(), kv.get(1)) {
                (Some(Value::Str(k)), Some(Value::Str(v))) => Ok((k.bytes(), v.bytes())),
                _ => super::wrong(),
            },
            _ => super::wrong(),
        })
        .collect()
}

/// The headers of a head read that a program is given (AR-54).
fn shown_headers(head: &[u8], request: bool) -> Value {
    let hs = http1::fields(head)
        .filter(|(k, _)| http1::shown(k, request))
        .map(|(k, v)| {
            Value::Tuple(Arc::new(vec![
                Value::string(&String::from_utf8_lossy(k)),
                Value::string(&String::from_utf8_lossy(v)),
            ]))
        })
        .collect();
    Value::list(hs)
}

impl Interp<'_> {
    /// `http.send` under the real `Io`, after NH-2's switch point and its
    /// URL and header checks: the narrowing, the connect, for `https` a TLS
    /// client over the socket (AR-63 to AR-66), one exchange (AR-52,
    /// AR-53), and the connection released. A socket failure after the
    /// connect is `Reset`, a TLS one `Protocol`; a cancelled exchange aborts
    /// the connection (AR-57).
    pub(super) fn real_send(
        &mut self,
        net: &Cap,
        url: &Text,
        host: &str,
        req: &Value,
        loc: Loc,
    ) -> Eval<Value> {
        let hs = self.std_field(req, "headers")?;
        if !header_pairs(&hs)?
            .into_iter()
            .all(|(k, v)| http1::header_ok_real(k, v))
        {
            return self.protocol(http1::REQUEST_HEADER);
        }
        let Some(t) = http1::target(url.bytes()) else {
            return super::wrong();
        };
        if !allows(net, &host.to_ascii_lowercase()) {
            let cause = self.std_value("net.Error", "Denied", vec![Value::string(host)])?;
            return self.connect_failed(cause);
        }
        let m = match self.std_field(req, "method")? {
            Value::Data(ref d) => crate::value::data_name(self.prog(), d),
            _ => return super::wrong(),
        };
        let Some(m) = http1::METHODS.iter().copied().find(|x| x.variant() == m) else {
            return super::wrong();
        };
        let body = match self.std_field(req, "body")? {
            Value::Bytes(ref b) => b.clone(),
            _ => return super::wrong(),
        };
        let mut request = Out(Vec::new());
        http1::write_request(
            m,
            &t,
            header_pairs(&hs)?.into_iter(),
            body.bytes(),
            &mut request,
        );
        let c = match self.host_open(net.scope, host, url_port(url.str()), loc)? {
            Ok(c) => c,
            Err(Some(e)) => return self.connect_failed(e),
            Err(None) => return Ok(self.cancelled()),
        };
        let mut w = Wire { c: &c, tls: None };
        if t.https {
            let Some(name) = server_name(host) else {
                return self.protocol(NOT_FOR_HOST);
            };
            let made =
                client_config().and_then(|cfg| rustls::ClientConnection::new(cfg, name).ok());
            let Some(mut conn) = made else {
                return self.protocol(TLS_FAILED);
            };
            // The request is taken whole; `flush` sends it as it goes.
            conn.set_buffer_limit(None);
            w.tls = Some(Tls {
                conn,
                pending: Vec::new(),
            });
        }
        let mut r = Reader::new(Side::Response {
            head: m == Method::Head,
        });
        let (mut buf, mut body) = (Vec::new(), Out(Vec::new()));
        let read = match w.write(self, &request.0, net.scope, loc)? {
            Moved::End => read_message(self, &mut w, &mut r, &mut buf, &mut body, net.scope, loc)?,
            m => Err(m),
        };
        drop(w);
        match read {
            Ok(Step::Done) => {}
            Ok(Step::Bad(f)) => {
                c.abort();
                return self.protocol(f.reason());
            }
            Err(Moved::Tls(why)) => {
                c.abort();
                return self.protocol(why);
            }
            Err(Moved::Cancelled) => {
                c.abort();
                return Ok(self.cancelled());
            }
            Ok(Step::More) | Err(_) => {
                c.abort();
                let cause = self.std_value("net.Error", "Reset", Vec::new())?;
                return self.connect_failed(cause);
            }
        }
        drop(c);
        let fields = vec![
            Value::Int(i128::from(r.status()), agl_ir::IntTy::Int),
            shown_headers(r.head(&buf), false),
            Value::Bytes(Text::new(body.0)),
        ];
        let resp = self.std_value("http.Response", "", fields)?;
        Ok(self.result(Ok(resp)))
    }

    /// `Err(Connect(cause))`.
    fn connect_failed(&mut self, cause: Value) -> Eval<Value> {
        let e = self.std_value("http.Error", "Connect", vec![cause])?;
        Ok(self.result(Err(e)))
    }

    /// `http.serve` under the real `Io`, after its switch point: the host
    /// rule, a host listener (its error is `Connect(cause)`), then the
    /// serve loop, each connection a task of [`serve_conn`].
    pub(super) fn real_serve(
        &mut self,
        io: u32,
        host: &str,
        port: u16,
        handler: Value,
        loc: Loc,
    ) -> Eval<Value> {
        let cause = if n::host_name(host) {
            match self.host_bind(io, host, port, loc)? {
                Ok(l) => return self.serve_host(io, l, handler, format!("{host}:{port}"), loc),
                Err(Some(e)) => e,
                Err(None) => return Ok(self.cancelled()),
            }
        } else {
            n::not_a_host(self, host)?
        };
        self.connect_failed(cause)
    }
}

/// One connection of a real `http.serve` (design 849): reads one request;
/// a bad one is answered with its status (AR-56) and no handler call;
/// else the handler runs behind the isolation boundary with the task's
/// `Io` and its response is written; then the connection closes
/// gracefully. A handler trap, or a response with a header NH-9 rejects
/// (AR-60), is logged and aborts the connection, so the client reads
/// `Reset` (NS-5). `fallback` stands for a missing `host` (AR-56).
pub(crate) fn serve_conn(
    i: &mut Interp<'_>,
    handler: &Value,
    fallback: &str,
    args: Vec<Value>,
    loc: Loc,
) -> Eval<Value> {
    let mut args = args.into_iter();
    let io = args.next().unwrap_or_default();
    let item = args.next().unwrap_or_default();
    let Value::Res(h) = &item else {
        return super::wrong();
    };
    let Res::Conn(conn) = take(i, h.0)? else {
        return super::wrong();
    };
    let (Incoming::Host(mut rd), Outgoing::Host(mut wr)) = (conn.incoming, conn.outgoing) else {
        return super::wrong();
    };
    // An early return drops `wr` unfinished, which aborts the connection.
    rd.ended = true;
    let c = rd.conn();
    let scope = i.scope;
    let mut r = Reader::new(Side::Request);
    let (mut buf, mut body) = (Vec::new(), Out(Vec::new()));
    let mut wire = Out(Vec::new());
    let mut w = Wire { c: &c, tls: None };
    match read_message(i, &mut w, &mut r, &mut buf, &mut body, scope, loc)? {
        Ok(Step::Done) => {
            let Some(m) = r.method() else {
                return super::wrong();
            };
            let mut url = Out(Vec::new());
            r.url(&buf, fallback.as_bytes(), &mut url);
            let fields = vec![
                i.std_value("http.Method", m.variant(), Vec::new())?,
                Value::string(&String::from_utf8_lossy(&url.0)),
                shown_headers(r.head(&buf), true),
                Value::Bytes(Text::new(body.0)),
            ];
            let req = i.std_value("http.Request", "", fields)?;
            let Some(resp) = call_handler(i, handler, vec![io, req], loc)? else {
                return Ok(Value::Unit);
            };
            status_of(i, &resp, loc)?;
            let hs = i.std_field(&resp, "headers")?;
            let (Value::Int(status, _), Value::Bytes(ref b)) =
                (i.std_field(&resp, "status")?, i.std_field(&resp, "body")?)
            else {
                return super::wrong();
            };
            let status = u16::try_from(status).unwrap_or(500);
            let pairs = header_pairs(&hs)?;
            if !http1::response_ok(status, pairs.iter().copied()) {
                crate::host::log_line(http1::BAD_HANDLER_LINE);
                return Ok(Value::Unit);
            }
            let head = m == Method::Head;
            http1::write_response(status, pairs.into_iter(), b.bytes(), head, &mut wire);
        }
        // The peer went without a byte: nothing to answer.
        Ok(Step::Bad(_)) if buf.is_empty() => {
            wr.finished = true;
            return Ok(Value::Unit);
        }
        Ok(Step::Bad(f)) => http1::write_refusal(f.status(), &mut wire),
        Ok(Step::More) | Err(_) => return Ok(Value::Unit),
    }
    if !matches!(write_all(i, &c, &wire.0, scope, loc)?, Moved::End) {
        return Ok(Value::Unit);
    }
    wr.finished = true;
    close_gracefully(i, &c, scope, loc)?;
    Ok(Value::Unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::{CertificateError as C, Error as E};

    #[test]
    fn a_wrong_name_is_not_for_the_host() {
        let e = E::InvalidCertificate(C::NotValidForName);
        assert_eq!(tls_reason(&e), NOT_FOR_HOST);
        let e = E::InvalidCertificate(C::NotValidForNameContext {
            expected: ServerName::try_from("a.test").unwrap().to_owned(),
            presented: vec!["b.test".into()],
        });
        assert_eq!(tls_reason(&e), NOT_FOR_HOST);
    }

    #[test]
    fn every_other_certificate_fault_is_untrusted() {
        for c in [
            C::UnknownIssuer,
            C::Expired,
            C::NotValidYet,
            C::BadSignature,
            C::Revoked,
            C::BadEncoding,
        ] {
            assert_eq!(tls_reason(&E::InvalidCertificate(c)), UNTRUSTED);
        }
    }

    #[test]
    fn any_other_tls_error_is_a_failed_exchange() {
        for e in [
            E::InvalidMessage(rustls::InvalidMessage::InvalidContentType),
            E::AlertReceived(rustls::AlertDescription::HandshakeFailure),
            E::DecryptError,
            E::General("x".into()),
        ] {
            assert_eq!(tls_reason(&e), TLS_FAILED);
        }
    }

    #[test]
    fn hosts_become_dns_names_or_ip_addresses() {
        assert!(matches!(
            server_name("localhost"),
            Some(ServerName::DnsName(_))
        ));
        assert!(matches!(
            server_name("127.0.0.1"),
            Some(ServerName::IpAddress(_))
        ));
        assert!(matches!(
            server_name("[::1]"),
            Some(ServerName::IpAddress(_))
        ));
    }

    #[test]
    fn a_host_no_certificate_can_name_has_no_server_name() {
        for host in ["127.1", "0", "1.2.3", "[::1"] {
            assert!(server_name(host).is_none(), "{host}");
        }
    }
}
