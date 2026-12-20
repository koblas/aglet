//! The host's TCP sockets under the real `Io` of `agl run` (DOC-SPEC 13
//! `std.net`; design 848): the only code of this crate that names a
//! socket. Every socket is non-blocking: a call that would block gives
//! `WouldBlock`, and its caller parks on the socket's level watch and
//! tries again. A name is looked up by a job on a helper thread.
//!
//! A connection's socket lives in one [`Conn`] that both halves of a
//! split share, and closes when the last half goes. What a peer sees
//! (NS-4, AR-45): a writer that goes unfinished aborts the connection at
//! once (`SO_LINGER` 0, close); a reader that goes before its end makes
//! the last half's close an abort.

use super::poll::{Done, JobId, Level, Poller};
use socket2::{Domain, SockAddr, Socket, Type};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// The most one read takes (design 848).
pub(crate) const READ_MAX: usize = 64 * 1024;

/// The host's error numbers the error map reads (libc 0.2.180).
#[cfg(target_os = "macos")]
mod errno {
    pub(super) const EPERM: i32 = 1;
    pub(super) const EINTR: i32 = 4;
    pub(super) const EACCES: i32 = 13;
    pub(super) const EPIPE: i32 = 32;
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
    pub(super) const MSG_NOSIGNAL: i32 = 0;
}

#[cfg(not(target_os = "macos"))]
mod errno {
    pub(super) const EPERM: i32 = 1;
    pub(super) const EINTR: i32 = 4;
    pub(super) const EACCES: i32 = 13;
    pub(super) const EPIPE: i32 = 32;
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
    /// A write to a peer gone raises no `SIGPIPE`.
    pub(super) const MSG_NOSIGNAL: i32 = 0x4000;
}

/// A failure in the error map's fixed words (AR-42), a `net.Error`
/// variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    Refused,
    Unreachable,
    Reset,
    Failed(String),
}

/// The error map (design 848): the `net.Error` a host error gives.
pub(crate) fn fault(e: &io::Error) -> Fault {
    use errno::*;
    match e.raw_os_error() {
        Some(ECONNREFUSED) => Fault::Refused,
        Some(ENETUNREACH | EHOSTUNREACH | ETIMEDOUT) => Fault::Unreachable,
        Some(ECONNRESET | EPIPE | ECONNABORTED | ENOTCONN) => Fault::Reset,
        Some(EACCES | EPERM) => Fault::Failed("permission denied".into()),
        Some(EADDRNOTAVAIL) => Fault::Failed("address not available".into()),
        Some(n) => Fault::Failed(format!("os error {n}")),
        None => Fault::Failed("os error 0".into()),
    }
}

/// Whether `e` is the address in use, which `listen` reports with its
/// host and port (NS-1).
pub(crate) fn in_use(e: &io::Error) -> bool {
    e.raw_os_error() == Some(errno::EADDRINUSE)
}

/// Whether a call that gave `e` is tried again at once.
fn again(e: &io::Error) -> bool {
    e.raw_os_error() == Some(errno::EINTR)
}

/// The address of `host` when it is an address literal: IPv4, or IPv6
/// in brackets, which are stripped (AR-43).
pub(crate) fn literal(host: &str, port: u16) -> Option<SocketAddr> {
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return inner
            .parse::<Ipv6Addr>()
            .ok()
            .map(|a| SocketAddr::new(IpAddr::V6(a), port));
    }
    host.parse::<Ipv4Addr>()
        .ok()
        .map(|a| SocketAddr::new(IpAddr::V4(a), port))
}

/// What a lookup job hands back: the addresses in lookup order.
type Looked = Result<Vec<SocketAddr>, Fault>;

/// Starts looking `host` up on a helper thread; [`looked_up`] reads what
/// the job hands back.
pub(crate) fn lookup(poller: &mut Poller, host: &str, port: u16) -> io::Result<JobId> {
    let host = host.to_string();
    poller.submit(move || -> Done {
        let got: Looked = match (host.as_str(), port).to_socket_addrs() {
            Ok(addrs) => {
                let v: Vec<SocketAddr> = addrs.collect();
                if v.is_empty() {
                    Err(Fault::Unreachable)
                } else {
                    Ok(v)
                }
            }
            Err(e) => Err(lookup_fault(&e)),
        };
        Box::new(got)
    })
}

/// The fault of a failed lookup: `EAI_SYSTEM` carries an error number,
/// which the error map reads; every other lookup failure is the name
/// not found.
fn lookup_fault(e: &io::Error) -> Fault {
    if e.raw_os_error().is_some() {
        fault(e)
    } else {
        Fault::Unreachable
    }
}

/// The addresses a lookup job handed back.
pub(crate) fn looked_up(done: Done) -> Looked {
    match done.downcast::<Looked>() {
        Ok(got) => *got,
        Err(_) => Err(Fault::Unreachable),
    }
}

/// A connection's socket, which both halves of a split share.
#[derive(Debug)]
pub(crate) struct Conn {
    level: Level,
    /// `None` once aborted.
    socket: Mutex<Option<Socket>>,
    /// A reader went before its end: the last half aborts.
    reader_left: AtomicBool,
    /// Reset before the connect was seen made.
    reset: AtomicBool,
}

impl Conn {
    /// A non-blocking connect to `addr`, watched: the connection and
    /// whether it is already made.
    pub(crate) fn open(poller: &mut Poller, addr: SocketAddr) -> io::Result<Conn> {
        let s = Socket::new(Domain::for_address(addr), Type::STREAM, None)?;
        s.set_nonblocking(true)?;
        match s.connect(&SockAddr::from(addr)) {
            Ok(()) => {}
            Err(e) if e.raw_os_error() == Some(errno::EINPROGRESS) => {}
            Err(e) => return Err(e),
        }
        Conn::adopt(poller, s)
    }

    /// A connection over socket `s`, made non-blocking and watched.
    pub(crate) fn adopt(poller: &mut Poller, s: Socket) -> io::Result<Conn> {
        use std::os::fd::AsRawFd as _;
        s.set_nonblocking(true)?;
        let level = poller.watch_level(s.as_raw_fd())?;
        Ok(Conn {
            level,
            socket: Mutex::new(Some(s)),
            reader_left: AtomicBool::new(false),
            reset: AtomicBool::new(false),
        })
    }

    pub(crate) fn level(&self) -> &Level {
        &self.level
    }

    fn socket(&self) -> MutexGuard<'_, Option<Socket>> {
        self.socket
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// With `s` the socket, or `Reset` once aborted.
    fn with<T>(&self, f: impl FnOnce(&Socket) -> io::Result<T>) -> io::Result<T> {
        match &*self.socket() {
            Some(s) => f(s),
            None => Err(io::Error::from_raw_os_error(errno::ECONNRESET)),
        }
    }

    /// Whether a connect in progress is made: `Ok(false)` while it is
    /// not, `Err` when it failed.
    pub(crate) fn connected(&self) -> io::Result<bool> {
        self.with(|s| {
            if let Some(e) = s.take_error()? {
                // Made, then reset before this look: the reset is kept for
                // the first read or write, after the bytes that came.
                if fault(&e) == Fault::Reset {
                    self.reset.store(true, Ordering::Relaxed);
                    return Ok(true);
                }
                return Err(e);
            }
            match s.peer_addr() {
                Ok(_) => Ok(true),
                // macOS gives `EINVAL` for a socket reset between the
                // `take_error` above and this look: not known yet, so the
                // next look takes the error again, which then holds the
                // reset.
                Err(e) if matches!(e.raw_os_error(), Some(errno::ENOTCONN | errno::EINVAL)) => {
                    Ok(false)
                }
                Err(e) => Err(e),
            }
        })
    }

    /// Up to `max` bytes, at most [`READ_MAX`]; none at the end.
    pub(crate) fn read(&self, max: usize) -> io::Result<Vec<u8>> {
        use std::io::Read as _;
        let mut buf = vec![0u8; max.clamp(1, READ_MAX)];
        let n = loop {
            match self.with(|mut s| s.read(&mut buf)) {
                Err(e) if again(&e) => {}
                Ok(0) => break self.kept_reset(0)?,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    break self.kept_reset(0).and(Err(e))?;
                }
                got => break got?,
            }
        };
        buf.truncate(n);
        Ok(buf)
    }

    /// `Reset` when [`Conn::connected`] kept one, else `n`.
    fn kept_reset(&self, n: usize) -> io::Result<usize> {
        if self.reset.load(Ordering::Relaxed) {
            return Err(io::Error::from_raw_os_error(errno::ECONNRESET));
        }
        Ok(n)
    }

    /// Writes some of `data`: how many bytes went.
    pub(crate) fn write(&self, data: &[u8]) -> io::Result<usize> {
        self.kept_reset(0)?;
        loop {
            match self.with(|s| s.send_with_flags(data, errno::MSG_NOSIGNAL)) {
                Err(e) if again(&e) => {}
                got => return got,
            }
        }
    }

    /// Finishes the write side: the peer reads every byte, then the end.
    pub(crate) fn shutdown_write(&self) -> io::Result<()> {
        self.with(|s| s.shutdown(std::net::Shutdown::Write))
    }

    /// Unwatches and aborts the connection at once: the peer reads the
    /// bytes it has, then `Reset`, and so does a reader still held here,
    /// parked on it or not.
    pub(crate) fn abort(&self) {
        let gone = self.socket().take();
        if let Some(s) = gone {
            self.level.abort();
            let _ = s.set_linger(Some(std::time::Duration::ZERO));
            drop(s);
        }
    }
}

impl Drop for Conn {
    /// The last half went: an abort when a reader went before its end,
    /// else a close.
    fn drop(&mut self) {
        let left = self.reader_left.load(Ordering::Relaxed);
        if let Some(s) = self.socket().take() {
            self.level.unwatch();
            if left {
                let _ = s.set_linger(Some(std::time::Duration::ZERO));
            }
            drop(s);
        }
    }
}

/// The read half of a connection.
#[derive(Debug)]
pub(crate) struct ReadHalf {
    conn: Arc<Conn>,
    /// It read the end, or an error: its going is no abort.
    pub(crate) ended: bool,
}

impl ReadHalf {
    pub(crate) fn new(conn: Arc<Conn>) -> ReadHalf {
        ReadHalf { conn, ended: false }
    }

    pub(crate) fn conn(&self) -> Arc<Conn> {
        Arc::clone(&self.conn)
    }
}

impl Drop for ReadHalf {
    fn drop(&mut self) {
        if !self.ended {
            self.conn.reader_left.store(true, Ordering::Relaxed);
        }
    }
}

/// The write half of a connection.
#[derive(Debug)]
pub(crate) struct WriteHalf {
    conn: Arc<Conn>,
    /// Its write side was shut down: its going is no abort.
    pub(crate) finished: bool,
}

impl WriteHalf {
    pub(crate) fn new(conn: Arc<Conn>) -> WriteHalf {
        WriteHalf {
            conn,
            finished: false,
        }
    }

    pub(crate) fn conn(&self) -> Arc<Conn> {
        Arc::clone(&self.conn)
    }
}

impl Drop for WriteHalf {
    fn drop(&mut self) {
        if !self.finished {
            self.conn.abort();
        }
    }
}

/// A listening socket; dropped, it closes, and the host resets the
/// connections still in its backlog.
#[derive(Debug)]
pub(crate) struct Listener {
    /// Dropped first: unwatched before the socket closes.
    level: Level,
    socket: Socket,
    /// The port it is bound to, read once after it listens (AR-71).
    port: u16,
}

impl Listener {
    /// Binds (`SO_REUSEADDR`) and listens on the first of `addrs` that
    /// binds, moving on only when the family or the address is not
    /// available here (AR-41); else the last error. The port bound is
    /// read back, the host's pick for port 0; failing that fails the bind.
    pub(crate) fn bind(poller: &mut Poller, addrs: &[SocketAddr]) -> io::Result<Listener> {
        use std::os::fd::AsRawFd as _;
        let mut last = io::Error::from_raw_os_error(errno::EADDRNOTAVAIL);
        for a in addrs {
            let made = Socket::new(Domain::for_address(*a), Type::STREAM, None).and_then(|s| {
                s.set_reuse_address(true)?;
                s.set_nonblocking(true)?;
                s.bind(&SockAddr::from(*a))?;
                s.listen(128)?;
                Ok(s)
            });
            match made {
                Ok(socket) => {
                    let port = socket
                        .local_addr()?
                        .as_socket()
                        .map(|a| a.port())
                        .ok_or_else(|| io::Error::other("not an internet socket"))?;
                    let level = poller.watch_level(socket.as_raw_fd())?;
                    return Ok(Listener {
                        level,
                        socket,
                        port,
                    });
                }
                Err(e)
                    if matches!(
                        e.raw_os_error(),
                        Some(errno::EADDRNOTAVAIL | errno::EAFNOSUPPORT)
                    ) =>
                {
                    last = e;
                }
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    pub(crate) fn level(&self) -> &Level {
        &self.level
    }

    /// The port it is bound to.
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// A connection waiting in the backlog, or `WouldBlock`. A client
    /// gone before it was accepted is skipped.
    pub(crate) fn accept(&self) -> io::Result<Socket> {
        loop {
            match self.socket.accept() {
                Ok((s, _)) => return Ok(s),
                Err(e) if e.raw_os_error().is_some_and(skipped) => {}
                Err(e) => return Err(e),
            }
        }
    }
}

/// Whether `accept` skips error `e`: a client gone before it was
/// accepted. Linux also passes on the new connection's pending network
/// errors, which accept(2) says to treat as `EAGAIN`.
fn skipped(e: i32) -> bool {
    matches!(e, errno::ECONNABORTED | errno::EINTR | errno::EPROTO) || network_pending(e)
}

/// Whether `e` is a new connection's pending network error, which Linux
/// `accept` passes on.
#[cfg(not(target_os = "macos"))]
fn network_pending(e: i32) -> bool {
    use errno::*;
    matches!(
        e,
        ENETDOWN | ENOPROTOOPT | EHOSTDOWN | ENONET | EHOSTUNREACH | EOPNOTSUPP | ENETUNREACH
    )
}

#[cfg(target_os = "macos")]
fn network_pending(_: i32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_skips_a_client_gone_and_nothing_else() {
        assert!(skipped(errno::ECONNABORTED));
        assert!(skipped(errno::EINTR));
        assert!(skipped(errno::EPROTO));
        assert!(!skipped(errno::ECONNREFUSED));
        #[cfg(not(target_os = "macos"))]
        for e in [
            errno::ENETDOWN,
            errno::ENOPROTOOPT,
            errno::EHOSTDOWN,
            errno::ENONET,
            errno::EHOSTUNREACH,
            errno::EOPNOTSUPP,
            errno::ENETUNREACH,
        ] {
            assert!(skipped(e), "Linux passes on pending error {e}");
        }
    }

    #[test]
    fn the_error_map_gives_fixed_words() {
        let f = |n| fault(&io::Error::from_raw_os_error(n));
        assert_eq!(f(errno::ECONNREFUSED), Fault::Refused);
        assert_eq!(f(errno::EHOSTUNREACH), Fault::Unreachable);
        assert_eq!(f(errno::ETIMEDOUT), Fault::Unreachable);
        assert_eq!(f(errno::EPIPE), Fault::Reset);
        assert_eq!(f(errno::ENOTCONN), Fault::Reset);
        assert_eq!(f(errno::EPERM), Fault::Failed("permission denied".into()));
        assert_eq!(
            f(errno::EADDRNOTAVAIL),
            Fault::Failed("address not available".into())
        );
        assert_eq!(f(9999), Fault::Failed("os error 9999".into()));
        assert!(in_use(&io::Error::from_raw_os_error(errno::EADDRINUSE)));
    }

    #[test]
    fn a_failed_lookup_is_unreachable_unless_it_carries_an_error_number() {
        let not_found = io::Error::other("failed to lookup address information");
        assert_eq!(lookup_fault(&not_found), Fault::Unreachable);
        let system = io::Error::from_raw_os_error(errno::EACCES);
        assert_eq!(
            lookup_fault(&system),
            Fault::Failed("permission denied".into())
        );
    }

    #[test]
    fn address_literals_parse_and_brackets_strip() {
        assert_eq!(
            literal("127.0.0.1", 8),
            Some(SocketAddr::from(([127, 0, 0, 1], 8)))
        );
        assert_eq!(
            literal("[::1]", 9),
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 9))
        );
        assert_eq!(literal("::1", 9), None);
        assert_eq!(literal("localhost", 9), None);
    }
}
