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
use crate::host::net as host_net;
use crate::host::poll::{Dir, Level};
use crate::sched::{Chan, End, HostWait, NetWait, Wait};
use crate::value::{Callable, Cap, CapKind, ResId, Text, Value, field_index};
use crate::world::{Listening, World, WorldRef};
use agl_ir::Loc;
use std::collections::VecDeque;
use std::sync::{Arc, Weak};

/// The read side of a connection: a simulated pipe, or a host socket's
/// read half (design 848).
#[derive(Debug)]
pub(crate) enum Incoming {
    Sim(SimIn),
    Host(host_net::ReadHalf),
}

/// The read side of a simulated connection: the receiver of its pipe,
/// and the chunk being read, from `at` on.
#[derive(Debug)]
pub(crate) struct SimIn {
    rx: Arc<End>,
    rest: Vec<u8>,
    at: usize,
}

/// The write side of a connection.
#[derive(Debug)]
pub(crate) enum Outgoing {
    Sim(SimOut),
    Host(host_net::WriteHalf),
}

/// The write side of a simulated connection: the sender of its pipe.
#[derive(Debug)]
pub(crate) struct SimOut {
    tx: Arc<End>,
}

/// A connection not yet split.
#[derive(Debug)]
pub(crate) struct Conn {
    pub(super) incoming: Incoming,
    pub(super) outgoing: Outgoing,
}

/// A listener: simulated, raw or an `http.serve`'s, or a host socket.
#[derive(Debug)]
pub(crate) enum Listener {
    Sim(SimListener),
    Host(Arc<host_net::Listener>),
}

/// A simulated listener: the receiver of its backlog and where it
/// listens.
#[derive(Debug)]
pub(crate) struct SimListener {
    rx: Arc<End>,
    key: (String, u16),
    /// The world it listens in (TS-R1).
    world: WorldRef,
}

/// The body of a task a serve loop starts for one connection or request:
/// the program's handler behind an isolation boundary (DOC-SPEC 9).
#[derive(Debug)]
pub(crate) struct Served {
    handler: Value,
    http: bool,
    /// An `http.serve` under the real `Io`: its connections speak HTTP/1.1,
    /// and this `<host>:<port>` stands for a request's missing `host`
    /// (design 849, AR-56).
    real: Option<String>,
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
        } else if i.world.real.is_some() {
            return i.host_connect(c.scope, &host, port, loc);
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
        if i.world.real.is_some() {
            return i.host_listen(c.scope, &host, port, loc);
        }
        match i.open_listener(&host, port, false)? {
            Ok(h) => Ok(i.result(Ok(Value::Res(h)))),
            Err(e) => Ok(i.result(Err(e))),
        }
    }),
    Entry(&["Listener"], "accept", |i, _, a, loc| {
        let id = index(a, 0)?;
        match i.accept(id, i.scope, loc)? {
            Accepted::Conn(conn) => Ok(i.result(Ok(conn))),
            Accepted::Cancelled => Ok(i.cancelled()),
            Accepted::Failed(e) => Ok(i.result(Err(e))),
        }
    }),
    // The port captured at `listen`: no switch point, no blocking check,
    // no trace entry (AR-71, AR-72).
    Entry(&["Listener"], "port", |i, _, a, _| {
        let id = index(a, 0)?;
        let port = match i.world.res.get(id as usize).map(|s| &s.res) {
            Some(Some(Res::Listener(Listener::Sim(l)))) => l.key.1,
            Some(Some(Res::Listener(Listener::Host(l)))) => l.port(),
            _ => return super::wrong(),
        };
        Ok(Value::int(usize::from(port)))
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
        match c.outgoing {
            Outgoing::Sim(o) => i.world.sched.chan(o.tx.chan)?.closed = true,
            Outgoing::Host(mut o) => {
                o.finished = true;
                // A peer already gone shows at the first read.
                let _ = o.conn().shutdown_write();
            }
        }
        Ok(super::stream::net_reader(i, c.incoming))
    }),
    Entry(&["net"], "serve", |i, _, a, loc| {
        let io = scope(a, 0)?;
        let l = handle(a, 1)?;
        let handler = arg(a, 2)?.clone();
        i.serve(io, l, handler, false, None, loc)
    }),
    Entry(&["http"], "serve", |i, _, a, loc| {
        let io = scope(a, 0)?;
        let host = text(a, 1)?.str().to_string();
        let port = port(a, 2, loc)?;
        let handler = arg(a, 3)?.clone();
        if i.io_point(io, loc)? {
            return Ok(i.cancelled());
        }
        if i.world.real.is_some() {
            return i.real_serve(io, &host, port, handler, loc);
        }
        let refused = if host_name(&host) {
            match i.open_listener(&host, port, true)? {
                Ok(l) => return i.serve(io, l, handler, true, None, loc),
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

pub(super) fn not_a_host(i: &Interp<'_>, host: &str) -> Eval<Value> {
    let why = format!("not a host name: {host}");
    i.std_value("net.Error", "Failed", vec![Value::string(&why)])
}

/// `net.Reset` inside a `stream.Error`: what a pipe's peer sees when the
/// other side went without finishing (NS-4).
fn reset(i: &Interp<'_>) -> Eval<Value> {
    let cause = i.std_value("net.Error", "Reset", Vec::new())?;
    error(i, "Net", vec![cause])
}

/// Makes the channel [`World::new_chan`] numbered, of no bound, with the
/// two ends given as weak references.
fn chan(world: &mut World, tx: Weak<End>, rx: Weak<End>) {
    world.sched.chans.push(Chan {
        cap: usize::MAX,
        buf: VecDeque::new(),
        bytes: 0,
        closed: false,
        senders: tx,
        receivers: rx,
        timer: None,
    });
}

/// One direction of a connection: its write and read sides.
fn pipe(world: &mut World) -> Eval<(SimOut, SimIn)> {
    let id = world.new_chan()?;
    let tx = Arc::new(End { chan: id });
    let rx = Arc::new(End { chan: id });
    chan(world, Arc::downgrade(&tx), Arc::downgrade(&rx));
    Ok((
        SimOut { tx },
        SimIn {
            rx,
            rest: Vec::new(),
            at: 0,
        },
    ))
}

/// A listener's abandon action: the host and port are free again, and
/// the connections or requests waiting in its backlog are dropped, so
/// their peers see a reset (NS-4). A host listener closes as it drops.
pub(crate) fn close_listener(world: &mut World, l: &Listener) {
    let Listener::Sim(l) = l else {
        return;
    };
    let was = world.switch(l.world.clone());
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
    /// Up to `max` bytes, `None` at the end. The blocking check first,
    /// every time (NS-8).
    pub(crate) fn fill(
        &mut self,
        i: &mut Interp<'_>,
        max: usize,
        loc: Loc,
    ) -> Got<Option<Vec<u8>>> {
        if i.io_point(i.scope, loc)? {
            return Ok(Err(cancelled(i)));
        }
        match self {
            Incoming::Sim(s) => s.fill(i, max, loc),
            Incoming::Host(h) => host_fill(i, h, max, loc),
        }
    }
}

/// A host read half's fill: up to `max` bytes, at most 64 KiB, parking
/// on read readiness while there are none; `None` at the end.
fn host_fill(
    i: &mut Interp<'_>,
    h: &mut host_net::ReadHalf,
    max: usize,
    loc: Loc,
) -> Got<Option<Vec<u8>>> {
    let conn = h.conn();
    loop {
        match conn.read(max) {
            Ok(b) if b.is_empty() => {
                h.ended = true;
                return Ok(Ok(None));
            }
            Ok(b) => return Ok(Ok(Some(b))),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if park(i, conn.level(), Dir::Read, i.scope, loc)? {
                    return Ok(Err(cancelled(i)));
                }
            }
            // Every failure of an established connection is `Reset`, as
            // the compiled code gives it (BK-4).
            Err(_) => {
                h.ended = true;
                return Ok(Err(reset(i)?));
            }
        }
    }
}

impl SimIn {
    /// Up to `max` bytes, `None` at the end, after the blocking check:
    /// it waits while the pipe is empty and its writer is live.
    fn fill(&mut self, i: &mut Interp<'_>, max: usize, loc: Loc) -> Got<Option<Vec<u8>>> {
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
    /// Sends `data` to the peer, after the blocking check. A simulated
    /// pipe never waits (NS-3); a host socket waits for room (AR-47).
    pub(crate) fn drain(&mut self, i: &mut Interp<'_>, data: Vec<u8>, loc: Loc) -> Got<()> {
        if i.io_point(i.scope, loc)? {
            return Ok(Err(cancelled(i)));
        }
        let o = match self {
            Outgoing::Sim(o) => o,
            Outgoing::Host(h) => return host_drain(i, h, &data, loc),
        };
        let ch = i.world.sched.chan(o.tx.chan)?;
        if ch.receivers.strong_count() == 0 {
            return Ok(Err(reset(i)?));
        }
        if data.is_empty() {
            return Ok(Ok(()));
        }
        let held = ch.bytes;
        i.reserve(held.saturating_add(data.len()), 1, loc)?;
        i.world.sched.chan(o.tx.chan)?.push_bytes(data);
        Ok(Ok(()))
    }

    /// Ends the write side: the peer reads to the end (NS-4). A simulated
    /// pipe gives `Reset` when no reader is left, so a lost tail is never
    /// silent. Cut short by cancellation, a host half goes unfinished.
    pub(crate) fn finish(self, i: &mut Interp<'_>, loc: Loc) -> Got<()> {
        if i.io_point(i.scope, loc)? {
            return Ok(Err(cancelled(i)));
        }
        let o = match self {
            Outgoing::Sim(o) => o,
            Outgoing::Host(mut h) => {
                h.finished = true;
                return match h.conn().shutdown_write() {
                    Ok(()) => Ok(Ok(())),
                    Err(_) => Ok(Err(reset(i)?)),
                };
            }
        };
        let ch = i.world.sched.chan(o.tx.chan)?;
        if ch.receivers.strong_count() == 0 {
            return Ok(Err(reset(i)?));
        }
        ch.closed = true;
        Ok(Ok(()))
    }
}

/// A host write half's drain: sends all of `data`, parking on write
/// readiness while the host's buffers are full (AR-47). Cut short by
/// cancellation, the bytes already sent stay sent (AR-44).
fn host_drain(i: &mut Interp<'_>, h: &host_net::WriteHalf, data: &[u8], loc: Loc) -> Got<()> {
    let conn = h.conn();
    let mut at = 0;
    while at < data.len() {
        match conn.write(data.get(at..).unwrap_or_default()) {
            Ok(n) => at += n,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if park(i, conn.level(), Dir::Write, i.scope, loc)? {
                    return Ok(Err(cancelled(i)));
                }
            }
            Err(_) => return Ok(Err(reset(i)?)),
        }
    }
    Ok(Ok(()))
}

/// Parks the running task on `level` in direction `d`, through `scope`:
/// true when its cancellation cut the park short. A poller that broke
/// stops the run (design 844).
pub(super) fn park(i: &mut Interp<'_>, level: &Level, d: Dir, scope: u32, loc: Loc) -> Eval<bool> {
    match i.world.host() {
        Ok(h) => h.poller.park_level(level.watch, d),
        Err(e) => return internal(&format!("the host poller: {e}")),
    }
    let parked = match level.arm(d) {
        Ok(p) => p,
        Err(e) => return internal(&format!("watching a socket: {e}")),
    };
    i.switch(Wait::Host(HostWait::Sock(level.watch, d)), scope, loc)?;
    drop(parked);
    host_broken(i)?;
    i.world.sync();
    Ok(i.world.blocked(scope))
}

/// Stops the run when the poller broke.
fn host_broken(i: &mut Interp<'_>) -> Eval<()> {
    match i.world.host() {
        Ok(h) => match &h.broken {
            Some(why) => internal(why),
            None => Ok(()),
        },
        Err(e) => internal(&format!("the host poller: {e}")),
    }
}

/// `f` as a `net.Error` value.
pub(super) fn fault_value(i: &Interp<'_>, f: &host_net::Fault) -> Eval<Value> {
    match f {
        host_net::Fault::Refused => i.std_value("net.Error", "Refused", Vec::new()),
        host_net::Fault::Unreachable => i.std_value("net.Error", "Unreachable", Vec::new()),
        host_net::Fault::Reset => i.std_value("net.Error", "Reset", Vec::new()),
        host_net::Fault::Failed(why) => {
            i.std_value("net.Error", "Failed", vec![Value::string(why)])
        }
    }
}

/// What `accept` gives.
pub(crate) enum Accepted {
    Conn(Value),
    Cancelled,
    /// A `net.Error`.
    Failed(Value),
}

/// What a serve task runs: `handler(io, item)` behind the isolation
/// boundary (DOC-SPEC 9). A trap ends the task with `()` and one log
/// line (NS-5); its connection, or its request's reply, is then dropped,
/// so the peer sees a reset. Any other stop ends the test (SM-11).
pub(crate) fn served(i: &mut Interp<'_>, s: &Served, args: Vec<Value>, loc: Loc) -> Eval<Value> {
    if let Some(fallback) = &s.real {
        return super::http_real::serve_conn(i, &s.handler, fallback, args, loc);
    }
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
    if let Some(resp) = call_handler(i, &s.handler, vec![io, item], loc)?
        && let Some(Value::Sender(tx)) = &reply
    {
        status_of(i, &resp, loc)?;
        i.world.sched.chan(tx.chan)?.buf.push_back(resp);
    }
    Ok(Value::Unit)
}

/// `handler(args)` behind a serve's isolation boundary: its value, or
/// `None` when it trapped, the trap logged (NS-5, AR-4).
pub(super) fn call_handler(
    i: &mut Interp<'_>,
    handler: &Value,
    args: Vec<Value>,
    loc: Loc,
) -> Eval<Option<Value>> {
    match i.call_value(handler, args, loc) {
        Ok(resp) => Ok(Some(resp)),
        Err(Flow::Fail(f)) if matches!(f.stop, Stop::Trap(..)) => {
            if let Stop::Trap(kind, message) = &f.stop {
                let at = f.place(i.prog(), loc).location;
                let mut line = String::from(
                    "{\"level\":\"error\",\"message\":\"the handler trapped\",\"trap\":",
                );
                crate::jsontext::write_str(&format!("{kind}: {message}"), &mut line);
                line.push_str(",\"at\":");
                crate::jsontext::write_str(&at, &mut line);
                line.push('}');
                if i.world.real.is_some() {
                    // Standard error, as `Log` writes (decision AR-4).
                    crate::host::log_line(&line);
                } else {
                    i.world.log.push(line);
                }
            }
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// A response's status; one outside `100..=599` ends the test (decision
/// RC-1).
pub(super) fn status_of(i: &Interp<'_>, resp: &Value, loc: Loc) -> Eval<()> {
    match i.std_field(resp, "status")? {
        Value::Int(n, _) if (100..=599).contains(&n) => Ok(()),
        Value::Int(n, _) => super::unchecked("http.Status", n, loc),
        _ => super::wrong(),
    }
}

/// Whether `net` may reach lower-case host `key` (DOC-SPEC 8, NH-4).
pub(super) fn allows(net: &Cap, key: &str) -> bool {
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
            return self.protocol(crate::http1::REQUEST_HEADER);
        }
        if self.world.real.is_some() {
            return self.real_send(net, &url, host, &req, loc);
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
                vec![Cap::of_in(CapKind::Io, child, i.world.current.clone()), req],
                loc,
            )
        });
        self.world.scopes.remove(child);
        let resp = resp?;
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
            if let Some(f) = body.and_then(|f| d.write().fields.get_mut(f)) {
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
        let reply = self.world.new_chan()?;
        let tx = Arc::new(End { chan: reply });
        let rx = Arc::new(End { chan: reply });
        chan(&mut self.world, Arc::downgrade(&tx), Arc::downgrade(&rx));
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
            incoming: Incoming::Sim(up_rx),
            outgoing: Outgoing::Sim(down_tx),
        };
        let server = self.world.alloc(Res::Conn(server));
        self.world
            .sched
            .chan(backlog)?
            .buf
            .push_back(Value::Res(server));
        let client = Conn {
            incoming: Incoming::Sim(down_rx),
            outgoing: Outgoing::Sim(up_tx),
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
        let id = self.world.new_chan()?;
        let rx = Arc::new(End { chan: id });
        chan(&mut self.world, Weak::new(), Arc::downgrade(&rx));
        self.world
            .listeners
            .insert(key.clone(), Listening { chan: id, http });
        Ok(Ok(self.world.alloc(Res::Listener(Listener::Sim(
            SimListener {
                rx,
                key,
                world: self.world.current.clone(),
            },
        )))))
    }

    /// The oldest item in listener `id`'s backlog, waiting in `scope` while
    /// there is none, after the blocking check. A host listener skips a
    /// client gone before it was accepted, and maps any other failure.
    fn accept(&mut self, id: u32, scope: u32, loc: Loc) -> Eval<Accepted> {
        if self.io_point(scope, loc)? {
            return Ok(Accepted::Cancelled);
        }
        let backlog = match self.world.res.get(id as usize).map(|s| &s.res) {
            Some(Some(Res::Listener(Listener::Sim(l)))) => l.rx.chan,
            Some(Some(Res::Listener(Listener::Host(l)))) => {
                let l = Arc::clone(l);
                return self.host_accept(&l, scope, loc);
            }
            _ => return super::wrong(),
        };
        loop {
            if let Some(item) = self.world.sched.chan(backlog)?.buf.pop_front() {
                return Ok(Accepted::Conn(item));
            }
            self.switch(Wait::Net(backlog, NetWait::Accept), scope, loc)?;
            if self.world.blocked(scope) {
                return Ok(Accepted::Cancelled);
            }
        }
    }

    fn host_accept(&mut self, l: &host_net::Listener, scope: u32, loc: Loc) -> Eval<Accepted> {
        loop {
            match l.accept() {
                Ok(s) => {
                    let made = self
                        .world
                        .host()
                        .and_then(|h| host_net::Conn::adopt(&mut h.poller, s));
                    return match made {
                        Ok(c) => Ok(Accepted::Conn(self.host_conn(c))),
                        Err(e) => Ok(Accepted::Failed(fault_value(self, &host_net::fault(&e))?)),
                    };
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if park(self, l.level(), Dir::Read, scope, loc)? {
                        return Ok(Accepted::Cancelled);
                    }
                }
                Err(e) => return Ok(Accepted::Failed(fault_value(self, &host_net::fault(&e))?)),
            }
        }
    }

    /// A `Conn` over host connection `c`.
    fn host_conn(&mut self, c: host_net::Conn) -> Value {
        let c = Arc::new(c);
        let conn = Conn {
            incoming: Incoming::Host(host_net::ReadHalf::new(Arc::clone(&c))),
            outgoing: Outgoing::Host(host_net::WriteHalf::new(c)),
        };
        alloc(self, Res::Conn(conn))
    }

    /// The addresses of `host` at `port`, looked up through `scope` unless
    /// it is an address literal; else a `net.Error`, or `None` when
    /// cancelled. A cancelled lookup's job runs on and is given up: what
    /// it hands back is dropped when it arrives.
    fn host_addrs(
        &mut self,
        scope: u32,
        host: &str,
        port: u16,
        loc: Loc,
    ) -> Eval<Result<Vec<std::net::SocketAddr>, Option<Value>>> {
        if let Some(a) = host_net::literal(host, port) {
            return Ok(Ok(vec![a]));
        }
        let j = match self
            .world
            .host()
            .and_then(|h| host_net::lookup(&mut h.poller, host, port))
        {
            Ok(j) => j,
            Err(e) => return internal(&format!("looking up a host: {e}")),
        };
        loop {
            if let Some(done) = self.world.host().ok().and_then(|h| h.poller.take(j)) {
                return match host_net::looked_up(done) {
                    Ok(v) => Ok(Ok(v)),
                    Err(f) => Ok(Err(Some(fault_value(self, &f)?))),
                };
            }
            self.switch(Wait::Host(HostWait::Job(j)), scope, loc)?;
            host_broken(self)?;
            self.world.sync();
            if self.world.blocked(scope) {
                if let Ok(h) = self.world.host() {
                    h.poller.abandon(j);
                }
                return Ok(Err(None));
            }
        }
    }

    /// `Net.connect` under the real `Io`, after its switch point and the
    /// host and `only` checks (design 848).
    fn host_connect(&mut self, scope: u32, host: &str, port: u16, loc: Loc) -> Eval<Value> {
        match self.host_open(scope, host, port, loc)? {
            Ok(c) => {
                let v = self.host_conn(c);
                Ok(self.result(Ok(v)))
            }
            Err(Some(e)) => Ok(self.result(Err(e))),
            Err(None) => Ok(self.cancelled()),
        }
    }

    /// A host connection to `host` at `port`, parking through `scope`:
    /// port 0 is `Refused`; else each address in order, the first made
    /// winning, or the last one's error, a `net.Error`; `None` when
    /// cancelled.
    pub(super) fn host_open(
        &mut self,
        scope: u32,
        host: &str,
        port: u16,
        loc: Loc,
    ) -> Eval<Result<host_net::Conn, Option<Value>>> {
        if port == 0 {
            return Ok(Err(Some(fault_value(self, &host_net::Fault::Refused)?)));
        }
        let addrs = match self.host_addrs(scope, host, port, loc)? {
            Ok(a) => a,
            Err(e) => return Ok(Err(e)),
        };
        let mut last = host_net::Fault::Unreachable;
        for a in addrs {
            let opened = self
                .world
                .host()
                .and_then(|h| host_net::Conn::open(&mut h.poller, a));
            let c = match opened {
                Ok(c) => c,
                Err(e) => {
                    last = host_net::fault(&e);
                    continue;
                }
            };
            loop {
                match c.connected() {
                    Ok(true) => return Ok(Ok(c)),
                    Ok(false) => {
                        if park(self, c.level(), Dir::Write, scope, loc)? {
                            return Ok(Err(None));
                        }
                    }
                    Err(e) => {
                        last = host_net::fault(&e);
                        break;
                    }
                }
            }
        }
        Ok(Err(Some(fault_value(self, &last)?)))
    }

    /// `Net.listen` under the real `Io`, after its switch point and the
    /// host and `only` checks.
    fn host_listen(&mut self, scope: u32, host: &str, port: u16, loc: Loc) -> Eval<Value> {
        match self.host_bind(scope, host, port, loc)? {
            Ok(h) => Ok(self.result(Ok(Value::Res(h)))),
            Err(Some(e)) => Ok(self.result(Err(e))),
            Err(None) => Ok(self.cancelled()),
        }
    }

    /// A host listener at `host` and `port`: the first address that binds
    /// (AR-41); the address in use is `Failed` in the simulated words
    /// (NS-1). Else a `net.Error`, or `None` when cancelled.
    pub(super) fn host_bind(
        &mut self,
        scope: u32,
        host: &str,
        port: u16,
        loc: Loc,
    ) -> Eval<Result<Arc<ResId>, Option<Value>>> {
        let addrs = match self.host_addrs(scope, host, port, loc)? {
            Ok(a) => a,
            Err(e) => return Ok(Err(e)),
        };
        let bound = self
            .world
            .host()
            .and_then(|h| host_net::Listener::bind(&mut h.poller, &addrs));
        match bound {
            Ok(l) => Ok(Ok(self
                .world
                .alloc(Res::Listener(Listener::Host(Arc::new(l)))))),
            Err(e) => {
                let f = if host_net::in_use(&e) {
                    host_net::Fault::Failed(format!("address in use: {host}:{port}"))
                } else {
                    host_net::fault(&e)
                };
                Ok(Err(Some(fault_value(self, &f)?)))
            }
        }
    }

    /// `serve`'s loop over host listener `l` (design 849).
    pub(super) fn serve_host(
        &mut self,
        io: u32,
        l: Arc<ResId>,
        handler: Value,
        fallback: String,
        loc: Loc,
    ) -> Eval<Value> {
        self.serve(io, l, handler, true, Some(fallback), loc)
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
        real: Option<String>,
        loc: Loc,
    ) -> Eval<Value> {
        let g = self.open_group(io, loc)?;
        let served = Served {
            handler,
            http,
            real,
        };
        let body = Value::Func(Callable::Served(Arc::new(served)));
        let ran: Eval<()> = loop {
            match self.accept(l.0, io, loc) {
                Ok(Accepted::Conn(item)) => {
                    if let Err(e) = self.start_detached(g, body.clone(), vec![item], loc) {
                        break Err(e);
                    }
                }
                Ok(Accepted::Cancelled) => break Ok(()),
                // The host is out of descriptors or buffers: serve returns
                // only when cancelled (NS-7), so it waits 10 ms in its
                // scope and accepts again.
                Ok(Accepted::Failed(_)) => {
                    let until = self.world.now.saturating_add(10_000_000);
                    if let Err(e) = self.switch(Wait::Sleep(until), io, loc) {
                        break Err(e);
                    }
                    self.world.sync();
                    if self.world.blocked(io) {
                        break Ok(());
                    }
                }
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

    pub(super) fn protocol(&self, reason: &str) -> Eval<Value> {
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
pub(super) fn headers_ok(hs: &Value) -> Eval<bool> {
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
        if !crate::http1::header_ok(k.bytes(), v.bytes()) {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---- URLs (decision NH-1) ----

/// The port of a URL `url_host` accepts: the one written, or 80 for
/// `http` and 443 for `https` (NS-6).
pub(super) fn url_port(url: &str) -> u16 {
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
        let id = w.new_chan().map_err(|_| "chan")?;
        chan(&mut w, Weak::new(), Arc::downgrade(&rx));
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
        let l = w.alloc(Res::Listener(Listener::Sim(SimListener {
            rx,
            key,
            world: WorldRef::default(),
        })));
        w.sweep();
        assert_eq!(w.listeners.len(), 1);
        drop(l);
        w.sweep();
        assert!(w.listeners.is_empty());
        assert_eq!(w.sched.chans.held(), 0, "its channel went with it");
        Ok(())
    }

    // What waits in a pipe or a backlog is some reader's or listener's to
    // take while that lives, and goes with it, though the writer is left.
    #[test]
    fn a_sweep_empties_only_a_pipe_whose_reader_went() -> Result<(), &'static str> {
        let mut w = World::new(0);
        let (tx, rx) = pipe(&mut w).map_err(|_| "pipe")?;
        let backlog = w.new_chan().map_err(|_| "chan")?;
        let listener = Arc::new(End { chan: backlog });
        chan(&mut w, Weak::new(), Arc::downgrade(&listener));
        w.sched
            .chan(tx.tx.chan)
            .map_err(|_| "chan")?
            .push_bytes(vec![7; 3]);
        w.sched
            .chan(backlog)
            .map_err(|_| "chan")?
            .buf
            .push_back(Value::Unit);
        let queued = |w: &mut World| {
            // So that the sweep looks.
            drop(End { chan: backlog });
            w.sweep();
            [tx.tx.chan, backlog].map(|c| w.sched.chans.get(c as usize).map(|c| c.buf.len()))
        };
        assert_eq!(queued(&mut w), [Some(1), Some(1)]);
        drop(rx);
        assert_eq!(queued(&mut w), [Some(0), Some(1)]);
        let c = w.sched.chan(tx.tx.chan).map_err(|_| "chan")?;
        assert_eq!(c.bytes, held(c));
        drop(listener);
        assert_eq!(queued(&mut w), [Some(0), None]);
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
