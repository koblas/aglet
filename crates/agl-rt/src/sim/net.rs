//! The simulated network of a compiled program (DOC-SPEC 8 "Simulation",
//! 13 `std.net`; design 736), a port of `agl-interp`'s `natives/net.rs`:
//! listeners keyed by host and port, loopback connections over in-memory
//! pipes, and the reader and writer over a connection's two halves.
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
//! reaches this module: the build refuses `Net` under the real `Io`.

/// What a task blocked on the network waits for (`agl-interp`
/// `NetWait`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NetWait {
    /// A connection in a listener's backlog.
    Accept,
    /// A chunk, the end of input or a reset on a connection's pipe.
    Read,
}

/// A call's outcome, which the emitted member turns into its `Result`.
pub(crate) const OK: i32 = 0;
pub(crate) const CANCELLED: i32 = 1;
pub(crate) const REFUSED: i32 = 2;
pub(crate) const UNREACHABLE: i32 = 3;
/// `Failed(reason)`, the reason written to the call's `why`.
pub(crate) const FAILED: i32 = 4;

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
fn decimal(n: i64, buf: &mut [u8; 20]) -> &[u8] {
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
mod run {
    use super::{CANCELLED, FAILED, NetWait, OK, REFUSED, UNREACHABLE, decimal, host_name};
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

    /// A listener: the receiving end of its backlog, null once closed.
    #[repr(C)]
    pub struct Listener {
        count: i64,
        backlog: *mut End,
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

    fn empty() -> Str {
        Str {
            ptr: core::ptr::null(),
            off: 0,
            len: 0,
        }
    }

    /// A new counted object of `n` bytes, one owner, marked.
    fn marked_obj(n: usize) -> *mut u8 {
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

    /// Lists a listener at `host`, lower-cased, and `port`.
    fn add(host: &[u8], port: i64, backlog: *mut Chan) {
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
                http: false,
            });
        }
        LISTENERS.store(e, Ordering::Relaxed);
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
    fn text(out: *mut Str, parts: &[&[u8]]) {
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
    /// port are free, and the connections queued in its backlog are
    /// dropped, so their peers read `Reset`. `net.serve` closes the
    /// listener it took; the object goes with its last owner.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_net_close(l: *mut Listener) {
        // SAFETY: a live listener.
        let rx = unsafe { core::mem::replace(&mut (*l).backlog, null_mut()) };
        if rx.is_null() {
            return;
        }
        let c = chan::chan_of(rx);
        remove(c);
        let mut m: *mut u8 = null_mut();
        // SAFETY: the backlog's record lives while its end does.
        while unsafe { (*c).pop((&raw mut m).cast()) } {
            count::release(m, Some(agl_rt_conn_drop));
        }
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
        if agl_rt_io_point(scope) {
            return CANCELLED;
        }
        let h = sys::bytes(host);
        if !host_name(h) {
            text(why, &[b"not a host name: ", h]);
            return FAILED;
        }
        if find(h, port).is_some() {
            let mut buf = [0; 20];
            text(
                why,
                &[b"address in use: ", h, b":", decimal(port, &mut buf)],
            );
            return FAILED;
        }
        let c = Chan::make(new_chan_id(), usize::MAX, 8, Some(queued_conn_drop));
        let rx = chan::end(c, false);
        add(h, port, c);
        let l: *mut Listener = marked_obj(core::mem::size_of::<Listener>()).cast();
        // SAFETY: a fresh block the size of a `Listener`; `out` is a slot.
        unsafe {
            (*l).backlog = rx;
            out.write(l);
        }
        OK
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
    fn boxed<T>(head: T, reset: *const u8, stopped: *const u8, eb: i64) -> *mut u8 {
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
    fn give<T>(v: *mut T, eb: i64, which: usize, err: *mut u8) -> i64 {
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
            (OK, CANCELLED, REFUSED, UNREACHABLE, FAILED),
            (0, 1, 2, 3, 4)
        );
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
