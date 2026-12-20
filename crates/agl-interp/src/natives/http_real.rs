//! `std.http` over host sockets under the real `Io` (DOC-SPEC 13
//! `std.http`; design 849): `send` and `get` as a client of one request
//! per connection, and `http.serve`'s listener and connection task, both
//! speaking HTTP/1.1 through the codec `agl-rt` shares ([`crate::http1`]).

use super::net::{self as n, Incoming, Outgoing, allows, call_handler, park, status_of, url_port};
use super::stream::{Res, take};
use crate::eval::{Eval, Interp};
use crate::host::net as host_net;
use crate::host::poll::Dir;
use crate::http1::{self, Method, Reader, Side, Sink, Step};
use crate::value::{Cap, Text, Value};
use agl_ir::Loc;
use std::sync::Arc;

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

/// Reads one message from `c` as `r` reads it, every byte into `buf` and
/// the body into `body`: the codec's last step (`Done` or `Bad`), or how
/// the connection failed.
fn read_message(
    i: &mut Interp<'_>,
    c: &host_net::Conn,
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
        match read_some(i, c, scope, loc)? {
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
    while left > 0 {
        match read_some(i, c, waiting, loc)? {
            Moved::Bytes(b) => left = left.saturating_sub(b.len()),
            _ => break,
        }
    }
    Ok(())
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
    /// URL and header checks: `https` is `Protocol` (AR-51), then the
    /// narrowing, the connect, one exchange (AR-52, AR-53), and the
    /// connection released. A failure after the connect is `Reset`; a
    /// cancelled exchange aborts the connection (AR-57).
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
        if t.https {
            return self.protocol(http1::HTTPS);
        }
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
        let mut wire = Out(Vec::new());
        http1::write_request(
            m,
            &t,
            header_pairs(&hs)?.into_iter(),
            body.bytes(),
            &mut wire,
        );
        let c = match self.host_open(net.scope, host, url_port(url.str()), loc)? {
            Ok(c) => c,
            Err(Some(e)) => return self.connect_failed(e),
            Err(None) => return Ok(self.cancelled()),
        };
        let mut r = Reader::new(Side::Response {
            head: m == Method::Head,
        });
        let (mut buf, mut body) = (Vec::new(), Out(Vec::new()));
        let read = match write_all(self, &c, &wire.0, net.scope, loc)? {
            Moved::End => read_message(self, &c, &mut r, &mut buf, &mut body, net.scope, loc)?,
            m => Err(m),
        };
        match read {
            Ok(Step::Done) => {}
            Ok(Step::Bad(f)) => {
                c.abort();
                return self.protocol(f.reason());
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
    match read_message(i, &c, &mut r, &mut buf, &mut body, scope, loc)? {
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
