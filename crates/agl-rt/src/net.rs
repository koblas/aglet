//! The host's TCP sockets under the real `Io` of a compiled program
//! (DOC-SPEC 13 `std.net`; design 848; `agl-interp` `host/net.rs` and
//! `natives/net.rs`, whose behaviour this matches): the only code of this
//! crate that names a socket. libc is declared here, with the layouts of
//! `sockaddr_in`, `sockaddr_in6` and `addrinfo` per platform (BK-2).
//!
//! Every socket is non-blocking: a call that would block parks its task on
//! the socket's watch ([`crate::poll::Watch`]) and tries again. The host is
//! always asked before a park, never skipped on what an earlier call or
//! event said: a socket reports a change once (design 926). A name is
//! looked up by a job on a helper thread. A connection's socket lives in
//! one shared record that both halves of a split hold, closed when the
//! last goes. What a peer sees (NS-4, AR-45): a writer that goes
//! unfinished aborts the connection at once (`SO_LINGER` 0, close); a
//! reader that goes before its end makes the last half's close an abort.

use core::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// The most one read takes (design 848).
pub(crate) const READ_MAX: usize = 64 * 1024;

unsafe extern "C" {
    fn socket(domain: i32, ty: i32, proto: i32) -> i32;
    fn connect(fd: i32, addr: *const u8, len: u32) -> i32;
    fn bind(fd: i32, addr: *const u8, len: u32) -> i32;
    fn listen(fd: i32, backlog: i32) -> i32;
    fn accept(fd: i32, addr: *mut u8, len: *mut u32) -> i32;
    fn getsockopt(fd: i32, level: i32, name: i32, val: *mut u8, len: *mut u32) -> i32;
    fn setsockopt(fd: i32, level: i32, name: i32, val: *const u8, len: u32) -> i32;
    fn getpeername(fd: i32, addr: *mut u8, len: *mut u32) -> i32;
    fn getsockname(fd: i32, addr: *mut u8, len: *mut u32) -> i32;
    fn recv(fd: i32, buf: *mut u8, n: usize, flags: i32) -> isize;
    fn send(fd: i32, buf: *const u8, n: usize, flags: i32) -> isize;
    fn shutdown(fd: i32, how: i32) -> i32;
    fn close(fd: i32) -> i32;
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn getaddrinfo(
        node: *const u8,
        service: *const u8,
        hints: *const AddrInfo,
        res: *mut *mut AddrInfo,
    ) -> i32;
    fn freeaddrinfo(ai: *mut AddrInfo);
}

/// The host's numbers (libc 0.2.191, `bsd/apple`).
#[cfg(target_os = "macos")]
mod c {
    pub(super) const AF_INET6: i32 = 30;
    pub(super) const SOL_SOCKET: i32 = 0xffff;
    pub(super) const SO_REUSEADDR: i32 = 0x4;
    pub(super) const SO_ERROR: i32 = 0x1007;
    pub(super) const SO_LINGER: i32 = 0x80;
    /// A write to a peer gone raises no `SIGPIPE` (macOS has no
    /// `MSG_NOSIGNAL`).
    pub(super) const SO_NOSIGPIPE: i32 = 0x1022;
    pub(super) const MSG_NOSIGNAL: i32 = 0;
    pub(super) const EAI_SYSTEM: i32 = 11;
    pub(super) const O_NONBLOCK: i32 = 0x4;
    pub(super) const EAGAIN: i32 = 35;
    pub(super) const EINPROGRESS: i32 = 36;
    pub(super) const EAFNOSUPPORT: i32 = 47;
    pub(super) const EADDRINUSE: i32 = 48;
    pub(super) const EADDRNOTAVAIL: i32 = 49;
    pub(super) const ENETUNREACH: i32 = 51;
    pub(super) const ECONNABORTED: i32 = 53;
    pub(super) const ECONNRESET: i32 = 54;
    pub(super) const ENOTCONN: i32 = 57;
    pub(super) const EINVAL: i32 = 22;
    pub(super) const ETIMEDOUT: i32 = 60;
    pub(super) const ECONNREFUSED: i32 = 61;
    pub(super) const EHOSTUNREACH: i32 = 65;
    pub(super) const EPROTO: i32 = 100;
}

/// The host's numbers (libc 0.2.191, `linux_like`, glibc on x86_64 and
/// aarch64).
#[cfg(not(target_os = "macos"))]
mod c {
    pub(super) const AF_INET6: i32 = 10;
    pub(super) const SOL_SOCKET: i32 = 1;
    pub(super) const SO_REUSEADDR: i32 = 2;
    pub(super) const SO_ERROR: i32 = 4;
    pub(super) const SO_LINGER: i32 = 13;
    /// A write to a peer gone raises no `SIGPIPE`.
    pub(super) const MSG_NOSIGNAL: i32 = 0x4000;
    pub(super) const EAI_SYSTEM: i32 = -11;
    pub(super) const O_NONBLOCK: i32 = 0x800;
    pub(super) const EAGAIN: i32 = 11;
    pub(super) const EINPROGRESS: i32 = 115;
    pub(super) const EAFNOSUPPORT: i32 = 97;
    pub(super) const EADDRINUSE: i32 = 98;
    pub(super) const EADDRNOTAVAIL: i32 = 99;
    pub(super) const ENETUNREACH: i32 = 101;
    pub(super) const ECONNABORTED: i32 = 103;
    pub(super) const ECONNRESET: i32 = 104;
    pub(super) const ENOTCONN: i32 = 107;
    pub(super) const EINVAL: i32 = 22;
    pub(super) const ETIMEDOUT: i32 = 110;
    pub(super) const ECONNREFUSED: i32 = 111;
    pub(super) const EHOSTUNREACH: i32 = 113;
    pub(super) const EPROTO: i32 = 71;
    pub(super) const ENONET: i32 = 64;
    pub(super) const ENOPROTOOPT: i32 = 92;
    pub(super) const EOPNOTSUPP: i32 = 95;
    pub(super) const ENETDOWN: i32 = 100;
    pub(super) const EHOSTDOWN: i32 = 112;
}

// The same on both platforms.
const AF_INET: i32 = 2;
const SOCK_STREAM: i32 = 1;
const SHUT_WR: i32 = 1;
const F_GETFL: i32 = 3;
const F_SETFL: i32 = 4;
const EPERM: i32 = 1;
const EINTR: i32 = 4;
const EACCES: i32 = 13;
const EPIPE: i32 = 32;

/// `struct sockaddr_in` (macOS: with `sin_len`).
#[cfg(target_os = "macos")]
#[repr(C)]
struct SockaddrIn {
    len: u8,
    family: u8,
    port: [u8; 2],
    addr: [u8; 4],
    zero: [u8; 8],
}

/// `struct sockaddr_in6` (macOS: with `sin6_len`).
#[cfg(target_os = "macos")]
#[repr(C)]
struct SockaddrIn6 {
    len: u8,
    family: u8,
    port: [u8; 2],
    flowinfo: u32,
    addr: [u8; 16],
    scope: u32,
}

/// `struct addrinfo` (macOS: `ai_canonname` before `ai_addr`).
#[cfg(target_os = "macos")]
#[repr(C)]
struct AddrInfo {
    flags: i32,
    family: i32,
    socktype: i32,
    protocol: i32,
    addrlen: u32,
    canonname: *mut u8,
    addr: *mut u8,
    next: *mut AddrInfo,
}

/// `struct sockaddr_in`.
#[cfg(not(target_os = "macos"))]
#[repr(C)]
struct SockaddrIn {
    family: u16,
    port: [u8; 2],
    addr: [u8; 4],
    zero: [u8; 8],
}

/// `struct sockaddr_in6`.
#[cfg(not(target_os = "macos"))]
#[repr(C)]
struct SockaddrIn6 {
    family: u16,
    port: [u8; 2],
    flowinfo: u32,
    addr: [u8; 16],
    scope: u32,
}

/// `struct addrinfo` (glibc: `ai_addr` before `ai_canonname`).
#[cfg(not(target_os = "macos"))]
#[repr(C)]
struct AddrInfo {
    flags: i32,
    family: i32,
    socktype: i32,
    protocol: i32,
    addrlen: u32,
    addr: *mut u8,
    canonname: *mut u8,
    next: *mut AddrInfo,
}

/// `struct linger`.
#[repr(C)]
struct Linger {
    onoff: i32,
    secs: i32,
}

/// A socket address as the host takes it: its family, its length and
/// its bytes (a `sockaddr_in` or `sockaddr_in6`).
#[derive(Clone, Copy)]
pub(crate) struct Addr {
    family: i32,
    len: u32,
    bytes: [u8; 28],
}

/// The bytes of `v`, a `repr(C)` record of plain fields, into `out`.
fn bytes_of<T>(v: &T, out: &mut [u8; 28]) -> u32 {
    let n = core::mem::size_of::<T>().min(28);
    // SAFETY: `v` is `n` readable bytes; `out` holds 28.
    unsafe { core::ptr::copy_nonoverlapping((v as *const T).cast::<u8>(), out.as_mut_ptr(), n) };
    n as u32
}

/// The host form of `a`.
fn encode(a: SocketAddr) -> Addr {
    let mut bytes = [0; 28];
    let port = a.port().to_be_bytes();
    let (family, len) = match a.ip() {
        IpAddr::V4(ip) => {
            let s = SockaddrIn {
                #[cfg(target_os = "macos")]
                len: core::mem::size_of::<SockaddrIn>() as u8,
                #[cfg(target_os = "macos")]
                family: AF_INET as u8,
                #[cfg(not(target_os = "macos"))]
                family: AF_INET as u16,
                port,
                addr: ip.octets(),
                zero: [0; 8],
            };
            (AF_INET, bytes_of(&s, &mut bytes))
        }
        IpAddr::V6(ip) => {
            let s = SockaddrIn6 {
                #[cfg(target_os = "macos")]
                len: core::mem::size_of::<SockaddrIn6>() as u8,
                #[cfg(target_os = "macos")]
                family: c::AF_INET6 as u8,
                #[cfg(not(target_os = "macos"))]
                family: c::AF_INET6 as u16,
                port,
                flowinfo: 0,
                addr: ip.octets(),
                scope: 0,
            };
            (c::AF_INET6, bytes_of(&s, &mut bytes))
        }
    };
    Addr { family, len, bytes }
}

/// The address of `host` when it is an address literal: IPv4, or IPv6
/// in brackets, which are stripped (AR-43).
pub(crate) fn literal(host: &[u8], port: u16) -> Option<Addr> {
    let h = core::str::from_utf8(host).ok()?;
    if let Some(inner) = h.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        let ip: Ipv6Addr = inner.parse().ok()?;
        return Some(encode(SocketAddr::new(IpAddr::V6(ip), port)));
    }
    let ip: Ipv4Addr = h.parse().ok()?;
    Some(encode(SocketAddr::new(IpAddr::V4(ip), port)))
}

/// An address `getaddrinfo` gave, `len` bytes at `sa` of family
/// `family`, with `port` written in: `None` for a family other than
/// IPv4 and IPv6.
fn from_host(family: i32, sa: *const u8, len: u32, port: u16) -> Option<Addr> {
    let want = if family == AF_INET {
        core::mem::size_of::<SockaddrIn>()
    } else if family == c::AF_INET6 {
        core::mem::size_of::<SockaddrIn6>()
    } else {
        return None;
    };
    if sa.is_null() || (len as usize) < want {
        return None;
    }
    let mut bytes = [0; 28];
    // SAFETY: `sa` holds at least `want` bytes, at most 28.
    unsafe { core::ptr::copy_nonoverlapping(sa, bytes.as_mut_ptr(), want) };
    // The port sits at bytes 2 and 3 of both families on both hosts.
    let [hi, lo] = port.to_be_bytes();
    if let Some(p) = bytes.get_mut(2..4) {
        p.copy_from_slice(&[hi, lo]);
    }
    Some(Addr {
        family,
        len: want as u32,
        bytes,
    })
}

/// A failure in the error map's fixed words (AR-42), a `net.Error`
/// variant; `Failed` keeps the host's number for its reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    Refused,
    Unreachable,
    Reset,
    Failed(i32),
}

/// The error map (design 848): the `net.Error` host error `e` gives.
pub(crate) fn fault(e: i32) -> Fault {
    match e {
        c::ECONNREFUSED => Fault::Refused,
        c::ENETUNREACH | c::EHOSTUNREACH | c::ETIMEDOUT => Fault::Unreachable,
        c::ECONNRESET | EPIPE | c::ECONNABORTED | c::ENOTCONN => Fault::Reset,
        n => Fault::Failed(n),
    }
}

/// The fixed words of `Failed(e)`, or `None` for `os error <e>`.
pub(crate) fn failed_words(e: i32) -> Option<&'static [u8]> {
    match e {
        EACCES | EPERM => Some(b"permission denied"),
        c::EADDRNOTAVAIL => Some(b"address not available"),
        _ => None,
    }
}

/// The fault of a lookup that gave `code` from `getaddrinfo` and `err`,
/// the thread's `errno` then: `EAI_SYSTEM` carries an error number, which
/// the error map reads; every other lookup failure is the name not
/// found.
pub(crate) fn lookup_fault(code: i32, err: i32) -> Fault {
    if code == c::EAI_SYSTEM {
        fault(err)
    } else {
        Fault::Unreachable
    }
}

/// What a lookup job works on and hands back: the host as a C string,
/// the port, and then `getaddrinfo`'s code, the `errno` it left, and the
/// addresses in lookup order (`n` of them, libc `malloc`ed).
#[repr(C)]
struct Lookup {
    host: *mut u8,
    port: u16,
    code: i32,
    err: i32,
    n: usize,
    addrs: *mut Addr,
}

/// The lookup job, on a helper thread: `getaddrinfo` with the hints the
/// interpreter's lookup gives it (stream sockets, any family), so both
/// try a name's addresses in one order (AR-41).
extern "C" fn lookup_job(p: *mut u8) {
    let l: *mut Lookup = p.cast();
    let hints = AddrInfo {
        flags: 0,
        family: 0,
        socktype: SOCK_STREAM,
        protocol: 0,
        addrlen: 0,
        canonname: core::ptr::null_mut(),
        addr: core::ptr::null_mut(),
        next: core::ptr::null_mut(),
    };
    let mut res: *mut AddrInfo = core::ptr::null_mut();
    // SAFETY: the record the worker made, the thread's alone until it is
    // handed back; `host` is a C string.
    unsafe {
        let code = getaddrinfo((*l).host, core::ptr::null(), &hints, &mut res);
        (*l).code = code;
        if code != 0 {
            (*l).err = crate::poll::errno();
            return;
        }
        let mut n = 0;
        let mut ai = res;
        while let Some(a) = ai.as_ref() {
            n += 1;
            ai = a.next;
        }
        let addrs: *mut Addr = crate::poll::raw_alloc(n * core::mem::size_of::<Addr>()).cast();
        let mut got = 0;
        let mut ai = res;
        while let Some(a) = ai.as_ref() {
            if !addrs.is_null()
                && let Some(x) = from_host(a.family, a.addr, a.addrlen, (*l).port)
            {
                addrs.add(got).write(x);
                got += 1;
            }
            ai = a.next;
        }
        freeaddrinfo(res);
        (*l).n = got;
        (*l).addrs = addrs;
    }
}

/// Frees lookup record `p` and all it holds: the host and the addresses.
/// A lookup cut short gives this to [`crate::poll::Poller::abandon`], so
/// its record goes when the job arrives (AR-44).
extern "C" fn drop_lookup(p: *mut u8) {
    let l: *mut Lookup = p.cast();
    // SAFETY: a record `addrs` made, handed back by its job, whose blocks
    // `raw_alloc` made or are null.
    unsafe {
        crate::poll::raw_free((*l).addrs.cast());
        crate::poll::raw_free((*l).host);
    }
    crate::poll::raw_free(p);
}

/// Makes `fd` non-blocking, closed on exec and, on macOS, silent on a
/// write to a peer gone: 0, or the error number.
fn setup(fd: i32) -> i32 {
    // SAFETY: libc calls on a descriptor this module made.
    let ok = unsafe {
        let fl = fcntl(fd, F_GETFL);
        fl >= 0 && fcntl(fd, F_SETFL, fl | c::O_NONBLOCK) == 0
    } && crate::poll::cloexec(fd);
    // macOS refuses the option with `EINVAL` on a socket the peer reset
    // before it was accepted. That socket is still handed on: its first
    // read gives `Reset`, and `SIGPIPE` is ignored for the whole run, so
    // a write to it raises nothing either.
    #[cfg(target_os = "macos")]
    let ok = ok && (set_int(fd, c::SO_NOSIGPIPE, 1) || crate::poll::errno() == c::EINVAL);
    if ok { 0 } else { crate::poll::errno() }
}

/// Sets socket option `name` of `fd` at `SOL_SOCKET` to `v`.
fn set_int(fd: i32, name: i32, v: i32) -> bool {
    // SAFETY: `v` is an `int`.
    unsafe {
        setsockopt(
            fd,
            c::SOL_SOCKET,
            name,
            (&raw const v).cast(),
            core::mem::size_of::<i32>() as u32,
        ) == 0
    }
}

/// Closes `fd` so the peer reads `Reset`: `SO_LINGER` 0, then close.
fn close_reset(fd: i32) {
    let l = Linger { onoff: 1, secs: 0 };
    // SAFETY: `l` is a `struct linger`; `fd` is this module's.
    unsafe {
        setsockopt(
            fd,
            c::SOL_SOCKET,
            c::SO_LINGER,
            (&raw const l).cast(),
            core::mem::size_of::<Linger>() as u32,
        );
        close(fd);
    }
}

/// Closes `fd`.
fn close_fd(fd: i32) {
    // SAFETY: a descriptor this module made.
    unsafe { close(fd) };
}

/// A non-blocking connect to `a`: the socket, its connect made or in
/// progress, or the error number.
fn open(a: &Addr) -> Result<i32, i32> {
    // SAFETY: libc `socket`.
    let fd = unsafe { socket(a.family, SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(crate::poll::errno());
    }
    let e = setup(fd);
    if e != 0 {
        close_fd(fd);
        return Err(e);
    }
    // SAFETY: `bytes` holds `len` bytes of a socket address.
    if unsafe { connect(fd, a.bytes.as_ptr(), a.len) } != 0 {
        let e = crate::poll::errno();
        if e != c::EINPROGRESS && e != EINTR {
            close_fd(fd);
            return Err(e);
        }
    }
    Ok(fd)
}

/// The connections a listener asks the host to queue before they are
/// accepted (AR-83); the host clamps it to its own limit.
const BACKLOG: i32 = 4096;

/// A socket bound (`SO_REUSEADDR`) to `a` and listening, or the error
/// number.
fn bound(a: &Addr) -> Result<i32, i32> {
    // SAFETY: libc `socket`.
    let fd = unsafe { socket(a.family, SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(crate::poll::errno());
    }
    let mut e = setup(fd);
    if e == 0 && !set_int(fd, c::SO_REUSEADDR, 1) {
        e = crate::poll::errno();
    }
    // SAFETY: `bytes` holds `len` bytes of a socket address.
    if e == 0 && unsafe { bind(fd, a.bytes.as_ptr(), a.len) != 0 || listen(fd, BACKLOG) != 0 } {
        e = crate::poll::errno();
    }
    if e != 0 {
        close_fd(fd);
        return Err(e);
    }
    Ok(fd)
}

/// The port socket `fd` is bound to, or the error number. The port sits
/// at the same offset in a `sockaddr_in` and a `sockaddr_in6`, on each
/// platform's layout.
fn local_port(fd: i32) -> Result<i64, i32> {
    const AT: usize = core::mem::offset_of!(SockaddrIn, port);
    const _: () = assert!(AT == core::mem::offset_of!(SockaddrIn6, port));
    let mut sa = [0u8; 128];
    let mut len = 128u32;
    // SAFETY: room for any socket address.
    if unsafe { getsockname(fd, sa.as_mut_ptr(), &mut len) } != 0 {
        return Err(crate::poll::errno());
    }
    match (sa.get(AT), sa.get(AT + 1)) {
        (Some(&hi), Some(&lo)) if len as usize > AT + 1 => {
            Ok(i64::from(u16::from_be_bytes([hi, lo])))
        }
        _ => Err(c::EAFNOSUPPORT),
    }
}

/// Whether a connect in progress on `fd` is made: `Ok(false)` while it
/// is not, the error number when it failed. A connection made and reset
/// before this look is made, with `reset` set: the reset is kept for its
/// first read or write, after the bytes that came.
fn connected(fd: i32, reset: &mut bool) -> Result<bool, i32> {
    let mut err = 0i32;
    let mut len = core::mem::size_of::<i32>() as u32;
    // SAFETY: room for an `int`.
    if unsafe {
        getsockopt(
            fd,
            c::SOL_SOCKET,
            c::SO_ERROR,
            (&raw mut err).cast(),
            &mut len,
        )
    } != 0
    {
        return Err(crate::poll::errno());
    }
    if err != 0 {
        if fault(err) == Fault::Reset {
            *reset = true;
            return Ok(true);
        }
        return Err(err);
    }
    let mut sa = [0u8; 128];
    let mut len = 128u32;
    // SAFETY: room for any socket address.
    if unsafe { getpeername(fd, sa.as_mut_ptr(), &mut len) } == 0 {
        return Ok(true);
    }
    match crate::poll::errno() {
        // macOS gives `EINVAL` for a socket reset between the `SO_ERROR`
        // read above and this look: not known yet, so the next look reads
        // `SO_ERROR` again, which then holds the reset.
        c::ENOTCONN | c::EINVAL => Ok(false),
        e => Err(e),
    }
}

/// Whether `e` is the address in use, which `listen` reports with its
/// host and port (NS-1).
fn in_use(e: i32) -> bool {
    e == c::EADDRINUSE
}

/// Whether `listen` moves on to the next address after `e` (AR-41).
fn next_address(e: i32) -> bool {
    e == c::EADDRNOTAVAIL || e == c::EAFNOSUPPORT
}

/// Whether `accept` skips `e`: a client gone before it was accepted.
/// Linux also passes on the new connection's pending network errors,
/// which accept(2) says to treat as `EAGAIN`.
fn skipped(e: i32) -> bool {
    e == c::ECONNABORTED || e == EINTR || e == c::EPROTO || network_pending(e)
}

/// Whether `e` is a new connection's pending network error, which Linux
/// `accept` passes on.
#[cfg(not(target_os = "macos"))]
fn network_pending(e: i32) -> bool {
    [
        c::ENETDOWN,
        c::ENOPROTOOPT,
        c::EHOSTDOWN,
        c::ENONET,
        c::EHOSTUNREACH,
        c::EOPNOTSUPP,
        c::ENETUNREACH,
    ]
    .contains(&e)
}

#[cfg(target_os = "macos")]
fn network_pending(_: i32) -> bool {
    false
}

#[cfg(not(test))]
pub(crate) mod run {
    use super::{
        Addr, Fault, Lookup, READ_MAX, SHUT_WR, close_fd, close_reset, connected, drop_lookup,
        failed_words, fault, in_use, literal, lookup_fault, lookup_job, next_address, open, recv,
        send, setup, shutdown, skipped,
    };
    use crate::Str;
    use crate::chan::Wait;
    use crate::count::{self, Drop};
    use crate::grow::Grow;
    use crate::poll::{self, Dir, HostWait, Poller, Watch, free_watch};
    use crate::sched::run::{
        Scope, agl_rt_io_point, agl_rt_sleep, block, blocked, internal, running_scope, soft_yield,
    };
    use crate::sim::net::run::{boxed, empty, give, text};
    use crate::sim::net::{
        CANCELLED, DENIED, FAILED, OK, REFUSED, RESET, UNREACHABLE, decimal, host_name,
    };
    use crate::stream::{
        FILL_NONE, Reader, Writer, agl_rt_reader_boxed, agl_rt_reader_package,
        agl_rt_writer_package,
    };
    use crate::sys;
    use crate::view::allows;
    use core::ptr::null_mut;

    /// The errors a stream gives, in the order the emitter passes them.
    const RESET_ERR: usize = 0;
    const STOPPED_ERR: usize = 1;

    /// A connection's socket, which both halves of a split hold.
    pub(crate) struct Sock {
        fd: i32,
        /// Freed with the record, by the last holder.
        watch: *mut Watch,
        /// The halves (or the unsplit connection) holding it.
        holders: u32,
        /// A reader went before its end: the last half aborts.
        reader_left: bool,
        /// Reset before the connect was seen made.
        reset: bool,
        /// Aborted: closed, every call `Reset`.
        aborted: bool,
    }

    /// A connection not yet split: its socket, null once taken.
    #[repr(C)]
    pub struct Conn {
        count: i64,
        sock: *mut Sock,
    }

    /// A listening socket; `fd` is -1 once closed. `port` is the port it
    /// is bound to, read once after it listens (AR-71).
    #[repr(C)]
    pub struct Listener {
        count: i64,
        fd: i32,
        /// Freed with the object, not at the close.
        watch: *mut Watch,
        port: i64,
    }

    /// A reader's source: the socket, whether it read its end, and a
    /// buffer for one read. The two errors, `eb` bytes each, follow it.
    #[repr(C)]
    struct Incoming {
        sock: *mut Sock,
        ended: bool,
        buf: *mut u8,
        eb: i64,
    }

    /// A writer's sink: the socket, null once finished. The two errors
    /// follow it.
    #[repr(C)]
    struct Outgoing {
        sock: *mut Sock,
        eb: i64,
    }

    /// The host poller, made on first use; a poller that cannot be made
    /// stops the program (INV-11).
    fn poller<'a>() -> &'a mut Poller {
        match poll::global() {
            Some(p) => p,
            None => internal(b"the host poller could not be made"),
        }
    }

    /// Parks the running task, whose call on the socket of `watch` would
    /// block, in direction `d` through `scope` at `site`: true when its
    /// cancellation cut the park short. A poller that broke stops the run
    /// (design 844).
    fn park(watch: *mut Watch, d: Dir, scope: *mut Scope, site: i32) -> bool {
        // SAFETY: the watch of an open socket the parked call holds.
        if !unsafe { Watch::park(watch, poller(), d) } {
            internal(b"watching a socket failed");
        }
        block(Wait::Host(HostWait::Sock(watch, d)), scope, site);
        if poller().broken {
            internal(b"waiting on a socket failed");
        }
        blocked(scope)
    }

    /// `f`'s code, with `Failed`'s reason written to `why`.
    fn give_fault(f: Fault, why: *mut Str) -> i32 {
        match f {
            Fault::Refused => REFUSED,
            Fault::Unreachable => UNREACHABLE,
            Fault::Reset => RESET,
            Fault::Failed(e) => {
                match failed_words(e) {
                    Some(w) => text(why, &[w]),
                    None => {
                        let mut buf = [0; 20];
                        text(why, &[b"os error ", decimal(i64::from(e), &mut buf)]);
                    }
                }
                FAILED
            }
        }
    }

    /// A shared socket record over connected `fd`, watched, one holder;
    /// else `fd` closed and the error number, as the interpreter gives it.
    fn new_sock(fd: i32, reset: bool) -> Result<*mut Sock, i32> {
        let watch = match poller().watch_sock(fd) {
            Ok(w) => w,
            Err(e) => {
                close_fd(fd);
                return Err(e);
            }
        };
        let s: *mut Sock = sys::alloc(core::mem::size_of::<Sock>()).cast();
        // SAFETY: a fresh block the size of a `Sock`.
        unsafe {
            s.write(Sock {
                fd,
                watch,
                holders: 1,
                reader_left: false,
                reset,
                aborted: false,
            });
        }
        Ok(s)
    }

    /// Aborts `s` at once: the peer reads the bytes it has, then `Reset`,
    /// and so does a reader still held here, parked on it or not.
    pub(crate) fn abort(s: *mut Sock) {
        // The other half may be reading: the worker's record, and its socket.
        let _mine = crate::races::mine();
        // SAFETY: a live socket record.
        unsafe {
            if core::mem::replace(&mut (*s).aborted, true) {
                return;
            }
            (*(*s).watch).abort(poller());
            close_reset((*s).fd);
        }
    }

    /// Drops a holder of `s`; the last closes it, as an abort when a
    /// reader went before its end, and frees the record.
    pub(crate) fn release_sock(s: *mut Sock) {
        // As in `abort`: the other half may have been the last to use it.
        let _mine = crate::races::mine();
        // SAFETY: a live socket record.
        unsafe {
            (*s).holders = (*s).holders.saturating_sub(1);
            if (*s).holders > 0 {
                return;
            }
            if !(*s).aborted {
                (*(*s).watch).unwatch(poller());
                if (*s).reader_left {
                    close_reset((*s).fd);
                } else {
                    close_fd((*s).fd);
                }
            }
            free_watch((*s).watch);
        }
        sys::free_raw(s.cast());
    }

    fn new_conn(sock: *mut Sock) -> *mut Conn {
        let c: *mut Conn = count::new_marked(core::mem::size_of::<Conn>()).cast();
        // SAFETY: a fresh block the size of a `Conn`, its count written.
        unsafe { (*c).sock = sock };
        c
    }

    /// The addresses of `host` at `port`, looked up through `scope` at
    /// `site` unless it is an address literal; else the call's code,
    /// `CANCELLED` or a fault's, with its reason at `why`. A cancelled
    /// lookup's job runs on and is given up: its record is dropped when
    /// it arrives (AR-81).
    fn addrs(
        scope: *mut Scope,
        host: &[u8],
        port: u16,
        (why, site): (*mut Str, i32),
    ) -> Result<Grow<Addr>, i32> {
        let mut got = Grow::new();
        if let Some(a) = literal(host, port) {
            got.push(a);
            return Ok(got);
        }
        let h = poll::raw_alloc(host.len() + 1);
        let l: *mut Lookup = poll::raw_alloc(core::mem::size_of::<Lookup>()).cast();
        if h.is_null() || l.is_null() {
            sys::out_of_memory();
        }
        // SAFETY: `h` holds the host and its nul; `l` is a fresh record.
        unsafe {
            core::ptr::copy_nonoverlapping(host.as_ptr(), h, host.len());
            h.add(host.len()).write(0);
            l.write(Lookup {
                host: h,
                port,
                code: 0,
                err: 0,
                n: 0,
                addrs: null_mut(),
            });
        }
        let Some(j) = poller().submit(lookup_job, l.cast()) else {
            internal(b"a lookup thread could not be made")
        };
        loop {
            if let Some(done) = poller().take(j) {
                let l: *mut Lookup = done.cast();
                // SAFETY: the record handed back, the worker's again.
                let r = unsafe {
                    if (*l).code != 0 {
                        Err(give_fault(lookup_fault((*l).code, (*l).err), why))
                    } else if (*l).n == 0 {
                        Err(UNREACHABLE)
                    } else {
                        for i in 0..(*l).n {
                            got.push((*l).addrs.add(i).read());
                        }
                        Ok(())
                    }
                };
                drop_lookup(l.cast());
                return r.map(|()| got);
            }
            block(Wait::Host(HostWait::Job(j)), scope, site);
            if poller().broken {
                internal(b"waiting on a lookup failed");
            }
            if blocked(scope) {
                // The job runs on: its record goes when it arrives.
                poller().abandon(j, drop_lookup);
                return Err(CANCELLED);
            }
        }
    }

    /// The checks every real `connect` and `listen` makes first, in the
    /// simulated order: the switch point, the host rule (NH-1) and the
    /// narrowed `Net` (NH-4). `Some(code)` when the call ends there.
    fn first_checks(scope: *mut Scope, h: &[u8], why: *mut Str) -> Option<i32> {
        if agl_rt_io_point(scope) {
            return Some(CANCELLED);
        }
        if !host_name(h) {
            text(why, &[b"not a host name: ", h]);
            return Some(FAILED);
        }
        if !allows(scope, h) {
            text(why, &[h]);
            return Some(DENIED);
        }
        None
    }

    /// `Net.connect(host, port)` under the real `Io` through `scope` at
    /// `site` (design 848): the first checks; port 0 is `REFUSED`; else
    /// each address in order, the first made winning (`OK`, the
    /// connection at `out`), or the last one's fault.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_net_connect(
        scope: *mut Scope,
        host: *const Str,
        port: i64,
        out: *mut *mut Conn,
        why: *mut Str,
        site: i32,
    ) -> i32 {
        let h = sys::bytes(host);
        if let Some(code) = first_checks(scope, h, why) {
            return code;
        }
        match connect_sock(scope, h, port, why, site) {
            Ok(s) => {
                // SAFETY: `out` is a slot.
                unsafe { out.write(new_conn(s)) };
                OK
            }
            Err(code) => code,
        }
    }

    /// A connected socket to `h` at `port` through `scope` at `site`, the
    /// first checks made: port 0 is `REFUSED`; else each address in
    /// order, the first made winning, or the last one's fault, its code
    /// with its reason at `why`.
    pub(crate) fn connect_sock(
        scope: *mut Scope,
        h: &[u8],
        port: i64,
        why: *mut Str,
        site: i32,
    ) -> Result<*mut Sock, i32> {
        let port = match u16::try_from(port) {
            Ok(p) if p > 0 => p,
            _ => return Err(REFUSED),
        };
        let mut list = addrs(scope, h, port, (why, site))?;
        let mut last = Fault::Unreachable;
        let mut code = None;
        for a in list.as_slice() {
            let fd = match open(a) {
                Ok(fd) => fd,
                Err(e) => {
                    last = fault(e);
                    continue;
                }
            };
            let s = match new_sock(fd, false) {
                Ok(s) => s,
                Err(e) => {
                    last = fault(e);
                    continue;
                }
            };
            loop {
                // SAFETY: the record just made, this call's alone.
                let made = unsafe { connected(fd, &mut (*s).reset) };
                match made {
                    Ok(true) => {
                        code = Some(Ok(s));
                        break;
                    }
                    Ok(false) => {
                        // SAFETY: as above.
                        if park(unsafe { (*s).watch }, Dir::Write, scope, site) {
                            release_sock(s);
                            code = Some(Err(CANCELLED));
                            break;
                        }
                    }
                    Err(e) => {
                        last = fault(e);
                        release_sock(s);
                        break;
                    }
                }
            }
            if code.is_some() {
                break;
            }
        }
        list.free();
        code.unwrap_or_else(|| Err(give_fault(last, why)))
    }

    /// How a read or a write on a socket went (design 849).
    pub(crate) enum Moved {
        /// This many bytes read.
        Read(usize),
        /// The peer's end was read, or every byte written.
        End,
        /// The connection failed: `Reset` (AR-42).
        Failed,
        /// The scope parked in was cancelled or ran past its deadline.
        Cancelled,
    }

    /// The socket of connection `c`, which keeps it.
    pub(crate) fn conn_sock(c: *mut Conn) -> *mut Sock {
        // SAFETY: a live connection.
        let s = unsafe { (*c).sock };
        if s.is_null() {
            internal(b"a connection already taken");
        }
        s
    }

    /// Up to `buf.len()` bytes from `s` into `buf`, parking through
    /// `scope` at `site` while there are none.
    pub(crate) fn sock_read(s: *mut Sock, buf: &mut [u8], scope: *mut Scope, site: i32) -> Moved {
        loop {
            // SAFETY: a live socket record; no reference is held across a
            // park.
            let (fd, aborted, kept) = unsafe { ((*s).fd, (*s).aborted, (*s).reset) };
            if aborted {
                return Moved::Failed;
            }
            // SAFETY: `buf` holds `buf.len()` bytes.
            let n = unsafe { recv(fd, buf.as_mut_ptr(), buf.len(), 0) };
            if n > 0 {
                return Moved::Read(n.unsigned_abs());
            }
            if n == 0 {
                return if kept { Moved::Failed } else { Moved::End };
            }
            match poll::errno() {
                super::EINTR => {}
                e if e == super::c::EAGAIN && !kept => {
                    // SAFETY: as above.
                    if park(unsafe { (*s).watch }, Dir::Read, scope, site) {
                        return Moved::Cancelled;
                    }
                }
                _ => return Moved::Failed,
            }
        }
    }

    /// Sends all of `data` on `s`, parking through `scope` at `site` while
    /// the host's buffers are full: `End` once sent.
    pub(crate) fn sock_write(s: *mut Sock, data: &[u8], scope: *mut Scope, site: i32) -> Moved {
        let mut at = 0;
        while at < data.len() {
            // SAFETY: a live socket record.
            let (fd, aborted, kept) = unsafe { ((*s).fd, (*s).aborted, (*s).reset) };
            if aborted || kept {
                return Moved::Failed;
            }
            let rest = data.get(at..).unwrap_or_default();
            // SAFETY: `rest` holds `rest.len()` bytes.
            let n = unsafe { send(fd, rest.as_ptr(), rest.len(), super::c::MSG_NOSIGNAL) };
            if n >= 0 {
                at += n.unsigned_abs();
                continue;
            }
            match poll::errno() {
                super::EINTR => {}
                e if e == super::c::EAGAIN => {
                    // SAFETY: as above.
                    if park(unsafe { (*s).watch }, Dir::Write, scope, site) {
                        return Moved::Cancelled;
                    }
                }
                _ => return Moved::Failed,
            }
        }
        Moved::End
    }

    /// Shuts down `s`'s write side, so the peer reads every byte, then
    /// the end: false when that failed.
    pub(crate) fn sock_finish(s: *mut Sock) -> bool {
        // SAFETY: a live socket record.
        unsafe { !(*s).aborted && shutdown((*s).fd, SHUT_WR) == 0 }
    }

    /// `Net.listen(host, port)` under the real `Io` through `scope` at
    /// `site`: the first checks, then the first address that binds
    /// (AR-41), the listener at `out`; the address in use is `FAILED` in
    /// the simulated words (NS-1).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_net_listen(
        scope: *mut Scope,
        host: *const Str,
        port: i64,
        out: *mut *mut Listener,
        why: *mut Str,
        site: i32,
    ) -> i32 {
        let h = sys::bytes(host);
        if let Some(code) = first_checks(scope, h, why) {
            return code;
        }
        let Ok(p) = u16::try_from(port) else {
            return give_fault(Fault::Failed(super::c::EADDRNOTAVAIL), why);
        };
        let mut list = match addrs(scope, h, p, (why, site)) {
            Ok(a) => a,
            Err(code) => return code,
        };
        let mut last = super::c::EADDRNOTAVAIL;
        let mut fd = None;
        for a in list.as_slice() {
            match super::bound(a) {
                Ok(f) => {
                    fd = Some(f);
                    break;
                }
                Err(e) if next_address(e) => last = e,
                Err(e) => {
                    last = e;
                    break;
                }
            }
        }
        list.free();
        let Some(fd) = fd else {
            if in_use(last) {
                let mut buf = [0; 20];
                text(
                    why,
                    &[b"address in use: ", h, b":", decimal(port, &mut buf)],
                );
                return FAILED;
            }
            return give_fault(fault(last), why);
        };
        let bound_port = match super::local_port(fd) {
            Ok(p) => p,
            Err(e) => {
                close_fd(fd);
                return give_fault(fault(e), why);
            }
        };
        let watch = match poller().watch_sock(fd) {
            Ok(w) => w,
            Err(e) => {
                close_fd(fd);
                return give_fault(fault(e), why);
            }
        };
        let l: *mut Listener = count::new_marked(core::mem::size_of::<Listener>()).cast();
        // SAFETY: a fresh block the size of a `Listener`, its count
        // written; `out` is a slot.
        unsafe {
            (&raw mut (*l).fd).write(fd);
            (&raw mut (*l).watch).write(watch);
            (&raw mut (*l).port).write(bound_port);
            out.write(l);
        }
        OK
    }

    /// `Listener.port()` under the real `Io`: the port captured at
    /// `listen`, the host's pick for port 0; no host call, no switch
    /// point and no check (AR-71, AR-72).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_listener_port(l: *const Listener) -> i64 {
        // SAFETY: a live listener.
        unsafe { (*l).port }
    }

    /// `Listener.accept()` under the real `Io` through `scope`, the
    /// running task's when null, at `site`: a switch point, then a
    /// connection waiting in the backlog at `out` (`OK`), parking while
    /// there is none; `CANCELLED`, or a fault's code with its reason at
    /// `why`. A client gone before it was accepted is skipped.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_net_accept(
        l: *mut Listener,
        scope: *mut Scope,
        out: *mut *mut Conn,
        why: *mut Str,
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
        loop {
            // SAFETY: a live listener.
            let lfd = unsafe { (*l).fd };
            if lfd < 0 {
                internal(b"an accept on a closed listener");
            }
            // SAFETY: libc `accept`, the peer's address not wanted.
            let fd = unsafe { super::accept(lfd, null_mut(), null_mut()) };
            if fd >= 0 {
                let e = setup(fd);
                if e != 0 {
                    close_fd(fd);
                    return give_fault(fault(e), why);
                }
                return match new_sock(fd, false) {
                    // SAFETY: `out` is a slot.
                    Ok(s) => unsafe {
                        out.write(new_conn(s));
                        OK
                    },
                    Err(e) => give_fault(fault(e), why),
                };
            }
            match poll::errno() {
                super::c::EAGAIN => {
                    // SAFETY: a live listener.
                    if park(unsafe { (*l).watch }, Dir::Read, s, site) {
                        return CANCELLED;
                    }
                }
                e if skipped(e) => {}
                e => return give_fault(fault(e), why),
            }
        }
    }

    /// `net.serve`'s accept under the real `Io` (NS-7: serve returns only
    /// when cancelled): `OK` or `CANCELLED`. Any other failure (out of
    /// descriptors or buffers) is not returned: it waits 10 ms through
    /// `scope` and accepts again.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_net_serve_accept(
        l: *mut Listener,
        scope: *mut Scope,
        out: *mut *mut Conn,
        site: i32,
    ) -> i32 {
        loop {
            let mut why = empty();
            let code = agl_rt_real_net_accept(l, scope, out, &mut why, site);
            count::agl_rt_str_release(why.ptr);
            match code {
                OK | CANCELLED => return code,
                _ if agl_rt_sleep(scope, 10_000_000) != 0 => return CANCELLED,
                _ => {}
            }
        }
    }

    /// Closes listener `l`: the host resets the connections still in its
    /// backlog. `net.serve` closes the listener it serves; the object
    /// goes with its last owner.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_net_close(l: *mut Listener) {
        // SAFETY: a live listener.
        unsafe {
            let fd = core::mem::replace(&mut (*l).fd, -1);
            if fd >= 0 {
                (*(*l).watch).unwatch(poller());
                close_fd(fd);
            }
        }
    }

    /// The last owner of listener `l` went: it closes, and no task is
    /// parked on it.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_listener_drop(l: *mut u8) {
        let l: *mut Listener = l.cast();
        agl_rt_real_net_close(l);
        // SAFETY: a listener whose last owner went.
        free_watch(unsafe { (*l).watch });
    }

    /// The last owner of connection `c` went whole: its writer went
    /// unfinished, so it is aborted (NS-4).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_conn_drop(c: *mut u8) {
        let c: *mut Conn = c.cast();
        // SAFETY: a connection whose last owner went.
        let s = unsafe { core::mem::replace(&mut (*c).sock, null_mut()) };
        if !s.is_null() {
            abort(s);
            release_sock(s);
        }
    }

    /// Takes the socket out of connection `c`, which `take self` ends.
    pub(crate) fn take_sock(c: *mut Conn) -> *mut Sock {
        // SAFETY: a live connection.
        let s = unsafe { core::mem::replace(&mut (*c).sock, null_mut()) };
        if s.is_null() {
            internal(b"a connection split twice");
        }
        s
    }

    /// A reader of `size` bytes over socket `s`, holding one holder.
    fn reader(
        s: *mut Sock,
        reset: *const u8,
        stopped: *const u8,
        eb: i64,
        size: i64,
    ) -> *mut Reader {
        let head = Incoming {
            sock: s,
            ended: false,
            buf: null_mut(),
            eb,
        };
        let b = boxed(head, reset, stopped, eb);
        let r = agl_rt_reader_package(b, Some(incoming_drop), size);
        agl_rt_reader_boxed(r, host_fill);
        r
    }

    /// A reader's box went: before its end, the last half aborts.
    extern "C" fn incoming_drop(b: *mut u8) {
        // SAFETY: the box `reader` made.
        unsafe {
            let v: *mut Incoming = b.add(8).cast();
            let s = (*v).sock;
            if !(*v).ended {
                (*s).reader_left = true;
            }
            if !(*v).buf.is_null() {
                sys::free_raw((*v).buf);
            }
            release_sock(s);
        }
    }

    /// A writer's box went: unfinished, the connection is aborted, so the
    /// peer reads `Reset` (NS-4, AR-45).
    extern "C" fn outgoing_drop(b: *mut u8) {
        // SAFETY: the box `agl_rt_real_net_split` made.
        let s = unsafe { (*b.add(8).cast::<Outgoing>()).sock };
        if !s.is_null() {
            abort(s);
            release_sock(s);
        }
    }

    /// The stream error of a failed read, write or finish on an
    /// established connection: `Reset`, whatever the host's error, as the
    /// interpreter gives it (BK-4).
    fn stream_err<T>(v: *mut T, eb: i64, err: *mut u8) -> i64 {
        give(v, eb, RESET_ERR, err)
    }

    /// A host reader's fill: a switch point first ([`soft_yield`]), then
    /// up to `max` bytes, at most 64 KiB, into `out` as a new string,
    /// parking on read readiness while there are none; `FILL_NONE` at the
    /// end.
    extern "C" fn host_fill(v: *mut u8, out: *mut Str, max: i64, err: *mut u8, site: i32) -> i64 {
        let inc: *mut Incoming = v.cast();
        // SAFETY: the reader's live source.
        let eb = unsafe { (*inc).eb };
        let scope = running_scope();
        soft_yield();
        if blocked(scope) {
            return give(inc, eb, STOPPED_ERR, err);
        }
        let want = usize::try_from(max).unwrap_or(0).clamp(1, READ_MAX);
        loop {
            // SAFETY: the reader's live source and the socket it holds;
            // no reference is held across a park.
            let (s, buf) = unsafe {
                if (*inc).buf.is_null() {
                    (*inc).buf = sys::alloc(READ_MAX);
                }
                ((*inc).sock, (*inc).buf)
            };
            // SAFETY: as above.
            let (fd, aborted, kept) = unsafe { ((*s).fd, (*s).aborted, (*s).reset) };
            if aborted {
                return ended_with(inc, eb, true, err);
            }
            // SAFETY: `buf` holds `READ_MAX` bytes.
            let n = unsafe { recv(fd, buf, want, 0) };
            if n > 0 {
                let n = n.unsigned_abs();
                let p = count::text_buf(n);
                // SAFETY: `p` holds `n` bytes, `buf` as many read.
                unsafe { core::ptr::copy_nonoverlapping(buf, p, n) };
                sys::put_str(out, p, n);
                return n as i64;
            }
            if n == 0 {
                return ended_with(inc, eb, kept, err);
            }
            match poll::errno() {
                super::EINTR => {}
                e if e == super::c::EAGAIN => {
                    if kept {
                        return ended_with(inc, eb, true, err);
                    }
                    // SAFETY: the socket the reader holds.
                    if park(unsafe { (*s).watch }, Dir::Read, scope, site) {
                        return give(inc, eb, STOPPED_ERR, err);
                    }
                }
                _ => return ended_with(inc, eb, true, err),
            }
        }
    }

    /// The reader read its end, or `failed`: its going is no abort.
    fn ended_with(inc: *mut Incoming, eb: i64, failed: bool, err: *mut u8) -> i64 {
        // SAFETY: the reader's live source.
        unsafe { (*inc).ended = true };
        if failed {
            stream_err(inc, eb, err)
        } else {
            FILL_NONE
        }
    }

    /// A host writer's drain: a switch point ([`soft_yield`]), even for no
    /// bytes; then all of `data` sent, parking on write readiness while the host's
    /// buffers are full (AR-47). Cut short by cancellation, the bytes
    /// already sent stay sent (AR-44).
    extern "C" fn host_drain(v: *mut u8, data: *const Str, err: *mut u8, site: i32) -> i64 {
        let o: *mut Outgoing = v.cast();
        // SAFETY: the writer's live sink.
        let (s, eb) = unsafe { ((*o).sock, (*o).eb) };
        let scope = running_scope();
        soft_yield();
        if blocked(scope) {
            return give(o, eb, STOPPED_ERR, err);
        }
        let d = sys::bytes(data);
        let (ptr, len) = (d.as_ptr(), d.len());
        let mut at = 0;
        while at < len {
            // SAFETY: the socket the writer holds.
            let (fd, aborted, kept) = unsafe { ((*s).fd, (*s).aborted, (*s).reset) };
            if aborted || kept {
                return stream_err(o, eb, err);
            }
            // SAFETY: `ptr` holds `len` bytes of the caller's live string.
            let n = unsafe { send(fd, ptr.add(at), len - at, super::c::MSG_NOSIGNAL) };
            if n >= 0 {
                at += n.unsigned_abs();
                continue;
            }
            match poll::errno() {
                super::EINTR => {}
                e if e == super::c::EAGAIN => {
                    // SAFETY: as above.
                    if park(unsafe { (*s).watch }, Dir::Write, scope, site) {
                        return give(o, eb, STOPPED_ERR, err);
                    }
                }
                _ => return stream_err(o, eb, err),
            }
        }
        0
    }

    /// A host writer's finish, which takes the sink: a switch point, then
    /// the write side shut down, so the peer reads every byte, then the
    /// end. Cut short by cancellation, the half goes unfinished: aborted.
    extern "C" fn host_finish(v: *mut u8, err: *mut u8, _site: i32) -> i64 {
        let o: *mut Outgoing = v.cast();
        // SAFETY: the writer's live sink, which this call takes.
        let (s, eb) = unsafe { (core::mem::replace(&mut (*o).sock, null_mut()), (*o).eb) };
        if s.is_null() {
            internal(b"a writer finished twice");
        }
        if agl_rt_io_point(running_scope()) {
            abort(s);
            release_sock(s);
            return give(o, eb, STOPPED_ERR, err);
        }
        // SAFETY: the socket the writer held.
        let failed = unsafe { (*s).aborted || shutdown((*s).fd, SHUT_WR) != 0 };
        release_sock(s);
        if failed { stream_err(o, eb, err) } else { 0 }
    }

    /// `Conn.split()` under the real `Io`: as `agl_rt_net_split`, over the
    /// connection's socket, which both halves hold.
    // reason: an entry the emitted code calls with each operand a value.
    #[allow(clippy::too_many_arguments)]
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_net_split(
        c: *mut Conn,
        reset: *const u8,
        stopped: *const u8,
        eb: i64,
        er: Drop,
        ed: Drop,
        size: i64,
        out: *mut *mut u8,
    ) {
        let s = take_sock(c);
        // SAFETY: a live socket record: the connection's hold goes to the
        // reader, and the writer takes one more.
        unsafe { (*s).holders += 1 };
        let r = reader(s, reset, stopped, eb, size);
        let b = boxed(Outgoing { sock: s, eb }, reset, stopped, eb);
        let w: *mut Writer = agl_rt_writer_package(
            b,
            Some(outgoing_drop),
            host_drain,
            host_finish,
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

    /// `Conn.reader()` under the real `Io`: the write side is shut down,
    /// so the peer reads to the end (NS-4), and the reader returned. A
    /// peer already gone shows at the first read.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_real_net_reader(
        c: *mut Conn,
        reset: *const u8,
        stopped: *const u8,
        eb: i64,
        size: i64,
    ) -> *mut Reader {
        let s = take_sock(c);
        // SAFETY: a live socket record.
        unsafe { shutdown((*s).fd, SHUT_WR) };
        reader(s, reset, stopped, eb, size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};

    #[test]
    fn a_listener_on_port_0_reads_back_the_hosts_pick() {
        for ip in ["127.0.0.1", "::1"] {
            let a = encode(SocketAddr::new(ip.parse().unwrap(), 0));
            let Ok(fd) = bound(&a) else {
                continue; // no such family on this host
            };
            let picked = local_port(fd).unwrap();
            // Asked again while still open: the same port, and a second
            // bind to it is refused (no release window for another
            // process to take the port).
            assert_eq!(local_port(fd).unwrap(), picked, "{ip}");
            let port = u16::try_from(picked).unwrap();
            assert!(port > 0, "{ip}: {picked}");
            assert!(bound(&encode(SocketAddr::new(ip.parse().unwrap(), port))).is_err());
            close_fd(fd);
        }
    }

    #[test]
    fn socket_addresses_have_the_host_layout() {
        assert_eq!(size_of::<SockaddrIn>(), 16);
        assert_eq!(size_of::<SockaddrIn6>(), 28);
        assert_eq!(offset_of!(SockaddrIn, port), 2);
        assert_eq!(offset_of!(SockaddrIn, addr), 4);
        assert_eq!(offset_of!(SockaddrIn6, port), 2);
        assert_eq!(offset_of!(SockaddrIn6, flowinfo), 4);
        assert_eq!(offset_of!(SockaddrIn6, addr), 8);
        assert_eq!(offset_of!(SockaddrIn6, scope), 24);
        assert_eq!(size_of::<Linger>(), 8);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn addrinfo_has_the_macos_layout() {
        assert_eq!(size_of::<AddrInfo>(), 48);
        assert_eq!(offset_of!(AddrInfo, addrlen), 16);
        assert_eq!(offset_of!(AddrInfo, canonname), 24);
        assert_eq!(offset_of!(AddrInfo, addr), 32);
        assert_eq!(offset_of!(AddrInfo, next), 40);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn addrinfo_has_the_glibc_layout() {
        assert_eq!(size_of::<AddrInfo>(), 48);
        assert_eq!(offset_of!(AddrInfo, addrlen), 16);
        assert_eq!(offset_of!(AddrInfo, addr), 24);
        assert_eq!(offset_of!(AddrInfo, canonname), 32);
        assert_eq!(offset_of!(AddrInfo, next), 40);
    }

    #[test]
    fn the_error_map_gives_fixed_words() {
        assert_eq!(fault(c::ECONNREFUSED), Fault::Refused);
        assert_eq!(fault(c::EHOSTUNREACH), Fault::Unreachable);
        assert_eq!(fault(c::ETIMEDOUT), Fault::Unreachable);
        assert_eq!(fault(EPIPE), Fault::Reset);
        assert_eq!(fault(c::ENOTCONN), Fault::Reset);
        assert_eq!(failed_words(EPERM), Some(&b"permission denied"[..]));
        assert_eq!(
            failed_words(c::EADDRNOTAVAIL),
            Some(&b"address not available"[..])
        );
        assert_eq!(fault(9999), Fault::Failed(9999));
        assert_eq!(failed_words(9999), None);
        assert!(in_use(c::EADDRINUSE));
    }

    #[test]
    fn a_failed_lookup_is_unreachable_unless_it_carries_an_error_number() {
        assert_eq!(lookup_fault(8, 0), Fault::Unreachable);
        assert_eq!(lookup_fault(c::EAI_SYSTEM, EACCES), Fault::Failed(EACCES));
    }

    #[test]
    fn address_literals_parse_and_brackets_strip() {
        let a = literal(b"127.0.0.1", 8080).unwrap();
        assert_eq!((a.family, a.len), (AF_INET, 16));
        assert_eq!(a.bytes.get(2..8), Some(&[0x1f, 0x90, 127, 0, 0, 1][..]));
        let b = literal(b"[::1]", 80).unwrap();
        assert_eq!((b.family, b.len), (c::AF_INET6, 28));
        assert_eq!(b.bytes.get(23), Some(&1));
        assert!(literal(b"::1", 80).is_none());
        assert!(literal(b"localhost", 80).is_none());
    }

    #[test]
    fn a_literal_connects_to_a_loopback_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let a = literal(b"127.0.0.1", port).unwrap();
        let fd = open(&a).unwrap();
        let (_peer, _) = l.accept().unwrap();
        let mut reset = false;
        let start = std::time::Instant::now();
        while !connected(fd, &mut reset).unwrap() {
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
        }
        assert!(!reset);
        close_fd(fd);
    }

    #[test]
    fn a_reset_before_the_first_look_is_kept_for_the_first_read() {
        use std::os::fd::IntoRawFd;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let fd = open(&literal(b"127.0.0.1", port).unwrap()).unwrap();
        let (peer, _) = l.accept().unwrap();
        // The peer aborts before this side first looks.
        close_reset(peer.into_raw_fd());
        std::thread::sleep(std::time::Duration::from_millis(50));
        let mut reset = false;
        assert_eq!(connected(fd, &mut reset), Ok(true), "made, then reset");
        assert!(reset, "the reset is kept");
        let mut buf = [0u8; 8];
        // SAFETY: room for 8 bytes.
        let n = unsafe { recv(fd, buf.as_mut_ptr(), buf.len(), 0) };
        assert!(n <= 0, "no bytes came");
        close_fd(fd);
    }

    #[test]
    fn a_connection_reset_before_its_accept_is_set_up() {
        use std::os::fd::{AsRawFd, IntoRawFd};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let peer = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        // The client aborts before the server accepts.
        close_reset(peer.into_raw_fd());
        std::thread::sleep(std::time::Duration::from_millis(50));
        // SAFETY: libc `accept` on a listening socket, no address wanted.
        let fd =
            unsafe { super::accept(l.as_raw_fd(), core::ptr::null_mut(), core::ptr::null_mut()) };
        assert!(fd >= 0, "accepted");
        // The case the fix is for: the host refuses the option here.
        #[cfg(target_os = "macos")]
        assert!(!set_int(fd, c::SO_NOSIGPIPE, 1), "the reset has landed");
        assert_eq!(setup(fd), 0, "a reset socket is still set up");
        close_fd(fd);
    }

    #[test]
    fn accept_skips_a_client_gone_and_nothing_else() {
        assert!(skipped(c::ECONNABORTED));
        assert!(skipped(EINTR));
        assert!(skipped(c::EPROTO));
        assert!(!skipped(c::EAGAIN));
        assert!(!skipped(c::ECONNREFUSED));
        #[cfg(not(target_os = "macos"))]
        for e in [
            c::ENETDOWN,
            c::ENOPROTOOPT,
            c::EHOSTDOWN,
            c::ENONET,
            c::EHOSTUNREACH,
            c::EOPNOTSUPP,
            c::ENETUNREACH,
        ] {
            assert!(skipped(e), "Linux passes on pending error {e}");
        }
    }

    #[test]
    fn listen_moves_past_an_address_not_here_to_the_next() {
        let gone = bound(&literal(b"192.0.2.1", 0).unwrap()).unwrap_err();
        assert!(next_address(gone), "error {gone} moves on");
        let fd = bound(&literal(b"127.0.0.1", 0).unwrap()).unwrap();
        close_fd(fd);
        assert!(!next_address(c::EADDRINUSE));
    }

    /// A fresh lookup record for `host`, as `run::addrs` makes one.
    fn lookup_of(host: &[u8]) -> *mut u8 {
        let h = crate::poll::raw_alloc(host.len() + 1);
        let l: *mut Lookup = crate::poll::raw_alloc(size_of::<Lookup>()).cast();
        // SAFETY: `h` has room for the name and its nul; `l` for a record.
        unsafe {
            core::ptr::copy_nonoverlapping(host.as_ptr(), h, host.len());
            h.add(host.len()).write(0);
            l.write(Lookup {
                host: h,
                port: 80,
                code: 0,
                err: 0,
                n: 0,
                addrs: core::ptr::null_mut(),
            });
        }
        l.cast()
    }

    static DROPPED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    extern "C" fn counted_drop(p: *mut u8) {
        drop_lookup(p);
        DROPPED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn a_lookup_given_up_is_dropped_when_it_arrives_or_at_once() {
        use std::sync::atomic::Ordering::SeqCst;
        let mut p = crate::poll::Poller::new().unwrap();
        // Given up while it runs: its record goes when it arrives, and
        // nothing is left to take.
        let j = p.submit(lookup_job, lookup_of(b"localhost")).unwrap();
        p.abandon(j, counted_drop);
        while DROPPED.load(SeqCst) < 1 {
            assert!(p.wait(Some(10_000_000_000)));
        }
        assert!(!p.finished(j) && p.take(j).is_none());
        // Already arrived: dropped by the call, an empty name (not found,
        // no addresses) too.
        for host in [&b"localhost"[..], b""] {
            let k = p.submit(lookup_job, lookup_of(host)).unwrap();
            while !p.finished(k) {
                assert!(p.wait(Some(10_000_000_000)));
            }
            let before = DROPPED.load(SeqCst);
            p.abandon(k, counted_drop);
            assert_eq!(DROPPED.load(SeqCst), before + 1);
            assert!(!p.finished(k) && p.take(k).is_none());
        }
    }

    #[test]
    fn a_lookup_of_localhost_gives_inet_addresses_at_the_port() {
        let host = b"localhost\0";
        let h = crate::poll::raw_alloc(host.len());
        // SAFETY: `h` holds the name and its nul.
        unsafe { core::ptr::copy_nonoverlapping(host.as_ptr(), h, host.len()) };
        let mut l = Lookup {
            host: h,
            port: 8080,
            code: 0,
            err: 0,
            n: 0,
            addrs: core::ptr::null_mut(),
        };
        lookup_job((&raw mut l).cast());
        assert_eq!(l.code, 0);
        assert!(l.n >= 1);
        for i in 0..l.n {
            // SAFETY: the job wrote `n` addresses.
            let a = unsafe { l.addrs.add(i).read() };
            assert!(a.family == AF_INET || a.family == c::AF_INET6);
            assert_eq!(a.bytes.get(2..4), Some(&[0x1f, 0x90][..]), "the port");
        }
        crate::poll::raw_free(l.addrs.cast());
        crate::poll::raw_free(h);
        // A family other than IPv4 and IPv6 is skipped.
        let sa = [0u8; 16];
        assert!(from_host(1, sa.as_ptr(), 16, 80).is_none());
    }
}
