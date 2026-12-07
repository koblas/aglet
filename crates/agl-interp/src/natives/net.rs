//! `std.net` and `std.http` on the simulated world (DOC-SPEC 8
//! "Narrowing", 9, 13 "Files and network"; design notes 047 and 048):
//! `testing.host`, `Net.only`, listeners and loopback connections over
//! in-memory pipes, and the serve loops.
//!
//! A pipe is an internal channel of byte chunks with no bound (NS-3). Its
//! counted ends give the peer's view (NS-4, IMP-20): closed is the end of
//! input, a writer gone without closing is `Reset`, and so is a write
//! with no reader left. A listener's backlog is a channel too, keyed in
//! `World::listeners` by host and port.

use super::stream::{Got, Res, alloc, cancelled, error, handle, index, take};
use super::{Entry, arg, cap, int_arg, list, scope, text};
use crate::eval::{Eval, Flow, Interp, Stop, fail, internal};
use crate::sched::{Chan, End, NetWait, Wait};
use crate::value::{Callable, Cap, CapKind, ResId, Text, Value, field_index};
use crate::world::{Listening, World};
use agl_ir::Loc;
use std::collections::VecDeque;
use std::sync::{Arc, Weak};

/// The read side of a connection: the receiver of its pipe, and the
/// chunk being read, from `at` on.
#[derive(Debug)]
pub(crate) struct Incoming {
    rx: Arc<End>,
    rest: Vec<u8>,
    at: usize,
}

/// The write side of a connection: the sender of its pipe.
#[derive(Debug)]
pub(crate) struct Outgoing {
    tx: Arc<End>,
}

/// A connection not yet split.
#[derive(Debug)]
pub(crate) struct Conn {
    incoming: Incoming,
    outgoing: Outgoing,
}

/// A listener, raw or an `http.serve`'s: the receiver of its backlog and
/// where it listens.
#[derive(Debug)]
pub(crate) struct Listener {
    rx: Arc<End>,
    key: (String, u16),
    /// The world it listens in (TS-R1).
    world: u32,
}

/// The body of a task a serve loop starts for one connection or request:
/// the program's handler behind an isolation boundary (DOC-SPEC 9).
#[derive(Debug)]
pub(crate) struct Served {
    handler: Value,
    http: bool,
}

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Net"], "only", |_, _, a, _| {
        let c = cap(a, 0)?;
        let mut keep: Vec<String> = Vec::new();
        for h in list(a, 1)?.iter() {
            let Value::Str(t) = h else {
                return super::wrong();
            };
            let h = t.str().to_ascii_lowercase();
            // A nested `only` keeps what both lists allow (NH-4).
            let allowed = allows(c, &h);
            if allowed && !keep.contains(&h) {
                keep.push(h);
            }
        }
        Ok(Value::Cap(Arc::new(Cap {
            hosts: Some(Arc::from(keep)),
            ..c.clone()
        })))
    }),
    Entry(&["Net"], "connect", |i, _, a, loc| {
        let c = cap(a, 0)?.clone();
        let host = text(a, 1)?.str().to_string();
        let (port, _) = int_arg(a, 2)?;
        if !(0..=65535).contains(&port) {
            return super::unchecked("net.Port", port, loc);
        }
        if i.io_point(c.scope, loc)? {
            return Ok(i.cancelled());
        }
        let key = host.to_ascii_lowercase();
        let port = u16::try_from(port).unwrap_or(0);
        let e = if !host_name(&host) {
            // NH-3: a host as a URL writes it; an IPv6 literal in brackets.
            not_a_host(i, &host)?
        } else if !allows(&c, &key) {
            i.std_value("net.Error", "Denied", vec![Value::string(&host)])?
        } else if i.world.hosts.contains_key(&key) {
            // DOC-SPEC 13: a scripted host answers HTTP only, even with a
            // listener there (NH-8, NS-2).
            i.std_value("net.Error", "Refused", Vec::new())?
        } else {
            i.world.sweep();
            match i.world.listeners.get(&(key.clone(), port)).copied() {
                // NS-2: a raw listener there takes it at once.
                Some(l) if !l.http => {
                    let conn = i.connect(l.chan)?;
                    return Ok(i.result(Ok(conn)));
                }
                // Something answers at the host, but not raw bytes at this
                // port: an `http.serve`, or a listener elsewhere.
                _ if i.world.answers(&key) => i.std_value("net.Error", "Refused", Vec::new())?,
                _ => i.std_value("net.Error", "Unreachable", Vec::new())?,
            }
        };
        Ok(i.result(Err(e)))
    }),
    Entry(&["Net"], "listen", |i, _, a, loc| {
        let c = cap(a, 0)?.clone();
        let host = text(a, 1)?.str().to_string();
        let port = port(a, 2, loc)?;
        if i.io_point(c.scope, loc)? {
            return Ok(i.cancelled());
        }
        if !host_name(&host) {
            let e = not_a_host(i, &host)?;
            return Ok(i.result(Err(e)));
        }
        if !allows(&c, &host.to_ascii_lowercase()) {
            let e = i.std_value("net.Error", "Denied", vec![Value::string(&host)])?;
            return Ok(i.result(Err(e)));
        }
        match i.open_listener(&host, port, false)? {
            Ok(h) => Ok(i.result(Ok(Value::Res(h)))),
            Err(e) => Ok(i.result(Err(e))),
        }
    }),
    Entry(&["Listener"], "accept", |i, _, a, loc| {
        let id = index(a, 0)?;
        match i.accept(id, i.scope, loc)? {
            Some(conn) => Ok(i.result(Ok(conn))),
            None => Ok(i.cancelled()),
        }
    }),
    Entry(&["Conn"], "split", |i, _, a, _| {
        let Res::Conn(c) = take(i, index(a, 0)?)? else {
            return super::wrong();
        };
        let r = super::stream::net_reader(i, c.incoming);
        let w = super::stream::net_writer(i, c.outgoing);
        Ok(Value::Tuple(Arc::new(vec![r, w])))
    }),
    Entry(&["Conn"], "reader", |i, _, a, _| {
        let Res::Conn(c) = take(i, index(a, 0)?)? else {
            return super::wrong();
        };
        // The write side is finished: the peer reads to the end (NS-4).
        i.world.sched.chan(c.outgoing.tx.chan)?.closed = true;
        Ok(super::stream::net_reader(i, c.incoming))
    }),
    Entry(&["net"], "serve", |i, _, a, loc| {
        let io = scope(a, 0)?;
        let l = handle(a, 1)?;
        let handler = arg(a, 2)?.clone();
        i.serve(io, l, handler, false, loc)
    }),
    Entry(&["http"], "serve", |i, _, a, loc| {
        let io = scope(a, 0)?;
        let host = text(a, 1)?.str().to_string();
        let port = port(a, 2, loc)?;
        let handler = arg(a, 3)?.clone();
        if i.io_point(io, loc)? {
            return Ok(i.cancelled());
        }
        let refused = if host_name(&host) {
            match i.open_listener(&host, port, true)? {
                Ok(l) => return i.serve(io, l, handler, true, loc),
                Err(e) => e,
            }
        } else {
            not_a_host(i, &host)?
        };
        let e = i.std_value("http.Error", "Connect", vec![refused])?;
        Ok(i.result(Err(e)))
    }),
    Entry(&["http"], "send", |i, _, a, loc| {
        let c = cap(a, 0)?.clone();
        let req = arg(a, 1)?.clone();
        i.http_send(&c, req, loc)
    }),
    Entry(&["http"], "get", |i, _, a, loc| {
        let c = cap(a, 0)?.clone();
        // NH-6: `Get`, the URL as written, no headers, no body.
        let method = i.std_value("http.Method", "Get", Vec::new())?;
        let fields = vec![
            method,
            arg(a, 1)?.clone(),
            Value::list(Vec::new()),
            Value::Bytes(Text::new(Vec::new())),
        ];
        let req = i.std_value("http.Request", "", fields)?;
        i.http_send(&c, req, loc)
    }),
    Entry(&["http"], "text", |i, _, a, loc| {
        status(a, 0, loc)?;
        // NH-5.
        let header = Value::Tuple(Arc::new(vec![
            Value::string("content-type"),
            Value::string("text/plain; charset=utf-8"),
        ]));
        let body = Value::Bytes(Text::new(text(a, 1)?.bytes().to_vec()));
        let fields = vec![arg(a, 0)?.clone(), Value::list(vec![header]), body];
        i.std_value("http.Response", "", fields)
    }),
    Entry(&["testing"], "host", |i, _, a, loc| {
        let name = text(a, 1)?.str().to_string();
        if !host_name(&name) {
            return fail(
                Stop::Fail(format!("testing.host: `{name}` is not a host name")),
                loc,
            );
        }
        let handler = arg(a, 2)?.clone();
        i.world.hosts.insert(name.to_ascii_lowercase(), handler);
        Ok(Value::Unit)
    }),
];

/// A `net.Port` argument; one outside `0..=65535` ends the test
/// (decision RC-1).
fn port(a: &[Value], at: usize, loc: Loc) -> Eval<u16> {
    let (n, _) = int_arg(a, at)?;
    match u16::try_from(n) {
        Ok(p) => Ok(p),
        Err(_) => super::unchecked("net.Port", n, loc),
    }
}

fn not_a_host(i: &Interp<'_>, host: &str) -> Eval<Value> {
    let why = format!("not a host name: {host}");
    i.std_value("net.Error", "Failed", vec![Value::string(&why)])
}

/// `net.Reset` inside a `stream.Error`: what a pipe's peer sees when the
/// other side went without finishing (NS-4).
fn reset(i: &Interp<'_>) -> Eval<Value> {
    let cause = i.std_value("net.Error", "Reset", Vec::new())?;
    error(i, "Net", vec![cause])
}

/// A channel of no bound with the two ends given, as weak references.
fn chan(world: &mut World, tx: Weak<End>, rx: Weak<End>) -> Eval<u32> {
    let Ok(id) = u32::try_from(world.sched.chans.len()) else {
        return internal("too many channels");
    };
    world.sched.chans.push(Chan {
        cap: usize::MAX,
        buf: VecDeque::new(),
        bytes: 0,
        closed: false,
        senders: tx,
        receivers: rx,
        timer: None,
    });
    Ok(id)
}

/// One direction of a connection: its write and read sides.
fn pipe(world: &mut World) -> Eval<(Outgoing, Incoming)> {
    let id = u32::try_from(world.sched.chans.len()).unwrap_or(u32::MAX);
    let tx = Arc::new(End { chan: id });
    let rx = Arc::new(End { chan: id });
    chan(world, Arc::downgrade(&tx), Arc::downgrade(&rx))?;
    Ok((
        Outgoing { tx },
        Incoming {
            rx,
            rest: Vec::new(),
            at: 0,
        },
    ))
}

/// A listener's abandon action: the host and port are free again, and
/// the connections or requests waiting in its backlog are dropped, so
/// their peers see a reset (NS-4).
pub(crate) fn close_listener(world: &mut World, l: &Listener) {
    let was = world.switch(l.world);
    if world
        .listeners
        .get(&l.key)
        .is_some_and(|e| e.chan == l.rx.chan)
    {
        world.listeners.remove(&l.key);
    }
    world.switch(was);
    if let Some(c) = world.sched.chans.get_mut(l.rx.chan as usize) {
        let dropped = std::mem::take(&mut c.buf);
        drop(dropped);
    }
}

impl Incoming {
    /// Up to `max` bytes, `None` at the end. The blocking check first;
    /// then it waits while the pipe is empty and its writer is live.
    pub(crate) fn fill(
        &mut self,
        i: &mut Interp<'_>,
        max: usize,
        loc: Loc,
    ) -> Got<Option<Vec<u8>>> {
        if i.io_point(i.scope, loc)? {
            return Ok(Err(cancelled(i)));
        }
        let c = self.rx.chan;
        loop {
            // A read of the whole chunk takes it, with no copy.
            if self.at == 0 && !self.rest.is_empty() && self.rest.len() <= max {
                return Ok(Ok(Some(std::mem::take(&mut self.rest))));
            }
            let left = self.rest.get(self.at..).unwrap_or_default();
            if !left.is_empty() {
                let n = left.len().min(max);
                let out = left.get(..n).unwrap_or_default().to_vec();
                self.at += n;
                // Once half the chunk is read, the unread part moves to a
                // buffer of its own size, so bytes read stop counting
                // against the heap (NS-3) and each byte moves at most
                // about twice.
                if self.at.saturating_mul(2) >= self.rest.len() {
                    self.rest = self.rest.get(self.at..).unwrap_or_default().to_vec();
                    self.at = 0;
                }
                return Ok(Ok(Some(out)));
            }
            let ch = i.world.sched.chan(c)?;
            if let Some(m) = ch.pop_bytes() {
                if let Value::Bytes(b) = &m {
                    self.rest = b.bytes().to_vec();
                    self.at = 0;
                }
                continue;
            }
            if ch.closed {
                return Ok(Ok(None));
            }
            if ch.no_sender() {
                return Ok(Err(reset(i)?));
            }
            i.switch(Wait::Net(c, NetWait::Read), i.scope, loc)?;
            if i.world.blocked(i.scope) {
                return Ok(Err(cancelled(i)));
            }
        }
    }
}

impl Outgoing {
    /// Pushes `data` to the peer; `Reset` when no reader is left. Never
    /// waits (NS-3).
    pub(crate) fn drain(&mut self, i: &mut Interp<'_>, data: Vec<u8>, loc: Loc) -> Got<()> {
        if i.io_point(i.scope, loc)? {
            return Ok(Err(cancelled(i)));
        }
        let ch = i.world.sched.chan(self.tx.chan)?;
        if ch.receivers.strong_count() == 0 {
            return Ok(Err(reset(i)?));
        }
        if data.is_empty() {
            return Ok(Ok(()));
        }
        let held = ch.bytes;
        i.reserve(held.saturating_add(data.len()), 1, loc)?;
        i.world.sched.chan(self.tx.chan)?.push_bytes(data);
        Ok(Ok(()))
    }

    /// Closes the pipe: the peer reads to the end (NS-4). `Reset` when no
    /// reader is left, so a lost tail is never silent.
    pub(crate) fn finish(self, i: &mut Interp<'_>, loc: Loc) -> Got<()> {
        if i.io_point(i.scope, loc)? {
            return Ok(Err(cancelled(i)));
        }
        let ch = i.world.sched.chan(self.tx.chan)?;
        if ch.receivers.strong_count() == 0 {
            return Ok(Err(reset(i)?));
        }
        ch.closed = true;
        Ok(Ok(()))
    }
}

/// What a serve task runs: `handler(io, item)` behind the isolation
/// boundary (DOC-SPEC 9). A trap ends the task with `()` and one log
/// line (NS-5); its connection, or its request's reply, is then dropped,
/// so the peer sees a reset. Any other stop ends the test (SM-11).
pub(crate) fn served(i: &mut Interp<'_>, s: &Served, args: Vec<Value>, loc: Loc) -> Eval<Value> {
    let mut args = args.into_iter();
    let io = args.next().unwrap_or_default();
    let item = args.next().unwrap_or_default();
    let (item, reply) = match &item {
        Value::Tuple(t) if s.http => {
            let mut t = t.iter().cloned();
            (t.next().unwrap_or_default(), t.next())
        }
        _ => (item, None),
    };
    match i.call_value(&s.handler, vec![io, item], loc) {
        Ok(resp) => {
            if let Some(Value::Sender(tx)) = &reply {
                status_of(i, &resp, loc)?;
                i.world.sched.chan(tx.chan)?.buf.push_back(resp);
            }
            Ok(Value::Unit)
        }
        Err(Flow::Fail(f)) if matches!(f.stop, Stop::Trap(..)) => {
            if let Stop::Trap(kind, message) = &f.stop {
                let at = crate::position_text(i.prog(), f.loc.unwrap_or(loc));
                let mut line = String::from(
                    "{\"level\":\"error\",\"message\":\"the handler trapped\",\"trap\":",
                );
                crate::jsontext::write_str(&format!("{kind}: {message}"), &mut line);
                line.push_str(",\"at\":");
                crate::jsontext::write_str(&at, &mut line);
                line.push('}');
                i.world.log.push(line);
            }
            Ok(Value::Unit)
        }
        Err(e) => Err(e),
    }
}

/// A response's status; one outside `100..=599` ends the test (decision
/// RC-1).
fn status_of(i: &Interp<'_>, resp: &Value, loc: Loc) -> Eval<()> {
    match i.std_field(resp, "status")? {
        Value::Int(n, _) if (100..=599).contains(&n) => Ok(()),
        Value::Int(n, _) => super::unchecked("http.Status", n, loc),
        _ => super::wrong(),
    }
}

/// Whether `net` may reach lower-case host `key` (DOC-SPEC 8, NH-4).
fn allows(net: &Cap, key: &str) -> bool {
    net.hosts
        .as_ref()
        .is_none_or(|hs| hs.iter().any(|h| h == key))
}

impl Interp<'_> {
    /// One request through `net`, its checks in NH-2's order: the
    /// blocking check, the URL and the headers, the narrowing, the lookup;
    /// then the handler, in a child scope of `net`'s, the blocking check
    /// again, and the response's headers. The first check is the call's
    /// one switch point (TK-3).
    fn http_send(&mut self, net: &Cap, req: Value, loc: Loc) -> Eval<Value> {
        if self.io_point(net.scope, loc)? {
            return Ok(self.cancelled());
        }
        let url = match self.std_field(&req, "url")? {
            Value::Str(ref t) => t.clone(),
            _ => return super::wrong(),
        };
        let Some(host) = url_host(url.str()) else {
            let e = self.std_value("http.Error", "BadUrl", vec![Value::Str(url)])?;
            return Ok(self.result(Err(e)));
        };
        if !headers_ok(&self.std_field(&req, "headers")?)? {
            return self.protocol("a request header is not valid HTTP/1.1");
        }
        let key = host.to_ascii_lowercase();
        let port = url_port(url.str());
        let head = match self.std_field(&req, "method")? {
            Value::Data(ref d) => crate::value::data_name(self.prog(), d) == "Head",
            _ => return super::wrong(),
        };
        let cause = if allows(net, &key) {
            None
        } else {
            Some(self.std_value("net.Error", "Denied", vec![Value::string(host)])?)
        };
        self.world.sweep();
        // NS-6: an `http.serve` at the host and port, then a raw listener
        // there (which does not speak HTTP here), then `testing.host`.
        let at = self.world.listeners.get(&(key.clone(), port)).copied();
        let cause = match (cause, at) {
            (Some(c), _) => Some(c),
            (None, Some(Listening { chan, http: true })) => {
                return match self.request(chan, net.scope, req, loc)? {
                    Ok(resp) => self.response(resp, head),
                    Err(e) => Ok(self.result(Err(e))),
                };
            }
            (None, Some(_)) => Some(self.std_value("net.Error", "Refused", Vec::new())?),
            (None, None) if self.world.hosts.contains_key(&key) => None,
            (None, None) if self.world.answers(&key) => {
                Some(self.std_value("net.Error", "Refused", Vec::new())?)
            }
            (None, None) => Some(self.std_value("net.Error", "Unreachable", Vec::new())?),
        };
        if let Some(cause) = cause {
            let e = self.std_value("http.Error", "Connect", vec![cause])?;
            return Ok(self.result(Err(e)));
        }
        let Some(handler) = self.world.hosts.get(&key).cloned() else {
            return super::wrong();
        };
        // NH-7: the handler's `Io` is a child of the request's scope, and
        // it runs on this task; a trap in it is this task's trap.
        let child = self.world.child(net.scope, None);
        let resp = self.in_scope(child, |i| {
            i.call_value(
                &handler,
                vec![Cap::of_in(CapKind::Io, child, i.world.current), req],
                loc,
            )
        })?;
        if self.world.blocked(net.scope) {
            return Ok(self.cancelled());
        }
        status_of(self, &resp, loc)?;
        self.response(resp, head)
    }

    /// NH-2's last steps: the response's headers, and no body for `Head`.
    fn response(&mut self, mut resp: Value, head: bool) -> Eval<Value> {
        if !headers_ok(&self.std_field(&resp, "headers")?)? {
            return self.protocol("a response header is not valid HTTP/1.1");
        }
        // NH-6: a response to `Head` carries no body (RFC 9110, 9.3.2).
        if head && let Value::Data(d) = &mut resp {
            let body = field_index(self.prog(), d, "body");
            if let Some(f) = body.and_then(|f| Arc::make_mut(d).fields.get_mut(f)) {
                *f = Value::Bytes(Text::new(Vec::new()));
            }
        }
        Ok(self.result(Ok(resp)))
    }

    /// A request to the `http.serve` whose backlog is channel `backlog`:
    /// queued with a reply channel, then waits for the reply in `scope`.
    /// `Err` holds an `http.Error` or `Cancelled`: the handler trapped,
    /// or the serve ended first, gives `Connect(Reset)` (NS-5).
    fn request(&mut self, backlog: u32, scope: u32, req: Value, loc: Loc) -> Got<Value> {
        let id = u32::try_from(self.world.sched.chans.len()).unwrap_or(u32::MAX);
        let tx = Arc::new(End { chan: id });
        let rx = Arc::new(End { chan: id });
        let reply = chan(&mut self.world, Arc::downgrade(&tx), Arc::downgrade(&rx))?;
        let item = Value::Tuple(Arc::new(vec![req, Value::Sender(tx)]));
        self.world.sched.chan(backlog)?.buf.push_back(item);
        loop {
            let ch = self.world.sched.chan(reply)?;
            if let Some(resp) = ch.buf.pop_front() {
                return Ok(Ok(resp));
            }
            if ch.no_sender() {
                let cause = self.std_value("net.Error", "Reset", Vec::new())?;
                return Ok(Err(self.std_value("http.Error", "Connect", vec![cause])?));
            }
            self.switch(Wait::Net(reply, NetWait::Reply), scope, loc)?;
            if self.world.blocked(scope) {
                return Ok(Err(cancelled(self)));
            }
        }
    }

    /// A loopback connection to the listener whose backlog is `backlog`:
    /// the peer is queued for `accept`, and the client's `Conn` returned.
    fn connect(&mut self, backlog: u32) -> Eval<Value> {
        let (up_tx, up_rx) = pipe(&mut self.world)?;
        let (down_tx, down_rx) = pipe(&mut self.world)?;
        let server = Conn {
            incoming: up_rx,
            outgoing: down_tx,
        };
        let server = self.world.alloc(Res::Conn(server));
        self.world
            .sched
            .chan(backlog)?
            .buf
            .push_back(Value::Res(server));
        let client = Conn {
            incoming: down_rx,
            outgoing: up_tx,
        };
        Ok(alloc(self, Res::Conn(client)))
    }

    /// A listener at `host` and `port`, or `Failed` when an open one holds
    /// them (NS-1). Its backlog has no sender: only `connect` and `send`
    /// put into it.
    fn open_listener(&mut self, host: &str, port: u16, http: bool) -> Got<Arc<ResId>> {
        let key = (host.to_ascii_lowercase(), port);
        self.world.sweep();
        if self.world.listeners.contains_key(&key) {
            let why = format!("address in use: {host}:{port}");
            return Ok(Err(self.std_value(
                "net.Error",
                "Failed",
                vec![Value::string(&why)],
            )?));
        }
        let id = u32::try_from(self.world.sched.chans.len()).unwrap_or(u32::MAX);
        let rx = Arc::new(End { chan: id });
        let chan = chan(&mut self.world, Weak::new(), Arc::downgrade(&rx))?;
        self.world
            .listeners
            .insert(key.clone(), Listening { chan, http });
        Ok(Ok(self.world.alloc(Res::Listener(Listener {
            rx,
            key,
            world: self.world.current,
        }))))
    }

    /// The oldest item in listener `id`'s backlog, waiting in `scope` while
    /// there is none; `None` when the scope is cancelled.
    fn accept(&mut self, id: u32, scope: u32, loc: Loc) -> Eval<Option<Value>> {
        if self.io_point(scope, loc)? {
            return Ok(None);
        }
        let backlog = match self.world.res.get(id as usize).map(|s| &s.res) {
            Some(Some(Res::Listener(l))) => l.rx.chan,
            _ => return super::wrong(),
        };
        loop {
            if let Some(item) = self.world.sched.chan(backlog)?.buf.pop_front() {
                return Ok(Some(item));
            }
            self.switch(Wait::Net(backlog, NetWait::Accept), scope, loc)?;
            if self.world.blocked(scope) {
                return Ok(None);
            }
        }
    }

    /// `net.serve` and `http.serve` (DOC-SPEC 13): a group in `io`'s scope,
    /// and a task of it per connection or request, each behind an
    /// isolation boundary. Returns `Err(Cancelled)` when `io`'s scope is
    /// cancelled, after its tasks have ended (NS-7). It holds the
    /// listener's handle, so the listener is released when it returns.
    fn serve(
        &mut self,
        io: u32,
        l: Arc<ResId>,
        handler: Value,
        http: bool,
        loc: Loc,
    ) -> Eval<Value> {
        let g = self.open_group(io, loc)?;
        let body = Value::Func(Callable::Served(Arc::new(Served { handler, http })));
        let ran: Eval<()> = loop {
            match self.accept(l.0, io, loc) {
                Ok(Some(item)) => {
                    if let Err(e) = self.start_task(g, body.clone(), vec![item], loc) {
                        break Err(e);
                    }
                }
                Ok(None) => break Ok(()),
                Err(e) => break Err(e),
            }
        };
        drop(body);
        // The listener stays open while the tasks finish, so a request
        // that arrives meanwhile is queued and then reset with the
        // backlog, not refused (NS-7).
        let ended = self.end_group(g, ran.map(|()| Value::Unit), loc);
        drop(l);
        self.world.sweep();
        ended?;
        Ok(self.cancelled())
    }

    /// Field `name` of std record `v`.
    pub(crate) fn std_field(&self, v: &Value, name: &str) -> Eval<Value> {
        match v {
            Value::Data(d) => match field_index(self.prog(), d, name).and_then(|f| d.fields.get(f))
            {
                Some(f) => Ok(f.clone()),
                None => super::wrong(),
            },
            _ => super::wrong(),
        }
    }

    fn protocol(&self, reason: &str) -> Eval<Value> {
        let e = self.std_value("http.Error", "Protocol", vec![Value::string(reason)])?;
        Ok(self.result(Err(e)))
    }
}

/// A `Status` argument; one outside `100..=599` ends the test (decision
/// RC-1).
fn status(a: &[Value], at: usize, loc: Loc) -> Eval<()> {
    let (n, _) = int_arg(a, at)?;
    if (100..=599).contains(&n) {
        Ok(())
    } else {
        super::unchecked("http.Status", n, loc)
    }
}

/// Whether every header can be written in HTTP/1.1 (NH-9): its name is a
/// token (RFC 9110, 5.6.2) and its value holds no CR or LF.
fn headers_ok(hs: &Value) -> Eval<bool> {
    let Value::List(hs) = hs else {
        return super::wrong();
    };
    for h in hs.iter() {
        let Value::Tuple(kv) = h else {
            return super::wrong();
        };
        let (Some(Value::Str(k)), Some(Value::Str(v))) = (kv.first(), kv.get(1)) else {
            return super::wrong();
        };
        let token = !k.str().is_empty()
            && k.bytes()
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(b));
        if !token || v.bytes().iter().any(|b| *b == b'\r' || *b == b'\n') {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---- URLs (decision NH-1) ----

/// The port of a URL `url_host` accepts: the one written, or 80 for
/// `http` and 443 for `https` (NS-6).
fn url_port(url: &str) -> u16 {
    let https = url
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("https"));
    let rest = url.split_once("://").map_or("", |(_, r)| r);
    let authority = rest
        .get(..rest.find(['/', '?', '#']).unwrap_or(rest.len()))
        .unwrap_or("");
    let after = authority
        .rfind(']')
        .map_or(authority, |e| authority.get(e + 1..).unwrap_or(""));
    match after.rsplit_once(':') {
        Some((_, p)) => p.parse().unwrap_or(0),
        None if https => 443,
        None => 80,
    }
}

/// The host of an `http` or `https` URL as written, or `None` when the URL
/// is bad: another scheme, user info, an empty or malformed host, a port
/// that is not 1 to 5 digits up to 65535, or a space or control character.
pub(crate) fn url_host(url: &str) -> Option<&str> {
    if url.chars().any(|c| c == ' ' || c.is_control()) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..end)?;
    if authority.contains('@') {
        return None;
    }
    let split = if authority.starts_with('[') {
        authority.find(']')? + 1
    } else {
        authority.find(':').unwrap_or(authority.len())
    };
    let (host, port) = authority.split_at(split);
    if !host_name(host) {
        return None;
    }
    match port.strip_prefix(':') {
        None if port.is_empty() => Some(host),
        Some(p) if (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) => {
            p.parse::<u32>().is_ok_and(|n| n <= 65535).then_some(host)
        }
        _ => None,
    }
}

/// A host as NH-1 allows it: ASCII letters, digits, `-` and `.`, or a
/// bracketed IPv6 literal of hex digits, `:` and `.`.
pub(crate) fn host_name(h: &str) -> bool {
    if let Some(inner) = h.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        return !inner.is_empty()
            && inner
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.');
    }
    !h.is_empty()
        && h.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_urls_give_their_host() {
        assert_eq!(url_host("http://api.test/items?id=3"), Some("api.test"));
        assert_eq!(url_host("HTTPS://a.test"), Some("a.test"));
        assert_eq!(url_host("http://a.test:0?q=1#f"), Some("a.test"));
        assert_eq!(url_host("http://a.test:65535/p"), Some("a.test"));
        assert_eq!(url_host("http://[::1]:80/"), Some("[::1]"));
        assert_eq!(url_host("http://[::1]"), Some("[::1]"));
    }

    #[test]
    fn bad_urls_give_none() {
        for u in [
            "ftp://api.test/",
            "api.test/",
            "http://",
            "http:///x",
            "http://a.test:/",
            "http://a.test:8x/",
            "http://a.test:65536/",
            "http://a.test:123456/",
            "http://u@a.test/",
            "http://a_b.test/",
            "http://a.test/x y",
            "http://a.test/\n",
            "http://[::1/",
            "http://[]/",
            "http://[::1]x/",
            "http://a.test:80:80/",
            "http://:80/",
            "http://[g]/",
            "http://[::1]:x",
            "http://b\u{fc}cher.test/",
        ] {
            assert_eq!(url_host(u), None, "{u}");
        }
    }

    #[test]
    fn ports_default_by_scheme() {
        assert_eq!(url_port("http://a.test/x"), 80);
        assert_eq!(url_port("HTTPS://a.test"), 443);
        assert_eq!(url_port("http://a.test:8080/p:q"), 8080);
        assert_eq!(url_port("https://[::1]:9/"), 9);
        assert_eq!(url_port("http://[::1]/"), 80);
        assert_eq!(url_port("http://a.test:0?q"), 0);
    }

    #[test]
    fn a_released_listener_frees_its_address_and_backlog() -> Result<(), &'static str> {
        let mut w = World::new(0);
        let key = ("svc.test".to_string(), 7000);
        let rx = Arc::new(End { chan: 0 });
        let id = chan(&mut w, Weak::new(), Arc::downgrade(&rx)).map_err(|_| "chan")?;
        w.listeners.insert(
            key.clone(),
            Listening {
                chan: id,
                http: false,
            },
        );
        w.sched
            .chan(id)
            .map_err(|_| "chan")?
            .buf
            .push_back(Value::Unit);
        let l = w.alloc(Res::Listener(Listener { rx, key, world: 0 }));
        w.sweep();
        assert_eq!(w.listeners.len(), 1);
        drop(l);
        w.sweep();
        assert!(w.listeners.is_empty());
        assert!(w.sched.chan(id).map_err(|_| "chan")?.buf.is_empty());
        Ok(())
    }

    fn held(c: &Chan) -> usize {
        c.buf
            .iter()
            .map(|m| match m {
                Value::Bytes(b) => b.bytes().len(),
                _ => 0,
            })
            .sum()
    }

    // A pipe's running count always equals the bytes its chunks hold.
    #[test]
    fn a_pipe_counts_its_bytes() -> Result<(), &'static str> {
        let mut w = World::new(0);
        let (tx, rx) = pipe(&mut w).map_err(|_| "pipe")?;
        let c = w.sched.chan(tx.tx.chan).map_err(|_| "chan")?;
        for n in [3, 0, 8192, 1] {
            c.push_bytes(vec![7; n]);
            assert_eq!(c.bytes, held(c));
        }
        while c.pop_bytes().is_some() {
            assert_eq!(c.bytes, held(c));
        }
        assert_eq!(c.bytes, 0);
        drop(rx);
        Ok(())
    }

    #[test]
    fn host_names() {
        assert!(host_name("api.test"));
        assert!(host_name("[::1]"));
        assert!(!host_name(""));
        assert!(!host_name("api.test:80"));
        assert!(!host_name("a b"));
    }
}
