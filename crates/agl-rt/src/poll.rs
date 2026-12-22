//! The host poller of a compiled program's real `Io` (design 844;
//! `agl-interp` `host/poll.rs`): kqueue on macOS, epoll on Linux, and a
//! wake pipe that a helper thread writes one word to when its job is
//! done. libc and the kernel's calls are declared here (BK-2).
//!
//! A descriptor registers edge-triggered (`EV_CLEAR`, `EPOLLET`), for
//! reading or writing, as mio registers it for `agl run`; several may
//! share a token (a child's three pipes, design 847). A
//! [`Poller::rearm`] before every park is the level check, and readiness
//! is a one-shot token that [`Poller::take_ready`] consumes for the one
//! `read` that follows. The wake pipe is the poller's own: level-triggered,
//! non-blocking, drained at each wait.
//!
//! A socket's watch is *level* instead (design 848): its owner registers
//! it again, for the directions some task is parked on, before every
//! park ([`Level::arm`]); the readiness a wait reports, per direction,
//! wakes every task parked on that direction and lasts until one parks
//! there again ([`Poller::park_level`]).
//!
//! A helper thread runs its job on what the job's record moved in, then
//! writes the record's address to the wake pipe: one word, under
//! `PIPE_BUF`, so the write is atomic. It never touches the scheduler, a
//! task, a scope or a counted object, and takes no lock; libc `malloc` is
//! thread-safe. The worker alone turns a result into an AGL value.

use crate::grow::Grow;
use core::ptr::{null, null_mut};
use core::sync::atomic::{AtomicPtr, Ordering};

// reason: `*mut u8` for `void *` is the same ABI, and matches `lib.rs`'s
// declarations of these symbols; the lint fires in the unit tests, where
// `std` declares them too.
#[allow(suspicious_runtime_symbol_definitions)]
unsafe extern "C" {
    fn pipe(fds: *mut i32) -> i32;
    fn read(fd: i32, buf: *mut u8, n: usize) -> isize;
    fn write(fd: i32, buf: *const u8, n: usize) -> isize;
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    #[cfg_attr(
        all(target_os = "macos", target_arch = "x86_64"),
        link_name = "fstat$INODE64"
    )]
    fn fstat(fd: i32, st: *mut u8) -> i32;
    fn malloc(n: usize) -> *mut u8;
    fn realloc(p: *mut u8, n: usize) -> *mut u8;
    fn free(p: *mut u8);
    fn pthread_create(
        thread: *mut usize,
        attr: *const u8,
        start: extern "C" fn(*mut u8) -> *mut u8,
        arg: *mut u8,
    ) -> i32;
    fn pthread_detach(thread: usize) -> i32;
    #[cfg(target_os = "macos")]
    fn __error() -> *mut i32;
    #[cfg(not(target_os = "macos"))]
    fn __errno_location() -> *mut i32;
}

const EINTR: i32 = 4;
const EMFILE: i32 = 24;
const F_GETFL: i32 = 3;
const F_SETFL: i32 = 4;
// The same on macOS and Linux.
const F_GETFD: i32 = 1;
const F_SETFD: i32 = 2;
const FD_CLOEXEC: i32 = 1;
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x4;
#[cfg(not(target_os = "macos"))]
const O_NONBLOCK: i32 = 0x800;

/// The calling thread's `errno` location.
fn errno_at() -> *mut i32 {
    // SAFETY: libc's thread-local `errno` location.
    unsafe {
        #[cfg(target_os = "macos")]
        let p = __error();
        #[cfg(not(target_os = "macos"))]
        let p = __errno_location();
        p
    }
}

/// The calling thread's `errno`.
pub(crate) fn errno() -> i32 {
    // SAFETY: libc's thread-local `errno` location.
    unsafe { *errno_at() }
}

#[cfg(target_os = "macos")]
mod os {
    use core::ptr::null;

    /// `struct timespec` on 64-bit macOS.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }

    /// `struct kevent` from macOS `<sys/event.h>`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct Event {
        pub(super) ident: usize,
        pub(super) filter: i16,
        pub(super) flags: u16,
        pub(super) fflags: u32,
        pub(super) data: isize,
        pub(super) udata: usize,
    }

    pub(super) const EMPTY: Event = Event {
        ident: 0,
        filter: 0,
        flags: 0,
        fflags: 0,
        data: 0,
        udata: 0,
    };

    const EVFILT_READ: i16 = -1;
    const EV_ADD: u16 = 0x1;
    const EV_CLEAR: u16 = 0x20;
    const EV_RECEIPT: u16 = 0x40;
    const EV_ERROR: u16 = 0x4000;

    unsafe extern "C" {
        fn kqueue() -> i32;
        fn kevent(
            kq: i32,
            changes: *const Event,
            n: i32,
            events: *mut Event,
            m: i32,
            timeout: *const Timespec,
        ) -> i32;
    }

    pub(super) fn create() -> i32 {
        // SAFETY: libc `kqueue`.
        unsafe { kqueue() }
    }

    /// Registers `fd` for reading (for writing when `write`) under
    /// `token`, or registers it again (`EV_ADD` on a registered one):
    /// whether the kernel accepted it. `EV_RECEIPT` returns the change's
    /// own result, so a refusal shows here and not as a later event.
    pub(super) fn register(q: i32, fd: i32, token: usize, edge: bool, again: bool) -> bool {
        register_as(q, fd, token, edge, again, false)
    }

    pub(super) fn register_as(
        q: i32,
        fd: i32,
        token: usize,
        edge: bool,
        _again: bool,
        write: bool,
    ) -> bool {
        let flags = EV_ADD | EV_RECEIPT | if edge { EV_CLEAR } else { 0 };
        change(q, fd, token, write, flags)
    }

    /// Stops watching `fd` for reading (writing when `write`).
    pub(super) fn unregister_dir(q: i32, fd: i32, write: bool) -> bool {
        change(q, fd, 0, write, EV_DELETE | EV_RECEIPT)
    }

    /// One change to `fd`'s read or write filter: whether it took.
    fn change(q: i32, fd: i32, token: usize, write: bool, flags: u16) -> bool {
        let change = Event {
            ident: fd as usize,
            filter: if write { EVFILT_WRITE } else { EVFILT_READ },
            flags,
            fflags: 0,
            data: 0,
            udata: token,
        };
        let mut got = EMPTY;
        let now = Timespec { sec: 0, nsec: 0 };
        // SAFETY: one change in and room for its receipt.
        let n = unsafe { kevent(q, &change, 1, &mut got, 1, &now) };
        n == 1 && !refused(&got, 0)
    }

    /// Whether a change's `EV_RECEIPT` reports an error other than
    /// `allowed`; if so, the error is also written to `errno`.
    /// `EV_RECEIPT` puts it in `data`, not `errno`, so a caller that reads
    /// `errno` after a refusal would otherwise read a stale one.
    fn refused(e: &Event, allowed: isize) -> bool {
        if e.flags & EV_ERROR == 0 || e.data == 0 || e.data == allowed {
            return false;
        }
        // SAFETY: libc's thread-local `errno` location.
        unsafe { *super::errno_at() = i32::try_from(e.data).unwrap_or(i32::MAX) };
        true
    }

    /// Up to `evs.len()` events, waiting at most `timeout` nanoseconds
    /// (`None`: no bound): how many, or -1.
    pub(super) fn wait(q: i32, evs: &mut [Event], timeout: Option<i64>) -> i32 {
        let ts = timeout.map(|ns| Timespec {
            sec: ns / 1_000_000_000,
            nsec: ns % 1_000_000_000,
        });
        let tp = ts.as_ref().map_or(null(), |t| t as *const Timespec);
        let m = i32::try_from(evs.len()).unwrap_or(i32::MAX);
        // SAFETY: room for `m` events.
        unsafe { kevent(q, null(), 0, evs.as_mut_ptr(), m, tp) }
    }

    pub(super) fn token(e: &Event) -> usize {
        e.udata
    }

    /// Where `st_mode` sits in `struct stat` (64-bit inodes), a `u16`.
    pub(super) const MODE_AT: usize = 4;
    pub(super) const MODE_WIDE: bool = false;

    const EVFILT_WRITE: i16 = -2;
    const EV_DELETE: u16 = 0x2;
    const EV_EOF: u16 = 0x8000;
    const ENOENT: isize = 2;

    /// Registers socket `fd` under `token`, edge-triggered, for reading
    /// when `read` and writing when `write`, deleting the filter of a
    /// direction left out: whether the kernel accepted each change. A
    /// filter not there to delete is no failure.
    pub(super) fn register_level(
        q: i32,
        fd: i32,
        token: usize,
        (read, write): (bool, bool),
        _again: bool,
    ) -> bool {
        let change = |filter, on: bool| Event {
            ident: fd as usize,
            filter,
            flags: EV_RECEIPT | if on { EV_ADD | EV_CLEAR } else { EV_DELETE },
            fflags: 0,
            data: 0,
            udata: token,
        };
        let changes = [change(EVFILT_READ, read), change(EVFILT_WRITE, write)];
        let mut got = [EMPTY; 2];
        let now = Timespec { sec: 0, nsec: 0 };
        // SAFETY: two changes in and room for their receipts.
        let n = unsafe { kevent(q, changes.as_ptr(), 2, got.as_mut_ptr(), 2, &now) };
        // A delete of a filter never added gives `ENOENT`, which is fine.
        n == 2 && !got.iter().any(|e| refused(e, ENOENT))
    }

    /// Deletes both of socket `fd`'s filters.
    pub(super) fn unregister(q: i32, fd: i32) {
        register_level(q, fd, 0, (false, false), true);
    }

    /// The directions ([`super::Dir::bit`]) event `e` reports: an error
    /// wakes both.
    pub(super) fn dirs(e: &Event) -> u8 {
        if e.flags & EV_ERROR != 0 || (e.flags & EV_EOF != 0 && e.fflags != 0) {
            return 3;
        }
        match e.filter {
            EVFILT_READ => 1,
            EVFILT_WRITE => 2,
            _ => 0,
        }
    }
}

#[cfg(target_os = "linux")]
mod os {
    /// `struct epoll_event`: packed on x86_64, as `<sys/epoll.h>` has it.
    #[cfg_attr(target_arch = "x86_64", repr(C, packed))]
    #[cfg_attr(not(target_arch = "x86_64"), repr(C))]
    #[derive(Clone, Copy)]
    pub(super) struct Event {
        pub(super) events: u32,
        pub(super) data: u64,
    }

    pub(super) const EMPTY: Event = Event { events: 0, data: 0 };

    const EPOLLIN: u32 = 0x1;
    const EPOLLET: u32 = 1 << 31;
    const EPOLL_CTL_ADD: i32 = 1;
    const EPOLL_CTL_MOD: i32 = 3;
    const EPOLL_CLOEXEC: i32 = 0x80000;

    unsafe extern "C" {
        fn epoll_create1(flags: i32) -> i32;
        fn epoll_ctl(epfd: i32, op: i32, fd: i32, ev: *mut Event) -> i32;
        fn epoll_wait(epfd: i32, evs: *mut Event, max: i32, timeout: i32) -> i32;
    }

    pub(super) fn create() -> i32 {
        // SAFETY: libc `epoll_create1`.
        unsafe { epoll_create1(EPOLL_CLOEXEC) }
    }

    /// Registers `fd` for reading under `token`, or registers it `again`
    /// (`EPOLL_CTL_MOD`): whether the kernel accepted it. epoll refuses a
    /// regular file and `/dev/null` with `EPERM`.
    pub(super) fn register(q: i32, fd: i32, token: usize, edge: bool, again: bool) -> bool {
        register_as(q, fd, token, edge, again, false)
    }

    /// As [`register`], for writing when `write`.
    pub(super) fn register_as(
        q: i32,
        fd: i32,
        token: usize,
        edge: bool,
        again: bool,
        write: bool,
    ) -> bool {
        let mut ev = Event {
            events: if write { EPOLLOUT } else { EPOLLIN } | if edge { EPOLLET } else { 0 },
            data: token as u64,
        };
        let op = if again { EPOLL_CTL_MOD } else { EPOLL_CTL_ADD };
        // SAFETY: `ev` is a live event.
        unsafe { epoll_ctl(q, op, fd, &mut ev) == 0 }
    }

    /// Stops watching `fd`.
    pub(super) fn unregister_dir(q: i32, fd: i32, _write: bool) -> bool {
        let mut ev = EMPTY;
        // SAFETY: `ev` is a live event (old kernels want one for DEL).
        unsafe { epoll_ctl(q, EPOLL_CTL_DEL, fd, &mut ev) == 0 }
    }

    /// Up to `evs.len()` events, waiting at most `timeout` nanoseconds,
    /// rounded up to whole milliseconds (`None`: no bound): how many, or
    /// -1.
    pub(super) fn wait(q: i32, evs: &mut [Event], timeout: Option<i64>) -> i32 {
        let ms = timeout.map_or(-1, |ns| {
            i32::try_from(ns.saturating_add(999_999) / 1_000_000).unwrap_or(i32::MAX)
        });
        let m = i32::try_from(evs.len()).unwrap_or(i32::MAX);
        // SAFETY: room for `m` events.
        unsafe { epoll_wait(q, evs.as_mut_ptr(), m, ms) }
    }

    pub(super) fn token(e: &Event) -> usize {
        let d = e.data;
        d as usize
    }

    /// Where `st_mode` sits in `struct stat`, a `u32`.
    #[cfg(target_arch = "x86_64")]
    pub(super) const MODE_AT: usize = 24;
    #[cfg(not(target_arch = "x86_64"))]
    pub(super) const MODE_AT: usize = 16;
    pub(super) const MODE_WIDE: bool = true;

    const EPOLLOUT: u32 = 0x4;
    const EPOLLERR: u32 = 0x8;
    const EPOLLHUP: u32 = 0x10;
    const EPOLLRDHUP: u32 = 0x2000;
    const EPOLL_CTL_DEL: i32 = 2;

    /// Registers socket `fd` under `token`, edge-triggered, for reading
    /// when `read` and writing when `write`: added the first time,
    /// modified after (`again`). Whether the kernel accepted it.
    pub(super) fn register_level(
        q: i32,
        fd: i32,
        token: usize,
        (read, write): (bool, bool),
        again: bool,
    ) -> bool {
        let mut ev = Event {
            events: EPOLLET
                | if read { EPOLLIN | EPOLLRDHUP } else { 0 }
                | if write { EPOLLOUT } else { 0 },
            data: token as u64,
        };
        let op = if again { EPOLL_CTL_MOD } else { EPOLL_CTL_ADD };
        // SAFETY: `ev` is a live event.
        unsafe { epoll_ctl(q, op, fd, &mut ev) == 0 }
    }

    /// Takes socket `fd` out of the set.
    pub(super) fn unregister(q: i32, fd: i32) {
        let mut ev = EMPTY;
        // SAFETY: `ev` is a live event, which old kernels want.
        unsafe { epoll_ctl(q, EPOLL_CTL_DEL, fd, &mut ev) };
    }

    /// The directions ([`super::Dir::bit`]) event `e` reports: an error
    /// or a hang-up wakes both.
    pub(super) fn dirs(e: &Event) -> u8 {
        let ev = e.events;
        let mut bits = 0;
        if ev & (EPOLLIN | EPOLLRDHUP | EPOLLHUP | EPOLLERR) != 0 {
            bits |= 1;
        }
        if ev & (EPOLLOUT | EPOLLHUP | EPOLLERR) != 0 {
            bits |= 2;
        }
        bits
    }
}

/// What a task parked on the host waits for (`agl-interp`
/// `sched::HostWait`): a watched descriptor's token, or a job.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HostWait {
    Fd(u32),
    Job(u64),
    /// A socket's level watch, in one direction (design 848).
    Sock(u32, Dir),
}

/// A direction of a socket's level watch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Dir {
    Read,
    Write,
}

impl Dir {
    fn bit(self) -> u8 {
        match self {
            Dir::Read => 1,
            Dir::Write => 2,
        }
    }
}

/// The wake pipe's token, which no watch gets.
const WAKE: usize = usize::MAX;

/// Set in a level watch's token, above every one-shot watch's.
const LEVEL: usize = 1 << 32;

/// A job that finished: its id and its record, holding its result.
#[derive(Clone, Copy)]
struct Finished {
    id: u64,
    arg: *mut u8,
}

/// A job given up while it ran, and the drop its record gets.
#[derive(Clone, Copy)]
struct Abandoned {
    id: u64,
    drop: extern "C" fn(*mut u8),
}

/// The record a helper thread gets: what it runs, on what, and where it
/// says it is done.
#[repr(C)]
struct Job {
    id: u64,
    wake: i32,
    run: extern "C" fn(*mut u8),
    arg: *mut u8,
}

/// A watched descriptor: its token, and whether it is watched for
/// writing rather than reading.
#[derive(Clone, Copy)]
struct Reg {
    token: u32,
    fd: i32,
    write: bool,
}

pub(crate) struct Poller {
    q: i32,
    wake_r: i32,
    wake_w: i32,
    /// Each watched descriptor; several may share a token.
    fds: Grow<Reg>,
    /// The tokens given so far: the next one.
    tokens: u32,
    /// The tokens reported ready and not yet taken.
    ready: Grow<u32>,
    done: Grow<Finished>,
    /// Jobs given up while they ran, each with the drop its record gets
    /// when it arrives.
    abandoned: Grow<Abandoned>,
    next_job: u64,
    /// Each level watch's readiness, by watch: the directions
    /// ([`Dir::bit`]) a wait reported since a task last parked there.
    levels: Grow<u8>,
    /// A wait failed: every host waiter wakes, and its call stops the run.
    pub(crate) broken: bool,
}

impl Poller {
    /// A poller and its wake pipe; `None` when the kernel gives neither.
    pub(crate) fn new() -> Option<Poller> {
        let q = os::create();
        let mut fds = [-1i32; 2];
        // SAFETY: room for two descriptors.
        if q < 0 || unsafe { pipe(fds.as_mut_ptr()) } != 0 {
            return None;
        }
        let [wake_r, wake_w] = fds;
        // SAFETY: libc `fcntl` on the pipe just made.
        let ok = unsafe {
            let fl = fcntl(wake_r, F_GETFL);
            fl >= 0 && fcntl(wake_r, F_SETFL, fl | O_NONBLOCK) == 0
        };
        // None of the three passes to a program the run starts, as mio
        // has it in the interpreter.
        let ok = ok && [q, wake_r, wake_w].iter().all(|fd| cloexec(*fd));
        if !ok || !os::register(q, wake_r, WAKE, false, false) {
            return None;
        }
        Some(Poller {
            q,
            wake_r,
            wake_w,
            fds: Grow::new(),
            tokens: 0,
            ready: Grow::new(),
            done: Grow::new(),
            abandoned: Grow::new(),
            next_job: 0,
            levels: Grow::new(),
            broken: false,
        })
    }

    /// Registers socket `fd` as a level watch (design 848), readable for
    /// now: the watch its owner arms ([`Level::arm`]) before every park
    /// and unwatches ([`Level::unwatch`]) before it closes the socket.
    /// The error number when the kernel refuses it. Each watch keeps one
    /// byte of readiness for the run's life.
    pub(crate) fn watch_level(&mut self, fd: i32) -> Result<Level, i32> {
        let Ok(w) = u32::try_from(self.levels.len()) else {
            return Err(EMFILE);
        };
        if !os::register_level(self.q, fd, LEVEL | w as usize, (true, false), false) {
            return Err(errno());
        }
        self.levels.push(0);
        Ok(Level {
            w,
            fd,
            parked: [0, 0],
            gone: false,
        })
    }

    /// Whether a wait reported level watch `w` ready in direction `d`
    /// since a task last parked on it there.
    pub(crate) fn level_ready(&self, w: u32, d: Dir) -> bool {
        self.levels
            .as_slice()
            .get(w as usize)
            .is_some_and(|b| b & d.bit() != 0)
    }

    /// Forgets that `w` was ready in direction `d`: a task parks there
    /// again, after a try that would block, and the [`Level::arm`] that
    /// follows has the kernel report it again if it is ready now.
    pub(crate) fn park_level(&mut self, w: u32, d: Dir) {
        if let Some(b) = self.levels.as_mut_slice().get_mut(w as usize) {
            *b &= !d.bit();
        }
    }

    /// Records that a wait reported level watch `w` ready in `bits`.
    fn level_seen(&mut self, w: u32, bits: u8) {
        if let Some(b) = self.levels.as_mut_slice().get_mut(w as usize) {
            *b |= bits;
        }
    }

    /// Registers `fd` for reading, edge-triggered: its token, or `None`
    /// when the kernel refuses it.
    pub(crate) fn watch(&mut self, fd: i32) -> Option<u32> {
        let token = self.tokens;
        if !os::register(self.q, fd, token as usize, true, false) {
            return None;
        }
        self.tokens = token.checked_add(1)?;
        self.fds.push(Reg {
            token,
            fd,
            write: false,
        });
        Some(token)
    }

    /// Registers `fd` under token `w` too, for writing when `write`:
    /// readiness of any of `w`'s descriptors gives `w`'s token. Whether
    /// the kernel accepted it.
    pub(crate) fn watch_also(&mut self, w: u32, fd: i32, write: bool) -> bool {
        if w >= self.tokens || !os::register_as(self.q, fd, w as usize, true, false, write) {
            return false;
        }
        self.fds.push(Reg {
            token: w,
            fd,
            write,
        });
        true
    }

    /// Stops watching `fd`, before it is closed; its token stays ready
    /// if it was.
    pub(crate) fn unwatch(&mut self, fd: i32) {
        let Some(at) = self.fds.as_slice().iter().position(|r| r.fd == fd) else {
            return;
        };
        let write = self.fds.as_slice().get(at).is_some_and(|r| r.write);
        // A registration the kernel no longer has goes with the close.
        let _ = os::unregister_dir(self.q, fd, write);
        remove(&mut self.fds, at);
    }

    /// Registers `w`'s descriptors again, so the next wait reports each
    /// if it is ready now: the level check before every park. False when
    /// `w` has none or the kernel refuses one.
    pub(crate) fn rearm(&mut self, w: u32) -> bool {
        let mut any = false;
        for r in self.fds.as_slice().iter().filter(|r| r.token == w) {
            if !os::register_as(self.q, r.fd, w as usize, true, true, r.write) {
                return false;
            }
            any = true;
        }
        any
    }

    /// Runs `run(arg)` on a new detached helper thread; the wait after it
    /// returns sees the job finished, and [`Poller::take`] gives `arg`
    /// back. `None` when no thread can be made.
    pub(crate) fn submit(&mut self, run: extern "C" fn(*mut u8), arg: *mut u8) -> Option<u64> {
        let id = self.next_job;
        // SAFETY: libc `malloc`; the record is written before the thread
        // starts and is the thread's alone until it hands it back.
        let job = unsafe { malloc(core::mem::size_of::<Job>()) }.cast::<Job>();
        if job.is_null() {
            return None;
        }
        // SAFETY: a fresh block the size of a `Job`.
        unsafe {
            job.write(Job {
                id,
                wake: self.wake_w,
                run,
                arg,
            });
        }
        let mut thread = 0usize;
        // SAFETY: libc `pthread_create` with default attributes.
        if unsafe { pthread_create(&mut thread, null(), helper, job.cast()) } != 0 {
            // SAFETY: no thread got the record.
            unsafe { free(job.cast()) };
            return None;
        }
        // SAFETY: the thread just made.
        unsafe { pthread_detach(thread) };
        self.next_job += 1;
        Some(id)
    }

    /// Blocks until a watched descriptor is ready, a job finishes, or
    /// `timeout` nanoseconds pass (`None`: no bound; `Some(0)` only
    /// looks), then takes every event the host has queued: a full batch
    /// is followed by another look without waiting, so one call sees all
    /// that is ready, however many (AR-82). False when a wait failed.
    pub(crate) fn wait(&mut self, timeout: Option<i64>) -> bool {
        let mut evs = [os::EMPTY; 16];
        let mut timeout = timeout.map(|t| t.max(0));
        loop {
            let n = os::wait(self.q, &mut evs, timeout);
            if n < 0 {
                return errno() == EINTR;
            }
            let n = usize::try_from(n).unwrap_or(0);
            self.record(evs.get(..n).unwrap_or(&evs));
            if n < evs.len() {
                return true;
            }
            timeout = Some(0);
        }
    }

    /// Records what each of `evs` reports.
    fn record(&mut self, evs: &[os::Event]) {
        for e in evs {
            let t = os::token(e);
            if t == WAKE {
                self.drain();
            } else if t & LEVEL != 0 {
                if let Ok(w) = u32::try_from(t & !LEVEL) {
                    self.level_seen(w, os::dirs(e));
                }
            } else if let Ok(t) = u32::try_from(t)
                && t < self.tokens
                && !self.ready(t)
            {
                self.ready.push(t);
            }
        }
    }

    /// Takes every finished job's record off the wake pipe.
    fn drain(&mut self) {
        let mut words = [0usize; 16];
        loop {
            // SAFETY: room for `words`; the read end does not block.
            let got = unsafe {
                read(
                    self.wake_r,
                    words.as_mut_ptr().cast(),
                    core::mem::size_of_val(&words),
                )
            };
            let Ok(got) = usize::try_from(got) else {
                return;
            };
            if got == 0 {
                return;
            }
            for w in words.iter().take(got / core::mem::size_of::<usize>()) {
                let job = *w as *mut Job;
                // SAFETY: a record `submit` made, handed back by its
                // thread, which no longer touches it.
                let (id, arg) = unsafe { ((*job).id, (*job).arg) };
                // SAFETY: as above.
                unsafe { free(job.cast()) };
                let gone = self.abandoned.as_slice().iter().position(|a| a.id == id);
                match gone.and_then(|at| self.abandoned.as_slice().get(at).map(|a| (at, a.drop))) {
                    Some((at, drop)) => {
                        remove(&mut self.abandoned, at);
                        drop(arg);
                    }
                    None => self.done.push(Finished { id, arg }),
                }
            }
        }
    }

    /// Gives up job `j`: `drop` runs on its record, now if it finished,
    /// else when it arrives, releasing what the job holds (design 846).
    pub(crate) fn abandon(&mut self, j: u64, drop: extern "C" fn(*mut u8)) {
        match self.take(j) {
            Some(arg) => drop(arg),
            None => self.abandoned.push(Abandoned { id: j, drop }),
        }
    }

    /// Whether `w` was reported ready and its token not yet taken.
    pub(crate) fn ready(&self, w: u32) -> bool {
        self.ready.as_slice().contains(&w)
    }

    /// Takes `w`'s readiness token: true when there was one, and the one
    /// `read` it allows cannot block.
    pub(crate) fn take_ready(&mut self, w: u32) -> bool {
        let Some(at) = self.ready.as_slice().iter().position(|t| *t == w) else {
            return false;
        };
        remove(&mut self.ready, at);
        true
    }

    /// Whether job `j` finished and is not yet taken.
    pub(crate) fn finished(&self, j: u64) -> bool {
        self.done.as_slice().iter().any(|f| f.id == j)
    }

    /// Job `j`'s record once it finished, holding its result.
    pub(crate) fn take(&mut self, j: u64) -> Option<*mut u8> {
        let at = self.done.as_slice().iter().position(|f| f.id == j)?;
        let arg = self.done.as_slice().get(at).map(|f| f.arg);
        remove(&mut self.done, at);
        arg
    }

    /// Whether host wait `h` can go on: the poller reported it, or broke.
    pub(crate) fn host_ready(&self, h: HostWait) -> bool {
        self.broken
            || match h {
                HostWait::Fd(w) => self.ready(w),
                HostWait::Job(j) => self.finished(j),
                HostWait::Sock(w, d) => self.level_ready(w, d),
            }
    }
}

/// A socket's level watch (design 848), which its owner keeps beside
/// the socket: how many tasks are parked on each direction, so an arm
/// registers only the directions some task waits on, and a writable
/// socket never wakes a parked reader in a loop.
pub(crate) struct Level {
    pub(crate) w: u32,
    fd: i32,
    /// Tasks parked to read and to write.
    parked: [u32; 2],
    gone: bool,
}

impl Level {
    fn count(&mut self, d: Dir) -> &mut u32 {
        let [r, w] = &mut self.parked;
        match d {
            Dir::Read => r,
            Dir::Write => w,
        }
    }

    /// Parks a task on direction `d`: registers the watch again for the
    /// directions some task is parked on, `d` among them, so the next
    /// wait reports each that is ready now. False when the kernel
    /// refused; [`Level::unpark`] undoes the count either way.
    pub(crate) fn arm(&mut self, p: &mut Poller, d: Dir) -> bool {
        *self.count(d) += 1;
        let [r, w] = self.parked;
        let token = LEVEL | self.w as usize;
        os::register_level(p.q, self.fd, token, (r > 0, w > 0), true)
    }

    /// The task parked on `d` woke.
    pub(crate) fn unpark(&mut self, d: Dir) {
        let c = self.count(d);
        *c = c.saturating_sub(1);
    }

    /// Unwatches the socket, before its owner closes it; once. What a
    /// wait reported for it is forgotten.
    pub(crate) fn unwatch(&mut self, p: &mut Poller) {
        if core::mem::replace(&mut self.gone, true) {
            return;
        }
        os::unregister(p.q, self.fd);
        p.park_level(self.w, Dir::Read);
        p.park_level(self.w, Dir::Write);
    }

    /// Unwatches the socket of a connection aborted under the tasks
    /// parked on it, and marks both directions ready, so each wakes and
    /// its call sees the abort.
    pub(crate) fn abort(&mut self, p: &mut Poller) {
        self.unwatch(p);
        p.level_seen(self.w, Dir::Read.bit() | Dir::Write.bit());
    }
}

/// Takes item `at` out of `g`, the last item moving into its place.
fn remove<T: Copy>(g: &mut Grow<T>, at: usize) {
    let last = g.len().saturating_sub(1);
    g.as_mut_slice().swap(at, last);
    g.truncate(last);
}

/// A helper thread: runs its job, then hands the record back through the
/// wake pipe.
extern "C" fn helper(p: *mut u8) -> *mut u8 {
    let job = p.cast::<Job>();
    let word = p as usize;
    // SAFETY: the record `submit` made, this thread's alone until the
    // write hands it back.
    unsafe {
        ((*job).run)((*job).arg);
        let wake = (*job).wake;
        while write(
            wake,
            (&raw const word).cast(),
            core::mem::size_of::<usize>(),
        ) < 0
            && errno() == EINTR
        {}
    }
    null_mut()
}

/// Whether descriptor `fd` is a FIFO, a socket or a character device,
/// which a poller may watch (design 844); false when `fstat` fails.
pub(crate) fn pollable(fd: i32) -> bool {
    const S_IFMT: u32 = 0o170_000;
    const S_IFIFO: u32 = 0o010_000;
    const S_IFCHR: u32 = 0o020_000;
    const S_IFSOCK: u32 = 0o140_000;
    // Larger than `struct stat` on each platform, and aligned for it.
    let mut st = [0u64; 32];
    // SAFETY: room for a `struct stat`.
    if unsafe { fstat(fd, st.as_mut_ptr().cast()) } != 0 {
        return false;
    }
    // SAFETY: `MODE_AT` plus the field's width is inside `st`.
    let mode = unsafe {
        let p = st.as_ptr().cast::<u8>().add(os::MODE_AT);
        if os::MODE_WIDE {
            p.cast::<u32>().read_unaligned()
        } else {
            u32::from(p.cast::<u16>().read_unaligned())
        }
    };
    matches!(mode & S_IFMT, S_IFIFO | S_IFCHR | S_IFSOCK)
}

/// One `read(2)` of up to `n` bytes into `buf`: how many, 0 at the end,
/// negative on an error.
pub(crate) fn read_fd(fd: i32, buf: *mut u8, n: usize) -> isize {
    // SAFETY: the caller's `buf` holds `n` bytes.
    unsafe { read(fd, buf, n) }
}

/// Whether descriptor `fd` is open: `fcntl(F_GETFD)` fails with `EBADF`
/// on one that is not.
pub(crate) fn is_open(fd: i32) -> bool {
    // SAFETY: libc `fcntl`; a bad `fd` only fails.
    unsafe { fcntl(fd, F_GETFD) >= 0 }
}

/// Sets `FD_CLOEXEC` on `fd`: whether it took.
pub(crate) fn cloexec(fd: i32) -> bool {
    // SAFETY: libc `fcntl`; a bad `fd` only fails.
    unsafe {
        let fl = fcntl(fd, F_GETFD);
        fl >= 0 && fcntl(fd, F_SETFD, fl | FD_CLOEXEC) == 0
    }
}

/// Whether the last call failed with `EINTR`.
pub(crate) fn interrupted() -> bool {
    errno() == EINTR
}

/// Whether the last call failed with `EINTR` or `EAGAIN` (`EWOULDBLOCK`
/// is the same value on both platforms): a read worth trying again after
/// the next readiness, not an end. Only for a polled descriptor; a helper
/// thread retrying on `EAGAIN` would spin.
pub(crate) fn try_again() -> bool {
    matches!(errno(), EINTR | crate::os::EAGAIN)
}

/// libc `malloc`, `realloc` and `free`, which a helper thread may call:
/// the runtime's own allocator counts for the worker.
pub(crate) fn raw_alloc(n: usize) -> *mut u8 {
    // SAFETY: libc `malloc`.
    unsafe { malloc(n.max(1)) }
}

pub(crate) fn raw_grow(p: *mut u8, n: usize) -> *mut u8 {
    // SAFETY: libc `realloc` of a block `raw_alloc` made.
    unsafe { realloc(p, n.max(1)) }
}

pub(crate) fn raw_free(p: *mut u8) {
    // SAFETY: libc `free` of a block `raw_alloc` made, or null.
    unsafe { free(p) }
}

static POLLER: AtomicPtr<Poller> = AtomicPtr::new(null_mut());

/// The run's poller, made on first use; `None` when it cannot be made.
/// The worker alone uses it, and no reference is held across a switch.
pub(crate) fn global<'a>() -> Option<&'a mut Poller> {
    let mut p = POLLER.load(Ordering::Relaxed);
    if p.is_null() {
        let made = Poller::new()?;
        p = raw_alloc(core::mem::size_of::<Poller>()).cast();
        if p.is_null() {
            return None;
        }
        // SAFETY: a fresh block the size of a `Poller`.
        unsafe { p.write(made) };
        POLLER.store(p, Ordering::Relaxed);
    }
    // SAFETY: see above.
    Some(unsafe { &mut *p })
}

/// The run's poller if one was made: a decision looks no further while
/// none was.
pub(crate) fn existing<'a>() -> Option<&'a mut Poller> {
    let p = POLLER.load(Ordering::Relaxed);
    // SAFETY: made by `global`, used by the worker alone.
    (!p.is_null()).then(|| unsafe { &mut *p })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::time::{Duration, Instant};

    #[cfg(target_os = "macos")]
    #[test]
    fn kevent_has_the_layout_of_sys_event_h() {
        assert_eq!(core::mem::size_of::<os::Event>(), 32);
        assert_eq!(core::mem::offset_of!(os::Event, filter), 8);
        assert_eq!(core::mem::offset_of!(os::Event, flags), 10);
        assert_eq!(core::mem::offset_of!(os::Event, fflags), 12);
        assert_eq!(core::mem::offset_of!(os::Event, data), 16);
        assert_eq!(core::mem::offset_of!(os::Event, udata), 24);
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn epoll_event_is_packed_on_x86_64() {
        assert_eq!(core::mem::size_of::<os::Event>(), 12);
        assert_eq!(core::mem::offset_of!(os::Event, data), 4);
    }

    #[cfg(all(target_os = "linux", not(target_arch = "x86_64")))]
    #[test]
    fn epoll_event_is_not_packed_off_x86_64() {
        assert_eq!(core::mem::size_of::<os::Event>(), 16);
        assert_eq!(core::mem::offset_of!(os::Event, data), 8);
    }

    #[test]
    fn the_poller_s_descriptors_close_on_exec() {
        let p = Poller::new().unwrap();
        for fd in [p.q, p.wake_r, p.wake_w] {
            // SAFETY: libc `fcntl` on a descriptor the poller holds.
            let fl = unsafe { fcntl(fd, F_GETFD) };
            assert!(fl >= 0 && fl & FD_CLOEXEC != 0, "descriptor {fd}");
        }
    }

    #[test]
    fn fstat_tells_a_pipe_from_a_regular_file() {
        let (r, _w) = std::io::pipe().unwrap();
        assert!(pollable(r.as_raw_fd()));
        let f = std::fs::File::open(env!("CARGO_MANIFEST_PATH")).unwrap();
        assert!(!pollable(f.as_raw_fd()));
        assert!(!pollable(-1));
    }

    #[test]
    fn a_pipe_wakes_the_wait_when_it_becomes_readable() {
        let (r, mut w) = std::io::pipe().unwrap();
        let mut p = Poller::new().unwrap();
        let at = p.watch(r.as_raw_fd()).unwrap();
        assert!(p.wait(Some(0)));
        assert!(!p.ready(at));
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            w.write_all(b"x\n").unwrap();
            w
        });
        assert!(p.wait(Some(10_000_000_000)));
        assert!(p.take_ready(at));
        assert!(!p.take_ready(at), "the token is one-shot");
        drop(writer.join().unwrap());
    }

    #[test]
    fn a_wait_with_nothing_ready_ends_at_its_bound() {
        let (r, _w) = std::io::pipe().unwrap();
        let mut p = Poller::new().unwrap();
        let at = p.watch(r.as_raw_fd()).unwrap();
        let start = Instant::now();
        assert!(p.wait(Some(30_000_000)));
        assert!(start.elapsed() >= Duration::from_millis(25));
        assert!(!p.ready(at));
    }

    extern "C" fn add_one(p: *mut u8) {
        std::thread::sleep(Duration::from_millis(10));
        // SAFETY: the test's `u64`.
        unsafe { *p.cast::<u64>() += 1 };
    }

    #[test]
    fn a_finished_job_wakes_the_wait_and_hands_back_its_record() {
        let mut p = Poller::new().unwrap();
        let mut v = Box::new(41u64);
        let arg: *mut u64 = &mut *v;
        let j = p.submit(add_one, arg.cast()).unwrap();
        while !p.finished(j) {
            assert!(p.wait(Some(10_000_000_000)));
        }
        assert_eq!(p.take(j), Some(arg.cast()));
        assert_eq!(*v, 42);
        assert!(p.take(j).is_none());
    }

    extern "C" fn bump(p: *mut u8) {
        std::thread::sleep(Duration::from_millis(10));
        // SAFETY: the test's counter.
        unsafe { &*p.cast::<std::sync::atomic::AtomicU64>() }.fetch_add(1, Ordering::SeqCst);
    }

    extern "C" fn drop_bump(p: *mut u8) {
        // SAFETY: the test's counter.
        unsafe { &*p.cast::<std::sync::atomic::AtomicU64>() }.fetch_add(100, Ordering::SeqCst);
    }

    #[test]
    fn an_abandoned_job_has_its_record_dropped_when_it_arrives_or_at_once() {
        use std::sync::atomic::AtomicU64;
        let mut p = Poller::new().unwrap();
        let v = Box::new(AtomicU64::new(0));
        let arg = (&raw const *v).cast_mut().cast::<u8>();
        let j = p.submit(bump, arg).unwrap();
        p.abandon(j, drop_bump);
        while v.load(Ordering::SeqCst) < 100 {
            assert!(p.wait(Some(10_000_000_000)));
        }
        assert_eq!(v.load(Ordering::SeqCst), 101);
        assert!(!p.finished(j) && p.take(j).is_none());
        // Already finished: dropped by the call.
        let k = p.submit(bump, arg).unwrap();
        while !p.finished(k) {
            assert!(p.wait(Some(10_000_000_000)));
        }
        p.abandon(k, drop_bump);
        assert_eq!(v.load(Ordering::SeqCst), 202);
        assert!(!p.finished(k));
    }

    #[test]
    fn a_refused_level_watch_names_its_own_error() {
        let mut p = Poller::new().unwrap();
        // A descriptor no test can have open.
        let fd = i32::MAX;
        // A stale `errno` from earlier is not what the refusal reports.
        // SAFETY: libc's thread-local `errno` location.
        unsafe { *errno_at() = EMFILE };
        assert_eq!(p.watch_level(fd).map(|_| ()), Err(9), "EBADF");
    }

    #[test]
    fn a_read_and_a_write_end_share_one_token() {
        let (r, mut w) = std::io::pipe().unwrap();
        let (_r2, w2) = std::io::pipe().unwrap();
        let mut p = Poller::new().unwrap();
        let at = p.watch(r.as_raw_fd()).unwrap();
        assert!(p.watch_also(at, w2.as_raw_fd(), true));
        assert!(!p.watch_also(at + 1, w2.as_raw_fd(), true), "no such token");
        // Only the write end is ready: an empty pipe takes a write.
        assert!(p.wait(Some(1_000_000_000)));
        assert!(p.take_ready(at), "write interest wakes the shared token");
        // Without the write end the token stays, woken by the read end.
        p.unwatch(w2.as_raw_fd());
        assert!(p.rearm(at));
        assert!(p.wait(Some(0)));
        assert!(!p.ready(at), "the unwatched write end no longer wakes it");
        w.write_all(b"x").unwrap();
        assert!(p.wait(Some(1_000_000_000)));
        assert!(p.ready(at));
        // With its last descriptor gone the token stays ready, as `unwatch`
        // says, but has nothing left to rearm.
        p.unwatch(r.as_raw_fd());
        assert!(p.ready(at));
        assert!(!p.rearm(at));
        assert!(p.take_ready(at));
    }

    #[test]
    fn a_rearm_reports_a_descriptor_still_readable() {
        let (r, mut w) = std::io::pipe().unwrap();
        w.write_all(b"abc").unwrap();
        let mut p = Poller::new().unwrap();
        let at = p.watch(r.as_raw_fd()).unwrap();
        assert!(p.wait(Some(1_000_000_000)));
        assert!(p.take_ready(at));
        // Nothing was read: the edge is spent, the level is not.
        assert!(p.wait(Some(0)));
        assert!(!p.ready(at));
        assert!(p.rearm(at));
        assert!(p.wait(Some(1_000_000_000)));
        assert!(p.ready(at));
    }

    /// A connected loopback pair: the watched end and its peer.
    fn pair() -> (std::net::TcpStream, std::net::TcpStream) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let a = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (b, _) = l.accept().unwrap();
        a.set_nonblocking(true).unwrap();
        (a, b)
    }

    #[test]
    fn a_reader_and_a_writer_parked_on_one_socket_both_wake() {
        let (a, mut b) = pair();
        let mut p = Poller::new().unwrap();
        let mut lv = p.watch_level(a.as_raw_fd()).unwrap();
        assert!(lv.arm(&mut p, Dir::Read));
        assert!(lv.arm(&mut p, Dir::Write));
        b.write_all(b"x").unwrap();
        let start = Instant::now();
        while !(p.level_ready(lv.w, Dir::Read) && p.level_ready(lv.w, Dir::Write)) {
            assert!(start.elapsed() < Duration::from_secs(10));
            assert!(p.wait(Some(100_000_000)));
        }
        // Readiness lasts until a task parks there again.
        assert!(p.wait(Some(0)));
        assert!(p.host_ready(HostWait::Sock(lv.w, Dir::Read)));
        p.park_level(lv.w, Dir::Read);
        assert!(!p.level_ready(lv.w, Dir::Read));
        assert!(p.level_ready(lv.w, Dir::Write));
        lv.unwatch(&mut p);
    }

    #[test]
    fn a_parked_reader_is_not_woken_by_writability() {
        let (a, _b) = pair();
        let mut p = Poller::new().unwrap();
        let mut lv = p.watch_level(a.as_raw_fd()).unwrap();
        assert!(p.wait(Some(20_000_000)));
        p.park_level(lv.w, Dir::Read);
        p.park_level(lv.w, Dir::Write);
        assert!(lv.arm(&mut p, Dir::Read));
        for _ in 0..3 {
            assert!(p.wait(Some(20_000_000)));
            assert!(!p.level_ready(lv.w, Dir::Read));
            assert!(!p.level_ready(lv.w, Dir::Write), "write is not armed");
        }
        lv.unpark(Dir::Read);
        lv.unwatch(&mut p);
    }

    #[test]
    fn an_abort_wakes_the_tasks_parked_on_both_directions() {
        let (a, _b) = pair();
        let mut p = Poller::new().unwrap();
        let mut lv = p.watch_level(a.as_raw_fd()).unwrap();
        p.park_level(lv.w, Dir::Read);
        p.park_level(lv.w, Dir::Write);
        assert!(lv.arm(&mut p, Dir::Read));
        assert!(!p.level_ready(lv.w, Dir::Read));
        // Another task aborts the connection under the parked reader.
        lv.abort(&mut p);
        assert!(p.host_ready(HostWait::Sock(lv.w, Dir::Read)));
        assert!(p.host_ready(HostWait::Sock(lv.w, Dir::Write)));
        lv.unpark(Dir::Read);
    }

    #[test]
    fn a_park_cut_short_leaves_nothing_watched() {
        let (a, mut b) = pair();
        let mut p = Poller::new().unwrap();
        let mut lv = p.watch_level(a.as_raw_fd()).unwrap();
        assert!(lv.arm(&mut p, Dir::Write));
        assert!(p.wait(Some(30_000_000)));
        assert!(p.level_ready(lv.w, Dir::Write));
        // A cancelled connect gives its socket up while the wait's report
        // stands: nothing of it is left, and nothing of it is reported.
        lv.unpark(Dir::Write);
        lv.unwatch(&mut p);
        assert!(!p.level_ready(lv.w, Dir::Write));
        b.write_all(b"x").unwrap();
        assert!(p.wait(Some(30_000_000)));
        assert!(!p.level_ready(lv.w, Dir::Read));
    }

    #[test]
    fn an_arm_reports_a_socket_already_readable() {
        let (a, mut b) = pair();
        let mut p = Poller::new().unwrap();
        let mut lv = p.watch_level(a.as_raw_fd()).unwrap();
        b.write_all(b"x").unwrap();
        let start = Instant::now();
        while !p.level_ready(lv.w, Dir::Read) {
            assert!(start.elapsed() < Duration::from_secs(10));
            assert!(p.wait(Some(100_000_000)));
        }
        // The byte is still unread: the park after a try that would block
        // is told at its next wait.
        p.park_level(lv.w, Dir::Read);
        assert!(!p.level_ready(lv.w, Dir::Read));
        assert!(lv.arm(&mut p, Dir::Read));
        assert!(p.wait(Some(100_000_000)));
        assert!(p.level_ready(lv.w, Dir::Read));
        lv.unpark(Dir::Read);
        lv.unwatch(&mut p);
    }
}
