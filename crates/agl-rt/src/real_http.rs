//! `std.http` over host sockets under the real `Io` of a compiled program
//! (DOC-SPEC 13 `std.http`; design 849; `agl-interp`
//! `natives/http_real.rs`, whose behaviour this matches): `http.send` as
//! a client of one request per connection, and the connection task of
//! `http.serve`, which reads the request before the emitted code calls
//! the handler and writes its response after. Both speak HTTP/1.1
//! through the codec the interpreter shares ([`crate::http1`]); the
//! sockets are `net.rs`'s.

#[cfg(not(test))]
pub(crate) mod run {
    use crate::Str;
    use crate::cap;
    use crate::count::{self, agl_rt_str_release};
    use crate::grow::Grow;
    use crate::http1::{self, Method, Reader, Side, Sink, Step};
    use crate::list;
    use crate::net::READ_MAX;
    use crate::net::run::{
        Conn, Listener, Moved, Sock, abort, agl_rt_real_conn_drop, agl_rt_real_net_serve_accept,
        conn_sock, connect_sock, release_sock, sock_finish, sock_read, sock_write, take_sock,
    };
    use crate::sched::run::{Scope, agl_rt_scope_child, internal, lock, running_scope};
    use crate::sim::net::run::{empty, text};
    use crate::sim::net::{CANCELLED, DENIED, OK, PROTOCOL, RESET, decimal, url_target};
    use crate::sys;
    use crate::view::allows;
    use core::mem::MaybeUninit;
    use core::ptr::null_mut;

    /// A growable run of bytes a codec writes or a reader's body.
    struct Bytes(Grow<u8>);

    impl Sink for Bytes {
        fn put(&mut self, bytes: &[u8]) {
            self.0.extend(bytes);
        }
    }

    impl Bytes {
        fn new() -> Bytes {
            Bytes(Grow::new())
        }

        fn as_slice(&self) -> &[u8] {
            self.0.as_slice()
        }

        fn free(mut self) {
            self.0.free();
        }
    }

    /// The `(String, String)` pairs of list `l`, `es` bytes apart.
    fn pairs<'a>(l: *mut u8, es: usize) -> impl Iterator<Item = (&'a [u8], &'a [u8])> + Clone {
        let n = if l.is_null() { 0 } else { list::len(l) };
        (0..n).map(move |i| {
            let k = list::at(l, es, i).cast::<Str>();
            // SAFETY: a `(String, String)` element holds two `Str`s in a
            // row.
            let v = unsafe { k.add(1) };
            (sys::bytes(k), sys::bytes(v))
        })
    }

    /// A new list of the headers of `head` a program is given (AR-54),
    /// each pair `es` bytes.
    fn header_list(head: &[u8], request: bool, es: usize) -> *mut u8 {
        let shown = || http1::fields(head).filter(|(k, _)| http1::shown(k, request));
        let n = shown().count();
        let l = list::new(n, es);
        for (i, (k, v)) in shown().enumerate() {
            let e = list::at(l, es, i).cast::<Str>();
            text(e, &[k]);
            // SAFETY: as in `pairs`.
            text(unsafe { e.add(1) }, &[v]);
        }
        list::set_len(l, n);
        l
    }

    /// Reads one message from `s` as `r` reads it, every byte into `buf`
    /// and the body into `body`: the codec's last step (`Done` or `Bad`),
    /// or how the connection failed.
    fn read_message(
        s: *mut Sock,
        r: &mut Reader,
        (buf, body): (&mut Bytes, &mut Bytes),
        scope: *mut Scope,
        site: i32,
    ) -> Result<Step, Moved> {
        let tmp = sys::alloc(READ_MAX);
        // SAFETY: a fresh block of `READ_MAX` bytes, this call's alone.
        let chunk = unsafe { core::slice::from_raw_parts_mut(tmp, READ_MAX) };
        let mut eof = false;
        let out = loop {
            match r.feed(buf.as_slice(), eof, body) {
                Step::More => {}
                step => break Ok(step),
            }
            match sock_read(lock(), s, chunk, scope, site) {
                Moved::Read(n) => buf.put(chunk.get(..n).unwrap_or_default()),
                Moved::End => eof = true,
                m => break Err(m),
            }
        };
        sys::free_raw(tmp);
        out
    }

    /// Closes `s` after its last bytes were written (design 849,
    /// "Closing gracefully"): finishes the write side, then reads and
    /// drops what the peer still sends, to its end, at most 64 KiB and
    /// 1 s, so the close sends no reset that could overtake the response.
    /// Drops the caller's holder of `s`.
    fn close_gracefully(s: *mut Sock, scope: *mut Scope, site: i32) {
        if sock_finish(s) {
            let mut waiting = MaybeUninit::<Scope>::uninit();
            agl_rt_scope_child(waiting.as_mut_ptr(), scope, http1::DRAIN_NS, true);
            let tmp = sys::alloc(READ_MAX);
            // SAFETY: a fresh block of `READ_MAX` bytes.
            let chunk = unsafe { core::slice::from_raw_parts_mut(tmp, READ_MAX) };
            let mut left = http1::MAX_DRAIN;
            while left > 0 {
                match sock_read(lock(), s, chunk, waiting.as_mut_ptr(), site) {
                    Moved::Read(n) => left = left.saturating_sub(n),
                    _ => break,
                }
            }
            sys::free_raw(tmp);
        }
        release_sock(s);
    }

    /// `http.send(net, req)` under the real `Io` through `scope` at `site`
    /// (design 849), after NH-2's switch point and its URL and header
    /// checks, which the emitted code makes: a header value with a control
    /// byte is `PROTOCOL` with its reason at `why` (AR-54); `https` is `PROTOCOL`
    /// (AR-51); a host the narrowed `Net` may not reach is `DENIED`, the
    /// host at `why`; then the connect, whose fault is its code; one
    /// exchange (AR-52, AR-53), a failure after the connect `RESET`, a
    /// malformed response `PROTOCOL` with its reason at `why` (AR-55), a
    /// cancelled exchange `CANCELLED`, each aborting the connection
    /// (AR-57). `OK` writes the response's status, a new list of its
    /// headers (pairs `esize` bytes) and its body.
    // reason: one C call carries the request and the response's slots.
    #[allow(clippy::too_many_arguments)]
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_http_send(
        scope: *mut Scope,
        method: i32,
        url: *const Str,
        headers: *mut u8,
        esize: i64,
        body: *const Str,
        status: *mut i64,
        out_headers: *mut *mut u8,
        out_body: *mut Str,
        why: *mut Str,
        site: i32,
    ) -> i32 {
        let es = usize::try_from(esize).unwrap_or(0);
        if !pairs(headers, es).all(|(k, v)| http1::header_ok_real(k, v)) {
            text(why, &[http1::REQUEST_HEADER.as_bytes()]);
            return PROTOCOL;
        }
        let u = sys::bytes(url);
        let (Some(t), Some((host, port))) = (
            http1::target(u),
            core::str::from_utf8(u).ok().and_then(url_target),
        ) else {
            internal(b"a URL the check passed has no target")
        };
        if t.https {
            text(why, &[http1::HTTPS.as_bytes()]);
            return PROTOCOL;
        }
        if !allows(scope, host.as_bytes()) {
            text(why, &[host.as_bytes()]);
            return DENIED;
        }
        let m = usize::try_from(method)
            .ok()
            .and_then(Method::of_index)
            .unwrap_or(Method::Get);
        let mut wire = Bytes::new();
        http1::write_request(m, &t, pairs(headers, es), sys::bytes(body), &mut wire);
        let s = match connect_sock(scope, host.as_bytes(), i64::from(port), why, site) {
            Ok(s) => s,
            Err(code) => {
                wire.free();
                return code;
            }
        };
        let mut r = Reader::new(Side::Response {
            head: m == Method::Head,
        });
        let (mut buf, mut got) = (Bytes::new(), Bytes::new());
        let step = match sock_write(lock(), s, wire.as_slice(), scope, site) {
            Moved::End => read_message(s, &mut r, (&mut buf, &mut got), scope, site),
            m => Err(m),
        };
        wire.free();
        let code = match step {
            Ok(Step::Done) => {
                let hs = header_list(r.head(buf.as_slice()), false, es);
                // SAFETY: the caller's slots.
                unsafe {
                    status.write(i64::from(r.status()));
                    out_headers.write(hs);
                }
                text(out_body, &[got.as_slice()]);
                OK
            }
            Ok(Step::Bad(f)) => {
                abort(s);
                text(why, &[f.reason().as_bytes()]);
                PROTOCOL
            }
            Err(Moved::Cancelled) => {
                abort(s);
                CANCELLED
            }
            Ok(Step::More) | Err(_) => {
                abort(s);
                RESET
            }
        };
        release_sock(s);
        buf.free();
        got.free();
        code
    }

    /// A connection of a real `http.serve`: the accepted connection and
    /// `<host>:<port>` of the serve, for a request with no `host` (AR-56).
    #[repr(C)]
    pub struct Item {
        count: i64,
        conn: *mut Conn,
        fallback: Str,
    }

    /// `http.serve`'s accept under the real `Io` (NS-7): as
    /// `agl_rt_real_net_serve_accept`, the connection at `out` in an
    /// [`Item`] with the serve's `host` and `port`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_http_accept(
        l: *mut Listener,
        scope: *mut Scope,
        out: *mut *mut Item,
        host: *const Str,
        port: i64,
        site: i32,
    ) -> i32 {
        let mut c = null_mut();
        let code = agl_rt_real_net_serve_accept(l, scope, &mut c, site);
        if code != OK {
            return code;
        }
        let it: *mut Item = count::new_marked(core::mem::size_of::<Item>()).cast();
        let mut digits = [0; 20];
        // SAFETY: a fresh block the size of an `Item`, its count written;
        // `out` is a slot.
        unsafe {
            (&raw mut (*it).conn).write(c);
            (&raw mut (*it).fallback).write(empty());
            text(
                &raw mut (*it).fallback,
                &[sys::bytes(host), b":", decimal(port, &mut digits)],
            );
            out.write(it);
        }
        OK
    }

    /// The last owner of item `i` went: its connection goes as its last
    /// owner, aborted when the task left it unanswered (NS-5).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_http_item_drop(i: *mut u8) {
        let it: *mut Item = i.cast();
        // SAFETY: an item whose last owner went.
        unsafe {
            count::release((*it).conn.cast(), Some(agl_rt_real_conn_drop));
            agl_rt_str_release((*it).fallback.ptr);
        }
    }

    /// Reads the request of item `i` through the running task's scope at
    /// `site` (design 849): true with its method's index in `http.Method`,
    /// URL (AR-56), headers (a new list, pairs `esize` bytes) and body
    /// written. Else false, the connection answered with the bad
    /// request's status (AR-56) and closed, or left to the item's drop to
    /// abort when it failed or was cancelled.
    // reason: one C call fills each part of the request.
    #[allow(clippy::too_many_arguments)]
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_http_read(
        i: *mut Item,
        method: *mut i32,
        url: *mut Str,
        headers: *mut *mut u8,
        esize: i64,
        body: *mut Str,
        site: i32,
    ) -> bool {
        let scope = running_scope();
        // SAFETY: the task's live item.
        let (c, fallback) = unsafe { ((*i).conn, sys::bytes(&raw const (*i).fallback)) };
        let s = conn_sock(c);
        let mut r = Reader::new(Side::Request);
        let (mut buf, mut got) = (Bytes::new(), Bytes::new());
        let step = read_message(s, &mut r, (&mut buf, &mut got), scope, site);
        let read = match (step, r.method()) {
            (Ok(Step::Done), Some(m)) => {
                let mut u = Bytes::new();
                r.url(buf.as_slice(), fallback, &mut u);
                let es = usize::try_from(esize).unwrap_or(0);
                let hs = header_list(r.head(buf.as_slice()), true, es);
                // SAFETY: the caller's slots.
                unsafe {
                    method.write(i32::try_from(m.index()).unwrap_or(0));
                    headers.write(hs);
                }
                text(url, &[u.as_slice()]);
                text(body, &[got.as_slice()]);
                u.free();
                true
            }
            // The peer went without a byte: nothing to answer.
            (Ok(Step::Bad(_)), _) if buf.as_slice().is_empty() => {
                release_sock(take_sock(c));
                false
            }
            (Ok(Step::Bad(f)), _) => {
                let mut wire = Bytes::new();
                http1::write_refusal(f.status(), &mut wire);
                if let Moved::End = sock_write(lock(), s, wire.as_slice(), scope, site) {
                    close_gracefully(take_sock(c), scope, site);
                }
                wire.free();
                false
            }
            _ => false,
        };
        buf.free();
        got.free();
        read
    }

    /// Writes the handler's response for item `i` through the running
    /// task's scope at `site`: `status`, `headers` (pairs `esize` bytes)
    /// and `body`, no body for a `Head` request (`method` its index), then
    /// closes gracefully (AR-56). A response [`http1::response_ok`]
    /// refuses is logged and the connection left to the item's drop to
    /// abort (AR-60).
    // reason: one C call carries each part of the response.
    #[allow(clippy::too_many_arguments)]
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_http_respond(
        i: *mut Item,
        method: i32,
        status: i64,
        headers: *mut u8,
        esize: i64,
        body: *const Str,
        site: i32,
    ) {
        let es = usize::try_from(esize).unwrap_or(0);
        let status = u16::try_from(status).unwrap_or(500);
        if !http1::response_ok(status, pairs(headers, es)) {
            cap::log_pairs(
                b"error",
                b"the handler's response is not valid HTTP/1.1",
                &[],
            );
            return;
        }
        let head = usize::try_from(method).ok().and_then(Method::of_index) == Some(Method::Head);
        let mut wire = Bytes::new();
        http1::write_response(
            status,
            pairs(headers, es),
            sys::bytes(body),
            head,
            &mut wire,
        );
        let scope = running_scope();
        // SAFETY: the task's live item.
        let c = unsafe { (*i).conn };
        if let Moved::End = sock_write(lock(), conn_sock(c), wire.as_slice(), scope, site) {
            close_gracefully(take_sock(c), scope, site);
        }
        wire.free();
    }
}
