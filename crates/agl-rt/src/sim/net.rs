//! The simulated network of a compiled program (DOC-SPEC 8 "Simulation",
//! 13 `std.net`, `std.http`; designs 736, 799), a port of `agl-interp`'s
//! `natives/net.rs`: listeners keyed by host and port, loopback
//! connections over in-memory pipes, the reader and writer over a
//! connection's two halves, and requests to an `http.serve`, each queued
//! with a one-slot reply channel.
//!
//! A pipe is a [`Chan`] of byte chunks (`Str`s) with no bound (NS-3); a
//! listener's backlog is a channel of `Conn` pointers with no sender. The
//! end counts give the peer's view (NS-4): closed is the end of input, no
//! sender left and not closed is `Reset`, and so is a write with no
//! receiver left. Each call returns a code and the emitted member builds
//! the `Result`; the errors a pipe gives are values the emitter built,
//! copied out as bytes. A `Listener`, a `Conn` and the boxes behind a
//! connection's reader and writer are counted objects marked at creation,
//! as channel ends are, so a crossing walk never visits them and their
//! drops run only when their last owner goes. Only a simulated `main`
//! reaches this module's calls; under the real `Io` they are `net.rs`'s,
//! which share `Net.only`'s views and the helpers here.

/// What a task blocked on the network waits for (`agl-interp`
/// `NetWait`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NetWait {
    /// A connection in a listener's backlog.
    Accept,
    /// A chunk, the end of input or a reset on a connection's pipe.
    Read,
    /// The reply to a request queued at an `http.serve` (`agl-interp`
    /// `NetWait::Reply`).
    Http,
}

/// A call's outcome, which the emitted member turns into its `Result`.
pub(crate) const OK: i32 = 0;
pub(crate) const CANCELLED: i32 = 1;
pub(crate) const REFUSED: i32 = 2;
pub(crate) const UNREACHABLE: i32 = 3;
/// `Failed(reason)`, the reason written to the call's `why`.
pub(crate) const FAILED: i32 = 4;
/// A request whose `http.serve` dropped its reply unsent (NS-5, NS-7).
pub(crate) const RESET: i32 = 5;
/// A host a narrowed `Net` may not reach (NH-4), written to the call's
/// `why` as the program wrote it.
pub(crate) const DENIED: i32 = 6;
/// `http.Error.Protocol(reason)`, the reason written to the call's `why`
/// (design 849, AR-55).
pub(crate) const PROTOCOL: i32 = 7;

/// The host of an `http` or `https` URL as written and its port, the one
/// written or else 80 for `http` and 443 for `https` (NS-6), or `None`
/// when the URL is bad (NH-1; `agl-interp` `url_host`, `url_port`):
/// another scheme, user info, an empty or malformed host, a port that is
/// not 1 to 5 digits up to 65535, or a space or control character.
pub(crate) fn url_target(url: &str) -> Option<(&str, u16)> {
    if url.chars().any(|c| c == ' ' || c.is_control()) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let https = scheme.eq_ignore_ascii_case("https");
    if !(https || scheme.eq_ignore_ascii_case("http")) {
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
    let (host, port) = authority.split_at_checked(split)?;
    if !host_name(host.as_bytes()) {
        return None;
    }
    let port = match port.strip_prefix(':') {
        None if port.is_empty() => {
            if https {
                443
            } else {
                80
            }
        }
        Some(p) if (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) => {
            p.parse::<u16>().ok()?
        }
        _ => return None,
    };
    Some((host, port))
}

pub(crate) use crate::http1::header_ok;

/// A host as NH-1 allows it: ASCII letters, digits, `-` and `.`, or a
/// bracketed IPv6 literal of hex digits, `:` and `.`.
pub(crate) fn host_name(h: &[u8]) -> bool {
    if let [b'[', inner @ .., b']'] = h {
        return !inner.is_empty()
            && inner
                .iter()
                .all(|b| b.is_ascii_hexdigit() || *b == b':' || *b == b'.');
    }
    !h.is_empty()
        && h.iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'.')
}

/// `n` in decimal, into `buf`; the digits written.
pub(crate) fn decimal(n: i64, buf: &mut [u8; 20]) -> &[u8] {
    let mut v = n.unsigned_abs();
    let mut at = buf.len();
    loop {
        at -= 1;
        if let Some(d) = buf.get_mut(at) {
            *d = b'0' + (v % 10) as u8;
        }
        v /= 10;
        if v == 0 || at == 0 {
            break;
        }
    }
    buf.get(at..).unwrap_or_default()
}

#[cfg(not(test))]
pub(crate) mod run {
    use super::{
        CANCELLED, DENIED, FAILED, NetWait, OK, REFUSED, UNREACHABLE, decimal, header_ok,
        host_name, url_target,
    };
    use crate::Str;
    use crate::chan::{self, Chan, End, Wait, agl_rt_end_drop};
    use crate::count::{self, Drop, agl_rt_str_release, text_retain};
    use crate::sched::run::{
        Scope, agl_rt_io_point, block, blocked, internal, new_chan_id, running_scope,
    };
    use crate::stream::{
        FILL_ERR, FILL_NONE, Reader, Writer, agl_rt_reader_boxed, agl_rt_reader_package,
        agl_rt_writer_package,
    };
    use crate::sys;
    use core::ptr::null_mut;
    use core::sync::atomic::{AtomicPtr, Ordering};

    /// The errors a pipe gives, in the order the emitter passes them.
    const RESET: usize = 0;
    const STOPPED: usize = 1;

    /// A listener: the receiving end of its backlog, null once closed,
    /// and the port it was asked for, which it reports (AR-70).
    #[repr(C)]
    pub struct Listener {
        count: i64,
        backlog: *mut End,
        port: i64,
    }

    /// A connection not yet split: the receiving end of the pipe it reads
    /// and the sending end of the one it writes, each null once taken.
    #[repr(C)]
    pub struct Conn {
        count: i64,
        incoming: *mut End,
        outgoing: *mut End,
    }

    /// The source a connection's reader fills from (`agl-interp`
    /// `Incoming`): its pipe's receiving end and the chunk being read,
    /// from `at` on. The two errors, `eb` bytes each, follow it.
    #[repr(C)]
    struct Incoming {
        rx: *mut End,
        rest: Str,
        at: i64,
        eb: i64,
    }

    /// The sink a connection's writer drains to (`agl-interp`
    /// `Outgoing`): its pipe's sending end, null once finished. The two
    /// errors follow it.
    #[repr(C)]
    struct Outgoing {
        tx: *mut End,
        eb: i64,
    }

    /// One open listener (`agl-interp` `World::listeners`): its lower-case
    /// host, its port and its backlog. `http` marks an `http.serve`'s,
    /// which a raw `connect` is refused by.
    struct Entry {
        next: *mut Entry,
        host: *mut u8,
        len: usize,
        port: i64,
        backlog: *mut Chan,
        http: bool,
    }

    /// The open listeners, newest first.
    static LISTENERS: AtomicPtr<Entry> = AtomicPtr::new(null_mut());

    pub(crate) fn empty() -> Str {
        Str {
            ptr: core::ptr::null(),
            off: 0,
            len: 0,
        }
    }

    /// A new counted object of `n` bytes, one owner, marked.
    pub(crate) fn marked_obj(n: usize) -> *mut u8 {
        let p = count::new_obj(n);
        // SAFETY: a fresh block of at least 8 bytes.
        unsafe { p.cast::<i64>().write(1 | count::SHARED) };
        p
    }

    /// Drops an owner of channel end `e`; null-safe.
    fn release_end(e: *mut End) {
        count::release(e.cast(), Some(agl_rt_end_drop));
    }

    /// The bytes of entry `e`'s host.
    fn host_of<'a>(e: &Entry) -> &'a [u8] {
        // SAFETY: the entry's own copy, `len` bytes.
        unsafe { core::slice::from_raw_parts(e.host, e.len) }
    }

    /// The listener at `host` (any case) and `port`.
    fn find<'a>(host: &[u8], port: i64) -> Option<&'a Entry> {
        let mut e = LISTENERS.load(Ordering::Relaxed);
        // SAFETY: listed entries live until removed.
        while let Some(x) = unsafe { e.as_ref() } {
            if x.port == port && host_of(x).eq_ignore_ascii_case(host) {
                return Some(x);
            }
            e = x.next;
        }
        None
    }

    /// Whether something listens at `host`, on any port.
    fn answers(host: &[u8]) -> bool {
        let mut e = LISTENERS.load(Ordering::Relaxed);
        // SAFETY: as in `find`.
        while let Some(x) = unsafe { e.as_ref() } {
            if host_of(x).eq_ignore_ascii_case(host) {
                return true;
            }
            e = x.next;
        }
        false
    }

    /// Lists a listener at `host`, lower-cased, and `port`; `http` for an
    /// `http.serve`'s.
    fn add(host: &[u8], port: i64, backlog: *mut Chan, http: bool) {
        let copy = sys::alloc(host.len().max(1));
        let e: *mut Entry = sys::alloc(core::mem::size_of::<Entry>()).cast();
        // SAFETY: fresh blocks of `host.len()` bytes and of an `Entry`.
        unsafe {
            for (i, b) in host.iter().enumerate() {
                copy.add(i).write(b.to_ascii_lowercase());
            }
            e.write(Entry {
                next: LISTENERS.load(Ordering::Relaxed),
                host: copy,
                len: host.len(),
                port,
                backlog,
                http,
            });
        }
        LISTENERS.store(e, Ordering::Relaxed);
    }

    /// A narrowed `Net` (`Net.only`; design 791): a plain child of the
    /// receiver's scope, first so a pointer to the view is a pointer to a
    /// scope that `blocked` and `deadline` walk through, and the hosts it
    /// may reach, lower case, `n` of them. Made once per receiver and host
    /// list, and kept for the run.
    #[repr(C)]
    struct View {
        scope: Scope,
        next: *mut View,
        hosts: *mut Str,
        n: usize,
    }

    /// The views made so far, newest first.
    static VIEWS: AtomicPtr<View> = AtomicPtr::new(null_mut());

    /// The hosts of view `v`.
    fn hosts_of<'a>(v: &View) -> &'a [Str] {
        if v.n == 0 {
            return &[];
        }
        // SAFETY: the view's own array, `n` strings.
        unsafe { core::slice::from_raw_parts(v.hosts, v.n) }
    }

    /// The view whose scope is `scope` itself; ancestors are not looked
    /// at, so a scope opened under a narrowed `Net` is not narrowed, as
    /// the interpreter's `Cap::of_in` gives one with no host list.
    fn view_at<'a>(scope: *mut Scope) -> Option<&'a View> {
        let mut v = VIEWS.load(Ordering::Relaxed);
        // SAFETY: views live for the run.
        while let Some(x) = unsafe { v.as_ref() } {
            if (&raw const x.scope).cast_mut() == scope {
                return Some(x);
            }
            v = x.next;
        }
        None
    }

    /// Whether a call through `scope` may reach `host`, any case
    /// (`agl-interp` `allows`, NH-4): every host unless `scope` is a view.
    pub(crate) fn allows(scope: *mut Scope, host: &[u8]) -> bool {
        view_at(scope).is_none_or(|v| {
            hosts_of(v)
                .iter()
                .any(|h| sys::bytes(h).eq_ignore_ascii_case(host))
        })
    }

    /// `net.only(hosts)` (`agl-interp` `Net.only`): the view of `scope`
    /// limited to `hosts`, a `List<String>` of `esize`-byte elements,
    /// lower-cased, without repeats, and only those `scope` allows, so a
    /// nested `only` intersects (NH-4). Not a switch point.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_net_only(scope: *mut Scope, hosts: *mut u8, esize: i64) -> *mut Scope {
        let esize = usize::try_from(esize).unwrap_or(0);
        let total = if hosts.is_null() {
            0
        } else {
            crate::list::len(hosts)
        };
        let keep: *mut Str = sys::alloc(total.max(1) * core::mem::size_of::<Str>()).cast();
        let mut n = 0;
        for i in 0..total {
            let h = sys::bytes(crate::list::at(hosts, esize, i).cast::<Str>());
            // SAFETY: `keep` holds `total` strings, `n` of them written.
            let kept = unsafe { core::slice::from_raw_parts(keep, n) };
            if !allows(scope, h) || kept.iter().any(|k| sys::bytes(k).eq_ignore_ascii_case(h)) {
                continue;
            }
            let copy = sys::alloc(h.len());
            // SAFETY: a fresh block of `h.len()` bytes; slot `n` of `keep`.
            unsafe {
                for (j, b) in h.iter().enumerate() {
                    copy.add(j).write(b.to_ascii_lowercase());
                }
                keep.add(n).write(Str {
                    ptr: copy,
                    off: 0,
                    len: h.len() as i64,
                });
            }
            n += 1;
        }
        // SAFETY: `n` strings written.
        let kept = unsafe { core::slice::from_raw_parts(keep, n) };
        let mut v = VIEWS.load(Ordering::Relaxed);
        // SAFETY: views live for the run.
        while let Some(x) = unsafe { v.as_mut() } {
            let same = hosts_of(x).len() == n
                && hosts_of(x)
                    .iter()
                    .zip(kept)
                    .all(|(a, b)| sys::bytes(a) == sys::bytes(b));
            if x.scope.parent() == scope && same {
                for k in kept {
                    sys::free_raw(k.ptr.cast_mut());
                }
                sys::free_raw(keep.cast());
                return &raw mut x.scope;
            }
            v = x.next;
        }
        let view: *mut View = sys::alloc(core::mem::size_of::<View>()).cast();
        // SAFETY: a fresh block the size of a `View`.
        unsafe {
            view.write(View {
                scope: Scope::child(scope),
                next: VIEWS.load(Ordering::Relaxed),
                hosts: keep,
                n,
            });
        }
        VIEWS.store(view, Ordering::Relaxed);
        // SAFETY: the view just written.
        unsafe { &raw mut (*view).scope }
    }

    /// Whether `http.send` through `scope` may reach `url`'s host, which
    /// the caller has checked (NH-2's narrowing step); when not, writes
    /// the host as the URL writes it to `out`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_http_allows(
        scope: *mut Scope,
        url: *const Str,
        out: *mut Str,
    ) -> bool {
        let Some((host, _)) = core::str::from_utf8(sys::bytes(url))
            .ok()
            .and_then(url_target)
        else {
            internal(b"an http request to a URL not checked")
        };
        if allows(scope, host.as_bytes()) {
            return true;
        }
        text(out, &[host.as_bytes()]);
        false
    }

    /// Takes the listener whose backlog is `backlog` off the list: its
    /// host and port are free again.
    fn remove(backlog: *mut Chan) {
        let mut at: *mut *mut Entry = LISTENERS.as_ptr();
        // SAFETY: `at` is the list head or a listed entry's `next`; one
        // worker uses the list.
        unsafe {
            loop {
                let e = *at;
                let Some(x) = e.as_ref() else {
                    return;
                };
                if x.backlog == backlog {
                    *at = x.next;
                    sys::free_raw(x.host);
                    sys::free_raw(e.cast());
                    return;
                }
                at = &raw mut (*e).next;
            }
        }
    }

    /// A pipe's message: a chunk, released when the pipe goes unread.
    extern "C" fn chunk_drop(m: *mut u8) {
        // SAFETY: a queued `Str`.
        agl_rt_str_release(unsafe { (*m.cast::<Str>()).ptr });
    }

    /// A backlog's message: a connection nobody accepted, whose peer then
    /// reads `Reset` (NS-7).
    extern "C" fn queued_conn_drop(m: *mut u8) {
        // SAFETY: a queued `Conn` pointer.
        let c = unsafe { m.cast::<*mut u8>().read() };
        count::release(c, Some(agl_rt_conn_drop));
    }

    /// A compiled value moved into a counted object, marked: the value
    /// follows the header, at [`BOX_HEAD`], and `release` releases what
    /// it holds when the box goes.
    #[repr(C)]
    struct Boxed {
        count: i64,
        release: Drop,
    }

    /// The bytes of a box's header, before its value.
    const BOX_HEAD: usize = core::mem::size_of::<Boxed>();

    /// The value of box `b`, which the box owns.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_box_value(b: *mut u8) -> *mut u8 {
        // SAFETY: a live box: its value follows the header.
        unsafe { b.add(BOX_HEAD) }
    }

    /// A request queued at an `http.serve` (`agl-interp` `request`): the
    /// boxed `http.Request` and the sender of its one-slot reply channel,
    /// whose messages are boxed `http.Response`s. When the item goes with
    /// its reply unsent, the client reads `Reset` (NS-5, NS-7).
    #[repr(C)]
    struct Item {
        count: i64,
        req: *mut u8,
        reply: *mut End,
    }

    /// Moves the `size`-byte value at `v` into a new box, which takes its
    /// owner; `release` releases the value. The caller marked the value:
    /// the box crosses tasks.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_box(v: *const u8, size: i64, release: Drop) -> *mut u8 {
        let n = usize::try_from(size).unwrap_or(0);
        let b = marked_obj(BOX_HEAD + n);
        // SAFETY: a fresh block of a `Boxed` and `n` bytes; `v` holds `n`.
        unsafe {
            (*b.cast::<Boxed>()).release = release;
            core::ptr::copy_nonoverlapping(v, b.add(BOX_HEAD), n);
        }
        b
    }

    /// The last owner of box `b` went: its value is released.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_box_drop(b: *mut u8) {
        // SAFETY: a box whose last owner went.
        unsafe {
            if let Some(r) = (*b.cast::<Boxed>()).release {
                r(b.add(BOX_HEAD));
            }
        }
    }

    /// The last owner of request item `i` went: its request goes, and so
    /// does its reply's sender.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_http_item_drop(i: *mut u8) {
        let i: *mut Item = i.cast();
        // SAFETY: an item whose last owner went.
        unsafe {
            count::release((*i).req, Some(agl_rt_box_drop));
            release_end((*i).reply);
        }
    }

    /// A backlog's message: a request nobody accepted, whose client then
    /// reads `Reset` (NS-7).
    extern "C" fn queued_item_drop(m: *mut u8) {
        // SAFETY: a queued `Item` pointer.
        let i = unsafe { m.cast::<*mut u8>().read() };
        count::release(i, Some(agl_rt_http_item_drop));
    }

    /// A reply channel's message: a response its client did not wait for.
    extern "C" fn reply_drop(m: *mut u8) {
        // SAFETY: a queued box pointer.
        let b = unsafe { m.cast::<*mut u8>().read() };
        count::release(b, Some(agl_rt_box_drop));
    }

    /// The request of item `i`: its value, which the item owns.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_http_item_request(i: *mut u8) -> *mut u8 {
        // SAFETY: a live item; its request is a box.
        agl_rt_box_value(unsafe { (*i.cast::<Item>()).req })
    }

    /// Queues boxed response `b`, which the reply channel takes, as item
    /// `i`'s reply (`agl-interp` `served`): not a switch point.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_http_reply(i: *mut u8, b: *mut u8) {
        // SAFETY: a live item holds its reply's sender, so the record.
        unsafe {
            let c = chan::chan_of((*i.cast::<Item>()).reply);
            (*c).push((&raw const b).cast());
        }
    }

    /// Whether `url` is one `http.send` may send to (NH-1).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_http_url_ok(url: *const Str) -> bool {
        core::str::from_utf8(sys::bytes(url))
            .ok()
            .and_then(url_target)
            .is_some()
    }

    /// Whether every header of `hs`, a `List<(String, String)>` of
    /// `esize`-byte elements, can be written in HTTP/1.1 (NH-9).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_http_headers_ok(hs: *mut u8, esize: i64) -> bool {
        if hs.is_null() {
            return true;
        }
        let esize = usize::try_from(esize).unwrap_or(0);
        (0..crate::list::len(hs)).all(|i| {
            let k = crate::list::at(hs, esize, i).cast::<Str>();
            // SAFETY: a `(String, String)` element holds two `Str`s in a row.
            let v = unsafe { k.add(1) };
            header_ok(sys::bytes(k), sys::bytes(v))
        })
    }

    /// `http.send` of boxed request `req` to `url`, which the caller has
    /// checked, through `scope` at `site`, after the call's one switch
    /// point (`agl-interp` `http_send`, NS-6): the request goes to the
    /// `http.serve` at the URL's host and port, and the call waits for
    /// its reply: `CANCELLED` once `scope` is, then `OK` with the boxed
    /// response at `out`, then `RESET` when the reply went unsent. A raw
    /// listener there, or something listening at the host on another
    /// port, is `REFUSED`; else `UNREACHABLE`. The request is taken:
    /// queued or released.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_http_request(
        scope: *mut Scope,
        url: *const Str,
        req: *mut u8,
        out: *mut *mut u8,
        site: i32,
    ) -> i32 {
        let Some((host, port)) = core::str::from_utf8(sys::bytes(url))
            .ok()
            .and_then(url_target)
        else {
            internal(b"an http request to a URL not checked")
        };
        let (host, port) = (host.as_bytes(), i64::from(port));
        let backlog = match find(host, port) {
            Some(e) if e.http => e.backlog,
            found => {
                count::release(req, Some(agl_rt_box_drop));
                return if found.is_some() || answers(host) {
                    REFUSED
                } else {
                    UNREACHABLE
                };
            }
        };
        let c = Chan::make(new_chan_id(), 1, 8, Some(reply_drop));
        let rx = chan::end(c, false);
        let i: *mut Item = marked_obj(core::mem::size_of::<Item>()).cast();
        // SAFETY: a fresh block the size of an `Item`, its count written;
        // a listed backlog is live.
        unsafe {
            (*i).req = req;
            (*i).reply = chan::end(c, true);
            (*backlog).push((&raw const i).cast());
        }
        let code = loop {
            // SAFETY: `rx` holds the record.
            let ch = unsafe { &mut *c };
            if ch.pop(out.cast()) {
                break OK;
            }
            if ch.no_sender() {
                break super::RESET;
            }
            block(Wait::Net(NetWait::Http, c), scope, site);
            if blocked(scope) {
                break CANCELLED;
            }
        };
        release_end(rx);
        code
    }

    /// One direction of a connection: its sending and receiving ends.
    fn pipe() -> (*mut End, *mut End) {
        let c = Chan::make(
            new_chan_id(),
            usize::MAX,
            core::mem::size_of::<Str>(),
            Some(chunk_drop),
        );
        (chan::end(c, true), chan::end(c, false))
    }

    fn new_conn(incoming: *mut End, outgoing: *mut End) -> *mut Conn {
        let c: *mut Conn = marked_obj(core::mem::size_of::<Conn>()).cast();
        // SAFETY: a fresh block the size of a `Conn`, its count written.
        unsafe {
            (*c).incoming = incoming;
            (*c).outgoing = outgoing;
        }
        c
    }

    /// Writes to `out` a new string of `parts` one after another.
    pub(crate) fn text(out: *mut Str, parts: &[&[u8]]) {
        let n = parts.iter().map(|p| p.len()).sum();
        let p = count::text_buf(n);
        let mut at = 0;
        for part in parts {
            // SAFETY: `p` holds `n` bytes, the sum of the parts.
            unsafe { core::ptr::copy_nonoverlapping(part.as_ptr(), p.add(at), part.len()) };
            at += part.len();
        }
        sys::put_str(out, p, n);
    }

    /// The last owner of connection `c` went: both its halves go, so its
    /// peer reads `Reset` and its writes are `Reset` (NS-4).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_conn_drop(c: *mut u8) {
        let c: *mut Conn = c.cast();
        // SAFETY: a connection whose last owner went.
        unsafe {
            release_end((*c).incoming);
            release_end((*c).outgoing);
        }
    }

    /// The last owner of listener `l` went: it closes.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_listener_drop(l: *mut u8) {
        agl_rt_net_close(l.cast());
    }

    /// Closes listener `l` (`agl-interp` `close_listener`): its host and
    /// port are free, and the connections or requests queued in its
    /// backlog are dropped, so their peers read `Reset`. `net.serve` and
    /// `http.serve` close the listener they serve; the object goes with
    /// its last owner.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_net_close(l: *mut Listener) {
        // SAFETY: a live listener.
        let rx = unsafe { core::mem::replace(&mut (*l).backlog, null_mut()) };
        if rx.is_null() {
            return;
        }
        let c = chan::chan_of(rx);
        remove(c);
        // SAFETY: the backlog's record lives while its end does.
        unsafe { (*c).drop_queued() };
        release_end(rx);
    }

    /// `Net.listen(host, port)` through `scope` (`agl-interp`
    /// `open_listener`): a switch point, then `OK` with the listener at
    /// `out`, `CANCELLED`, or `FAILED` with the reason at `why`: a host
    /// NH-1 refuses, or one an open listener holds at `port`, spelled as
    /// the caller wrote it (NS-1).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_net_listen(
        scope: *mut Scope,
        host: *const Str,
        port: i64,
        out: *mut *mut Listener,
        why: *mut Str,
    ) -> i32 {
        listen(scope, host, port, (out, why), false)
    }

    /// `http.serve`'s listener, as [`agl_rt_net_listen`] opens one: its
    /// backlog queues requests, and a raw `connect` to it is refused.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_http_listen(
        scope: *mut Scope,
        host: *const Str,
        port: i64,
        out: *mut *mut Listener,
        why: *mut Str,
    ) -> i32 {
        listen(scope, host, port, (out, why), true)
    }

    fn listen(
        scope: *mut Scope,
        host: *const Str,
        port: i64,
        (out, why): (*mut *mut Listener, *mut Str),
        http: bool,
    ) -> i32 {
        if agl_rt_io_point(scope) {
            return CANCELLED;
        }
        let h = sys::bytes(host);
        if !host_name(h) {
            text(why, &[b"not a host name: ", h]);
            return FAILED;
        }
        // `http.serve` takes an `Io`, never a narrowed `Net`.
        if !http && !allows(scope, h) {
            text(why, &[h]);
            return DENIED;
        }
        if find(h, port).is_some() {
            let mut buf = [0; 20];
            text(
                why,
                &[b"address in use: ", h, b":", decimal(port, &mut buf)],
            );
            return FAILED;
        }
        let drop: extern "C" fn(*mut u8) = if http {
            queued_item_drop
        } else {
            queued_conn_drop
        };
        let c = Chan::make(new_chan_id(), usize::MAX, 8, Some(drop));
        let rx = chan::end(c, false);
        add(h, port, c, http);
        let l: *mut Listener = marked_obj(core::mem::size_of::<Listener>()).cast();
        // SAFETY: a fresh block the size of a `Listener`; `out` is a slot.
        unsafe {
            (*l).backlog = rx;
            (*l).port = port;
            out.write(l);
        }
        OK
    }

    /// `Listener.port()`: the port `listen` was asked for (AR-70). No
    /// switch point and no check (AR-72).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_listener_port(l: *const Listener) -> i64 {
        // SAFETY: a live listener.
        unsafe { (*l).port }
    }

    /// `Net.connect(host, port)` through `scope` (NS-2): a switch point,
    /// then `CANCELLED`; `FAILED` for a host NH-1 refuses; `OK` with the
    /// client's connection at `out` when a raw listener is at `host` and
    /// `port`, the server's queued in its backlog; `REFUSED` when
    /// something listens at `host` but not so; else `UNREACHABLE`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_net_connect(
        scope: *mut Scope,
        host: *const Str,
        port: i64,
        out: *mut *mut Conn,
        why: *mut Str,
    ) -> i32 {
        if agl_rt_io_point(scope) {
            return CANCELLED;
        }
        let h = sys::bytes(host);
        if !host_name(h) {
            text(why, &[b"not a host name: ", h]);
            return FAILED;
        }
        if !allows(scope, h) {
            text(why, &[h]);
            return DENIED;
        }
        match find(h, port) {
            Some(e) if !e.http => {
                let (up_tx, up_rx) = pipe();
                let (down_tx, down_rx) = pipe();
                let server = new_conn(up_rx, down_tx);
                // SAFETY: a listed backlog is live; `out` is a slot.
                unsafe {
                    (*e.backlog).push((&raw const server).cast());
                    out.write(new_conn(down_rx, up_tx));
                }
                OK
            }
            _ if answers(h) => REFUSED,
            _ => UNREACHABLE,
        }
    }

    /// `Listener.accept()` through `scope`, the running task's when null,
    /// at `site`: a switch point, then the oldest queued connection at
    /// `out` (`OK`), waiting while there is none, or `CANCELLED`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_net_accept(
        l: *mut Listener,
        scope: *mut Scope,
        out: *mut *mut Conn,
        site: i32,
    ) -> i32 {
        let s = if scope.is_null() {
            running_scope()
        } else {
            scope
        };
        if agl_rt_io_point(s) {
            return CANCELLED;
        }
        // SAFETY: a live listener.
        let rx = unsafe { (*l).backlog };
        if rx.is_null() {
            internal(b"an accept on a closed listener");
        }
        let c = chan::chan_of(rx);
        loop {
            // SAFETY: the listener's end holds the record.
            if unsafe { (*c).pop(out.cast()) } {
                return OK;
            }
            block(Wait::Net(NetWait::Accept, c), s, site);
            if blocked(s) {
                return CANCELLED;
            }
        }
    }

    /// Takes half `which` out of connection `c`, which `take self` ends.
    fn take_half(c: *mut Conn, incoming: bool) -> *mut End {
        // SAFETY: a live connection.
        let e = unsafe {
            if incoming {
                core::mem::replace(&mut (*c).incoming, null_mut())
            } else {
                core::mem::replace(&mut (*c).outgoing, null_mut())
            }
        };
        if e.is_null() {
            internal(b"a connection split twice");
        }
        e
    }

    /// The box `{ count, value }` of a source or sink `head`, followed by
    /// the `eb`-byte errors at `reset` and `stopped`.
    pub(crate) fn boxed<T>(head: T, reset: *const u8, stopped: *const u8, eb: i64) -> *mut u8 {
        let eb = usize::try_from(eb).unwrap_or(0);
        let size = core::mem::size_of::<T>();
        let b = marked_obj(8 + size + 2 * eb);
        // SAFETY: a fresh block of the count, `head` and both errors.
        unsafe {
            b.add(8).cast::<T>().write(head);
            let errs = b.add(8 + size);
            core::ptr::copy_nonoverlapping(reset, errs, eb);
            core::ptr::copy_nonoverlapping(stopped, errs.add(eb), eb);
        }
        b
    }

    /// Copies error `which` of the source or sink `head` at `v` to `err`.
    pub(crate) fn give<T>(v: *mut T, eb: i64, which: usize, err: *mut u8) -> i64 {
        let eb = usize::try_from(eb).unwrap_or(0);
        // SAFETY: the errors follow `head` in its box; `err` holds one.
        unsafe {
            let errs = v.cast::<u8>().add(core::mem::size_of::<T>());
            core::ptr::copy_nonoverlapping(errs.add(which * eb), err, eb);
        }
        FILL_ERR
    }

    /// A reader of `size` bytes over the pipe whose receiving end is `rx`.
    fn reader(
        rx: *mut End,
        reset: *const u8,
        stopped: *const u8,
        eb: i64,
        size: i64,
    ) -> *mut Reader {
        let head = Incoming {
            rx,
            rest: empty(),
            at: 0,
            eb,
        };
        let b = boxed(head, reset, stopped, eb);
        // The runtime's own source: its reader calls `net_fill` directly,
        // never through an emitted driver.
        let r = agl_rt_reader_package(b, Some(incoming_drop), size);
        agl_rt_reader_boxed(r, net_fill);
        r
    }

    /// A reader's box went: its pipe has one receiver fewer.
    extern "C" fn incoming_drop(b: *mut u8) {
        // SAFETY: the box `reader` made.
        unsafe {
            let v: *mut Incoming = b.add(8).cast();
            release_end((*v).rx);
            agl_rt_str_release((*v).rest.ptr);
        }
    }

    /// A writer's box went unfinished: its pipe has no sender, so its
    /// peer reads `Reset` (NS-4).
    extern "C" fn outgoing_drop(b: *mut u8) {
        // SAFETY: the box `agl_rt_net_split` made.
        unsafe { release_end((*b.add(8).cast::<Outgoing>()).tx) };
    }

    /// `Incoming::fill` as a package source's fill: up to `max` bytes
    /// into `out`. A switch point first, every time, even when the chunk
    /// being read has bytes left (NS-8); then it waits while the pipe is
    /// empty and its writer is live, a switch point each time.
    extern "C" fn net_fill(v: *mut u8, out: *mut Str, max: i64, err: *mut u8, site: i32) -> i64 {
        let inc: *mut Incoming = v.cast();
        // SAFETY: the reader's live source.
        let eb = unsafe { (*inc).eb };
        let s = running_scope();
        if agl_rt_io_point(s) {
            return give(inc, eb, STOPPED, err);
        }
        // SAFETY: the source's end holds the record.
        let c = chan::chan_of(unsafe { (*inc).rx });
        loop {
            // SAFETY: the reader's live source; `out` is a slot.
            unsafe {
                let (len, at) = ((*inc).rest.len, (*inc).at);
                if at < len {
                    let n = (len - at).min(max);
                    if at == 0 && n == len {
                        // A read of the whole chunk takes it.
                        out.write(core::mem::replace(&mut (*inc).rest, empty()));
                        return n;
                    }
                    let r = &(*inc).rest;
                    text_retain(r.ptr);
                    out.write(Str {
                        ptr: r.ptr,
                        off: r.off + at,
                        len: n,
                    });
                    (*inc).at = at + n;
                    if at + n == len {
                        agl_rt_str_release(r.ptr);
                        (*inc).rest = empty();
                        (*inc).at = 0;
                    }
                    return n;
                }
                let mut chunk = empty();
                if (*c).pop((&raw mut chunk).cast()) {
                    agl_rt_str_release((*inc).rest.ptr);
                    (*inc).rest = chunk;
                    (*inc).at = 0;
                    continue;
                }
                if (*c).closed {
                    return FILL_NONE;
                }
                if (*c).no_sender() {
                    return give(inc, eb, RESET, err);
                }
            }
            block(Wait::Net(NetWait::Read, c), s, site);
            if blocked(s) {
                return give(inc, eb, STOPPED, err);
            }
        }
    }

    /// `Outgoing::drain`: a switch point, even for no bytes; then `Reset`
    /// with no reader left, else the chunk queued for the peer. Never
    /// waits (NS-3).
    extern "C" fn net_drain(v: *mut u8, data: *const Str, err: *mut u8, _site: i32) -> i64 {
        let o: *mut Outgoing = v.cast();
        // SAFETY: the writer's live sink.
        let (tx, eb) = unsafe { ((*o).tx, (*o).eb) };
        if agl_rt_io_point(running_scope()) {
            return give(o, eb, STOPPED, err);
        }
        let c = chan::chan_of(tx);
        // SAFETY: the sink's end holds the record; `data` is a live `Str`.
        unsafe {
            if (*c).receivers == 0 {
                return give(o, eb, RESET, err);
            }
            let d = &*data;
            if d.len <= 0 {
                return 0;
            }
            // The chunk crosses to the peer's task (GT-7).
            text_retain(d.ptr);
            let p = d.ptr;
            count::cross(true, || agl_rt_str_release(p));
            (*c).push(data.cast());
        }
        0
    }

    /// `Outgoing::finish`, which takes the sink: a switch point, then
    /// `Reset` with no reader left, else the pipe closed so the peer reads
    /// to the end (NS-4). The sending end goes either way.
    extern "C" fn net_finish(v: *mut u8, err: *mut u8, _site: i32) -> i64 {
        let o: *mut Outgoing = v.cast();
        // SAFETY: the writer's live sink, which this call takes.
        let (tx, eb) = unsafe { (core::mem::replace(&mut (*o).tx, null_mut()), (*o).eb) };
        let c = chan::chan_of(tx);
        let code = if agl_rt_io_point(running_scope()) {
            give(o, eb, STOPPED, err)
        // SAFETY: the end holds the record.
        } else if unsafe { (*c).receivers == 0 } {
            give(o, eb, RESET, err)
        } else {
            // SAFETY: as above.
            unsafe { (*c).closed = true };
            0
        };
        release_end(tx);
        code
    }

    /// `Conn.split()`: the reader of `size` bytes over its incoming half
    /// and the writer over its outgoing half, at `out[0]` and `out[1]`.
    /// `reset` and `stopped` are `stream.Net(net.Reset)` and `Cancelled`
    /// as `stream.Error | Cancelled`, `eb` bytes each with nothing
    /// counted; `er` and `ed` retain and release that type.
    // reason: an entry the emitted code calls with each operand a value.
    #[allow(clippy::too_many_arguments)]
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_net_split(
        c: *mut Conn,
        reset: *const u8,
        stopped: *const u8,
        eb: i64,
        er: Drop,
        ed: Drop,
        size: i64,
        out: *mut *mut u8,
    ) {
        let rx = take_half(c, true);
        let tx = take_half(c, false);
        let r = reader(rx, reset, stopped, eb, size);
        let b = boxed(Outgoing { tx, eb }, reset, stopped, eb);
        let w: *mut Writer = agl_rt_writer_package(
            b,
            Some(outgoing_drop),
            net_drain,
            net_finish,
            size,
            eb,
            er,
            ed,
        );
        // SAFETY: `out` holds two pointers.
        unsafe {
            out.write(r.cast());
            out.add(1).write(w.cast());
        }
    }

    /// `Conn.reader()`: the outgoing half is finished, so the peer reads
    /// to the end (NS-4), and the reader over the incoming half returned.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_net_reader(
        c: *mut Conn,
        reset: *const u8,
        stopped: *const u8,
        eb: i64,
        size: i64,
    ) -> *mut Reader {
        let tx = take_half(c, false);
        // SAFETY: the end holds the record.
        unsafe { (*chan::chan_of(tx)).closed = true };
        release_end(tx);
        reader(take_half(c, true), reset, stopped, eb, size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `agl-llvm` `emit/net.rs` reads these codes.
    #[test]
    fn codes_keep_the_numbers_the_emitter_reads() {
        assert_eq!(
            (
                OK,
                CANCELLED,
                REFUSED,
                UNREACHABLE,
                FAILED,
                RESET,
                DENIED,
                PROTOCOL
            ),
            (0, 1, 2, 3, 4, 5, 6, 7)
        );
    }

    #[test]
    fn good_urls_give_their_host() {
        let host = |u| url_target(u).map(|(h, _)| h);
        assert_eq!(host("http://api.test/items?id=3"), Some("api.test"));
        assert_eq!(host("HTTPS://a.test"), Some("a.test"));
        assert_eq!(host("http://a.test:0?q=1#f"), Some("a.test"));
        assert_eq!(host("http://a.test:65535/p"), Some("a.test"));
        assert_eq!(host("http://[::1]:80/"), Some("[::1]"));
        assert_eq!(host("http://[::1]"), Some("[::1]"));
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
            "http://a.test/\u{85}",
            "http://[::1/",
            "http://[]/",
            "http://[::1]x/",
            "http://a.test:80:80/",
            "http://:80/",
            "http://[g]/",
            "http://[::1]:x",
            "http://b\u{fc}cher.test/",
        ] {
            assert_eq!(url_target(u), None, "{u}");
        }
    }

    #[test]
    fn ports_default_by_scheme() {
        let port = |u| url_target(u).map(|(_, p)| p);
        assert_eq!(port("http://a.test/x"), Some(80));
        assert_eq!(port("HTTPS://a.test"), Some(443));
        assert_eq!(port("http://a.test:8080/p:q"), Some(8080));
        assert_eq!(port("https://[::1]:9/"), Some(9));
        assert_eq!(port("http://[::1]/"), Some(80));
        assert_eq!(port("http://a.test:0?q"), Some(0));
        assert_eq!(port("https://a.test:65535"), Some(65535));
    }

    #[test]
    fn headers_are_tokens_without_line_breaks() {
        assert!(header_ok(b"content-type", b"text/plain; charset=utf-8"));
        assert!(header_ok(b"x!#$%&'*+-.^_`|~9", b""));
        for (k, v) in [
            (&b""[..], &b"v"[..]),
            (b"a b", b"v"),
            (b"a:b", b"v"),
            (b"k", b"a\rb"),
            (b"k", b"a\nb"),
        ] {
            assert!(!header_ok(k, v), "{k:?} {v:?}");
        }
    }

    #[test]
    fn host_names() {
        for good in ["api.test", "a-b.c", "127.0.0.1", "[::1]", "[fe80::1]"] {
            assert!(host_name(good.as_bytes()), "{good}");
        }
        for bad in [
            "",
            "a b",
            "api.test:80",
            "a_b",
            "[]",
            "[",
            "[g::1]",
            "x/y",
            "ü.test",
        ] {
            assert!(!host_name(bad.as_bytes()), "{bad}");
        }
    }

    #[test]
    fn ports_print_in_decimal() {
        let mut buf = [0; 20];
        assert_eq!(decimal(7000, &mut buf), b"7000");
        assert_eq!(decimal(0, &mut buf), b"0");
        assert_eq!(decimal(65535, &mut buf), b"65535");
    }
}
