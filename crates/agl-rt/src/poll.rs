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
//! A socket is registered once instead (design 926): a [`Watch`] keeps
//! what the waits reported, per direction, from before a call on the socket
//! ([`Watch::calls`]) until the next. A task whose call would block parks only
//! if nothing was reported since ([`Watch::park`]): what came between the two
//! may be what it waits for, and is not reported again.
//!
//! The scheduler's lock guards the poller and the watches. One worker at a
//! time waits on the kernel, without the lock ([`Look`]), and takes it again to
//! record what came ([`Poller::record`]). An event it has not recorded may name
//! a watch whose socket went meanwhile, so that is freed after.
//!
//! A helper thread runs its job on what the job's record moved in, then
//! writes the record's address to the wake pipe: one word, under
//! `PIPE_BUF`, so the write is atomic. Then it waits a while for another
//! (`helpers.rs`). It never touches the scheduler, a task, a scope or a counted
//! object, and takes no lock but the gate it waits at; libc `malloc` is
//! thread-safe. A worker turns a result into an AGL value.

use crate::grow::Grow;
use crate::helpers::{HELPERS, Helpers};
use crate::wake::Waiters;
use core::ptr::null_mut;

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
    #[cfg(target_os = "macos")]
    fn __error() -> *mut i32;
    #[cfg(not(target_os = "macos"))]
    fn __errno_location() -> *mut i32;
}

const EINTR: i32 = 4;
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

/// Puts back what [`errno`] gave.
// reason: `sanitize.sh` leaves it out of the thread sanitizer's reports on the
// unit tests by its name, which an inlined call does not always have.
#[cfg_attr(test, inline(never))]
pub(crate) fn set_errno(e: i32) {
    // SAFETY: as in `errno`.
    unsafe { *errno_at() = e }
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
        // SAFETY: one change in and room for its receipt alone: more room
        // could take a socket's event, which is reported once.
        let n = unsafe { kevent(q, &change, 1, &mut got, 1, &now) };
        n == 1 && !refused(&got)
    }

    /// Whether a change's `EV_RECEIPT` reports an error; if so, the error
    /// is also written to `errno`. `EV_RECEIPT` puts it in `data`, not
    /// `errno`, so a caller that reads `errno` after a refusal would
    /// otherwise read a stale one.
    fn refused(e: &Event) -> bool {
        if e.flags & EV_ERROR == 0 || e.data == 0 {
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

    /// Registers socket `fd` under `token`, edge-triggered: for reading,
    /// then, when `write`, for writing too. Whether the kernel accepted
    /// it, which reports a direction already ready.
    pub(super) fn register_sock(q: i32, fd: i32, token: usize, write: bool) -> bool {
        change(q, fd, token, write, EV_ADD | EV_RECEIPT | EV_CLEAR)
    }

    /// Takes socket `fd` out of the queue, its close to follow at once:
    /// the close itself deletes its filters and what they reported.
    pub(super) fn unregister_sock(_q: i32, _fd: i32) {}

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
        fn ppoll(fds: *mut PollFd, n: u64, ts: *const [i64; 2], mask: *const u8) -> i32;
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

    /// `poll` tells time finer than `epoll_wait`, which a wait shorter than a
    /// millisecond needs.
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    /// Up to `evs.len()` events, waiting at most `timeout` nanoseconds, one of
    /// a millisecond or more rounded up to whole ones (`None`: no bound): how
    /// many, or -1.
    pub(super) fn wait(q: i32, evs: &mut [Event], mut timeout: Option<i64>) -> i32 {
        if let Some(ns @ 1..1_000_000) = timeout {
            let mut at = PollFd {
                fd: q,
                events: 1,
                revents: 0,
            };
            // SAFETY: one record, a 64-bit `struct timespec`, and no mask. If
            // it fails, the call below is made as well.
            unsafe { ppoll(&mut at, 1, &[0, ns], core::ptr::null()) };
            timeout = Some(0);
        }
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

    /// Registers socket `fd` under `token`, edge-triggered: for reading,
    /// then, when `write`, for writing too. Whether the kernel accepted
    /// it, which reports a direction already ready.
    pub(super) fn register_sock(q: i32, fd: i32, token: usize, write: bool) -> bool {
        let mut ev = Event {
            events: EPOLLET | EPOLLIN | EPOLLRDHUP | if write { EPOLLOUT } else { 0 },
            data: token as u64,
        };
        let op = if write { EPOLL_CTL_MOD } else { EPOLL_CTL_ADD };
        // SAFETY: `ev` is a live event.
        unsafe { epoll_ctl(q, op, fd, &mut ev) == 0 }
    }

    /// Takes socket `fd` out of the set, before its close: a program the
    /// run started may still hold it open, which would keep it in.
    pub(super) fn unregister_sock(q: i32, fd: i32) {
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
    /// A socket, in one direction (design 926).
    Sock(*mut Watch, Dir),
}

/// A direction of a socket.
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

/// The wake pipe's token at the kernel, which nothing else gets.
const WAKE: usize = usize::MAX;

/// Set in a socket's token at the kernel, the address of its [`Watch`],
/// whose alignment leaves the bit free; clear in a one-shot one.
const SOCK: usize = 1;

/// One-shot token `w` as the kernel has it.
fn one_shot(w: u32) -> usize {
    (w as usize) << 1
}

/// The most events one host wait takes.
const BATCH: usize = 64;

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

/// The record of a job given up, back from its helper: to be dropped once
/// the scheduler's lock is let go, as that may close a file.
#[derive(Clone, Copy)]
#[must_use]
pub(crate) struct GivenUp {
    arg: *mut u8,
    drop: extern "C" fn(*mut u8),
}

impl GivenUp {
    pub(crate) fn drop(self) {
        crate::sched::unlocked(b"a job's record was dropped under the scheduler's lock");
        (self.drop)(self.arg);
    }
}

/// A job as yet without its helper thread.
#[must_use]
pub(crate) struct Made(*mut Job);

impl Made {
    pub(crate) fn id(&self) -> u64 {
        // SAFETY: a record as yet the caller's alone.
        unsafe { (*self.0).id }
    }

    /// Runs the job on an idle helper thread, or else on a new one. False when
    /// none can be made: the poller then takes the job back
    /// ([`Poller::unmake`]).
    pub(crate) fn start(&self) -> bool {
        // SAFETY: as in `id`.
        let (arg, helpers) = unsafe { ((*self.0).arg, (*self.0).helpers) };
        crate::races::give(arg);
        helpers.start(self.0.cast(), helper)
    }
}

/// A wait on the kernel by the one worker that waits, without the scheduler's
/// lock.
pub(crate) struct Look {
    q: i32,
    /// The poller's block of [`BATCH`] events, this wait's alone meanwhile.
    events: *mut os::Event,
    timeout: Option<i64>,
    /// How many events came; negative with the error number.
    got: i32,
    err: i32,
}

impl Look {
    /// Blocks until a watched descriptor is ready, a job finishes, the wait
    /// is interrupted, or the time is over.
    pub(crate) fn wait(&mut self) {
        // SAFETY: see `events`.
        let room = unsafe { core::slice::from_raw_parts_mut(self.events, BATCH) };
        self.got = os::wait(self.q, room, self.timeout);
        self.err = if self.got < 0 { errno() } else { 0 };
    }
}

/// The record a helper thread gets: what it runs, on what, and where it
/// says it is done.
#[repr(C)]
struct Job {
    id: u64,
    wake: i32,
    run: extern "C" fn(*mut u8),
    arg: *mut u8,
    helpers: &'static Helpers,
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
    /// Whose threads run its jobs.
    helpers: &'static Helpers,
    /// Each watched descriptor; several may share a token.
    fds: Grow<Reg>,
    /// The tokens given so far: the next one.
    tokens: u32,
    /// The tokens reported ready and not yet taken.
    ready: Grow<u32>,
    /// The records its helper threads hold, or the wake pipe does, where
    /// the leak check cannot see that one not yet back when the program
    /// ends still has an owner.
    #[cfg(agl_sanitize)]
    out: Grow<*mut Job>,
    done: Grow<Finished>,
    /// Jobs given up while they ran, each with the drop its record gets
    /// when it arrives.
    abandoned: Grow<Abandoned>,
    /// Those that arrived, not dropped yet.
    given_up: Grow<GivenUp>,
    next_job: u64,
    /// The tasks parked on a one-shot token or a job.
    parked: Waiters,
    /// Room for [`BATCH`] events: a wait runs on a task's stack.
    events: *mut os::Event,
    /// A worker waits on the kernel ([`Look`]).
    waiting: bool,
    /// The watches given up while one did.
    retired: Grow<*mut Watch>,
    /// The wake pipe has the word of an interrupt.
    interrupted: bool,
    /// A wait failed: every host waiter wakes, and its call stops the run.
    pub(crate) broken: bool,
}

impl Poller {
    /// A poller and its wake pipe; `None` when the kernel gives neither.
    pub(crate) fn new() -> Option<Poller> {
        Poller::with(&HELPERS)
    }

    /// [`Poller::new`] with other helper threads than the program's.
    pub(crate) fn with(helpers: &'static Helpers) -> Option<Poller> {
        let _no_child = new_fds();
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
        let events: *mut os::Event = raw_alloc(BATCH * core::mem::size_of::<os::Event>()).cast();
        if events.is_null() {
            return None;
        }
        for i in 0..BATCH {
            // SAFETY: inside the fresh block.
            unsafe { events.add(i).write(os::EMPTY) };
        }
        Some(Poller {
            q,
            wake_r,
            wake_w,
            helpers,
            fds: Grow::new(),
            tokens: 0,
            ready: Grow::new(),
            #[cfg(agl_sanitize)]
            out: Grow::new(),
            done: Grow::new(),
            abandoned: Grow::new(),
            given_up: Grow::new(),
            next_job: 0,
            parked: Waiters::new(),
            events,
            waiting: false,
            retired: Grow::new(),
            interrupted: false,
            broken: false,
        })
    }

    /// The list a task parked on `h` waits in. The poller, like a watch,
    /// stays at its address while one does.
    pub(crate) fn waiters(&mut self, h: HostWait) -> *mut Waiters {
        match h {
            HostWait::Fd(_) | HostWait::Job(_) => &raw mut self.parked,
            // SAFETY: the socket's holder keeps its watch.
            HostWait::Sock(w, Dir::Read) => unsafe { &raw mut (*w).readers },
            // SAFETY: as above.
            HostWait::Sock(w, Dir::Write) => unsafe { &raw mut (*w).writers },
        }
    }

    /// Registers socket `fd` for reading, and gives its watch, which its
    /// owner unwatches just before it closes the socket and frees
    /// ([`Poller::free_watch`]) after; the error number when the kernel refuses
    /// it.
    pub(crate) fn watch_sock(&mut self, fd: i32) -> Result<*mut Watch, i32> {
        let w: *mut Watch = crate::sys::alloc(core::mem::size_of::<Watch>()).cast();
        // SAFETY: a fresh block the size of a `Watch`.
        unsafe {
            w.write(Watch {
                fd,
                ready: 0,
                writes: false,
                readers: Waiters::new(),
                writers: Waiters::new(),
            });
        }
        if !os::register_sock(self.q, fd, w as usize | SOCK, false) {
            let e = errno();
            crate::sys::free_raw(w.cast());
            return Err(e);
        }
        Ok(w)
    }

    /// Frees the watch of a socket that has closed: after the wait under way,
    /// if there is one, whose events may name it.
    pub(crate) fn free_watch(&mut self, w: *mut Watch) {
        if self.waiting {
            let _mine = crate::races::mine();
            self.retired.push(w);
        } else {
            crate::sys::free_raw(w.cast());
        }
    }

    /// Registers `fd` for reading, edge-triggered: its token, or `None`
    /// when the kernel refuses it.
    pub(crate) fn watch(&mut self, fd: i32) -> Option<u32> {
        let token = self.tokens;
        if !os::register(self.q, fd, one_shot(token), true, false) {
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
        if w >= self.tokens || !os::register_as(self.q, fd, one_shot(w), true, false, write) {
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
            if !os::register_as(self.q, r.fd, one_shot(w), true, true, r.write) {
                return false;
            }
            any = true;
        }
        any
    }

    /// Runs `run(arg)` on a helper thread; the wait after it
    /// returns sees the job finished, and [`Poller::take`] gives `arg`
    /// back. `None` when no thread can be made.
    pub(crate) fn submit(&mut self, run: extern "C" fn(*mut u8), arg: *mut u8) -> Option<u64> {
        let job = self.make(run, arg)?;
        let id = job.id();
        if job.start() {
            return Some(id);
        }
        self.unmake(job);
        None
    }

    /// The first part of [`Poller::submit`], after which the caller starts the
    /// job without the lock. `None` when there is no memory for it.
    pub(crate) fn make(&mut self, run: extern "C" fn(*mut u8), arg: *mut u8) -> Option<Made> {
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
                helpers: self.helpers,
            });
        }
        self.next_job += 1;
        #[cfg(agl_sanitize)]
        self.out.push(job);
        Some(Made(job))
    }

    /// Takes back a job that did not start.
    pub(crate) fn unmake(&mut self, job: Made) {
        #[cfg(agl_sanitize)]
        if let Some(at) = self.out.as_slice().iter().position(|j| *j == job.0) {
            remove(&mut self.out, at);
        }
        // SAFETY: no thread got the record.
        unsafe { free(job.0.cast()) };
    }

    /// Begins a wait of at most `timeout` nanoseconds (`None`: no bound;
    /// `Some(0)` only looks). The caller lets the lock go, waits
    /// ([`Look::wait`]), and gives what came to [`Poller::record`]. `None`
    /// where another worker waits, or a wait failed before.
    pub(crate) fn begin(&mut self, timeout: Option<i64>) -> Option<Look> {
        if self.broken || self.waiting {
            return None;
        }
        self.waiting = true;
        Some(Look {
            q: self.q,
            events: self.events,
            timeout: timeout.map(|t| t.max(0)),
            got: 0,
            err: 0,
        })
    }

    /// Records what the wait `look` saw. True when the host may have more
    /// queued than one batch: the caller then waits again, which only looks,
    /// so that one round sees all that is ready, however many (AR-82). Else
    /// the wait is over, and the poller broken if it failed.
    pub(crate) fn record(&mut self, look: &mut Look) -> bool {
        match usize::try_from(look.got) {
            Ok(n) => {
                for i in 0..n.min(BATCH) {
                    // SAFETY: `i < BATCH`.
                    self.event(unsafe { *look.events.add(i) });
                }
                if n >= BATCH {
                    look.timeout = Some(0);
                    return true;
                }
            }
            Err(_) => self.broken = look.err != EINTR,
        }
        self.waiting = false;
        for w in self.retired.as_slice() {
            crate::sys::free_raw(w.cast());
        }
        self.retired.truncate(0);
        false
    }

    /// A whole wait. False when it failed.
    #[cfg(test)]
    pub(crate) fn wait(&mut self, timeout: Option<i64>) -> bool {
        let Some(mut look) = self.begin(timeout) else {
            return false;
        };
        loop {
            look.wait();
            if !self.record(&mut look) {
                break;
            }
        }
        while let Some(gone) = self.given_up() {
            gone.drop();
        }
        !self.broken
    }

    /// How many records are not back yet.
    #[cfg(all(test, agl_sanitize))]
    pub(crate) fn out(&self) -> usize {
        self.out.len()
    }

    /// Whether [`Poller::given_up`] gives one.
    pub(crate) fn has_given_up(&self) -> bool {
        self.given_up.len() > 0
    }

    /// The next record to drop of a job given up.
    pub(crate) fn given_up(&mut self) -> Option<GivenUp> {
        self.given_up.pop()
    }

    /// Where to send an interrupt ([`interrupt`]) that ends the wait under way
    /// or the next; `None` while one is on its way.
    pub(crate) fn interrupt_at(&mut self) -> Option<i32> {
        (!core::mem::replace(&mut self.interrupted, true)).then_some(self.wake_w)
    }

    /// Records what event `e` reports, and queues the tasks parked on it.
    /// The watch it names is live: one given up since the wait began is freed
    /// after ([`Poller::free_watch`]).
    fn event(&mut self, e: os::Event) {
        let t = os::token(&e);
        if t == WAKE {
            self.drain();
        } else if t & SOCK != 0 {
            let w = (t & !SOCK) as *mut Watch;
            // SAFETY: the address `watch_sock` registered, live as above.
            unsafe { (*w).report(os::dirs(&e)) };
        } else if let Ok(t) = u32::try_from(t >> 1)
            && t < self.tokens
            && !self.ready(t)
        {
            self.ready.push(t);
            self.parked.wake();
        }
    }

    /// Takes every finished job's record off the wake pipe. A read that does
    /// not fill `words` emptied it, and a word that comes after makes the next
    /// wait end at once, so there is no second read to find it empty.
    fn drain(&mut self) {
        let mut words = [0usize; 16];
        let room = size_of_val(&words);
        let mut got = room;
        while got == room {
            // SAFETY: room for `words`; the read end does not block.
            let n = unsafe { read(self.wake_r, words.as_mut_ptr().cast(), room) };
            let Ok(n) = usize::try_from(n) else {
                return;
            };
            got = n;
            for w in words.iter().take(got / core::mem::size_of::<usize>()) {
                if *w == INTERRUPT {
                    self.interrupted = false;
                    continue;
                }
                let job = *w as *mut Job;
                #[cfg(agl_sanitize)]
                if let Some(at) = self.out.as_slice().iter().position(|j| *j == job) {
                    remove(&mut self.out, at);
                }
                // SAFETY: a record `submit` made, handed back by its
                // thread, which no longer touches it.
                let (id, arg) = unsafe { ((*job).id, (*job).arg) };
                // SAFETY: as above.
                unsafe { free(job.cast()) };
                let gone = self.abandoned.as_slice().iter().position(|a| a.id == id);
                match gone.and_then(|at| self.abandoned.as_slice().get(at).map(|a| (at, a.drop))) {
                    Some((at, drop)) => {
                        remove(&mut self.abandoned, at);
                        self.given_up.push(GivenUp { arg, drop });
                    }
                    None => {
                        self.done.push(Finished { id, arg });
                        self.parked.wake();
                    }
                }
            }
        }
    }

    /// Gives up job `j`: `drop` runs on its record, releasing what the job
    /// holds (design 846), when it arrives. If it finished, gives that to the
    /// caller to run.
    pub(crate) fn abandon(&mut self, j: u64, drop: extern "C" fn(*mut u8)) -> Option<GivenUp> {
        let arg = self.take(j);
        if arg.is_none() {
            self.abandoned.push(Abandoned { id: j, drop });
        }
        arg.map(|arg| GivenUp { arg, drop })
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
        let arg = self.done.as_slice().get(at).map(|f| f.arg)?;
        remove(&mut self.done, at);
        // From the helper, here and not in `drain`: that runs in another
        // task's decision.
        crate::races::take(arg);
        Some(arg)
    }

    /// Whether host wait `h` can go on: the poller reported it, or broke.
    pub(crate) fn host_ready(&self, h: HostWait) -> bool {
        self.broken
            || match h {
                HostWait::Fd(w) => self.ready(w),
                HostWait::Job(j) => self.finished(j),
                // SAFETY: the parked task's call holds the socket.
                HostWait::Sock(w, d) => unsafe { (*w).is_ready(d) },
            }
    }
}

/// Who has a poller to use, for one use at a time: the running task has it only
/// under the scheduler's lock.
pub(crate) trait Host {
    fn with<R>(&mut self, f: impl FnOnce(&mut Poller) -> R) -> R;
}

#[cfg(test)]
impl Host for Poller {
    fn with<R>(&mut self, f: impl FnOnce(&mut Poller) -> R) -> R {
        f(self)
    }
}

/// A socket's registration with the poller (design 926), whose address is
/// its token at the kernel. The socket's last holder frees it, after the
/// socket closed, so a task parked across an abort is in a live list.
pub(crate) struct Watch {
    fd: i32,
    /// The directions ([`Dir::bit`]) reported since the last call there
    /// began.
    ready: u8,
    /// Whether it is registered for writing too: from the first park to
    /// write or connect on. Most servers never do, and on macOS a write
    /// filter reports every acknowledgement.
    writes: bool,
    /// The tasks parked on each direction.
    readers: Waiters,
    writers: Waiters,
}

/// What a task is to do whose call would have blocked ([`Watch::park`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Park {
    /// Wait for what the poller reports.
    Wait,
    /// Call again: something was reported since the call began.
    Again,
    /// The kernel refused the first watch for writing.
    Refused,
}

impl Watch {
    /// Whether `d` was reported ready since the last call there began.
    pub(crate) fn is_ready(&self, d: Dir) -> bool {
        self.ready & d.bit() != 0
    }

    /// The running task is about to make a call in direction `d`, which finds
    /// for itself what was reported so far: that is forgotten.
    pub(crate) fn calls(&mut self, d: Dir) {
        self.ready &= !d.bit();
    }

    /// Whether the running task, whose call in direction `d` would have
    /// blocked, is to park there. It does so in the same hold of the lock.
    ///
    /// # Safety
    /// `w` is a live watch of an open socket.
    pub(crate) unsafe fn park(w: *mut Watch, p: &Poller, d: Dir) -> Park {
        // SAFETY: the caller's.
        unsafe {
            if (*w).is_ready(d) {
                return Park::Again;
            }
            if d == Dir::Write && !(*w).writes {
                // The kernel reports at once a socket that is ready by now.
                (*w).writes = os::register_sock(p.q, (*w).fd, w as usize | SOCK, true);
                if !(*w).writes {
                    return Park::Refused;
                }
            }
        }
        Park::Wait
    }

    /// Records that the directions in `bits` are ready, and queues the
    /// tasks parked on them.
    fn report(&mut self, bits: u8) {
        self.ready |= bits;
        if bits & Dir::Read.bit() != 0 {
            self.readers.wake();
        }
        if bits & Dir::Write.bit() != 0 {
            self.writers.wake();
        }
    }

    /// Unwatches the socket, which its owner closes after.
    pub(crate) fn unwatch(&mut self, p: &Poller) {
        os::unregister_sock(p.q, core::mem::replace(&mut self.fd, -1));
    }

    /// Marks both directions ready: each task parked on the socket wakes, as
    /// one that was aborted has no event.
    pub(crate) fn wake_all(&mut self) {
        self.report(Dir::Read.bit() | Dir::Write.bit());
    }
}

/// Takes item `at` out of `g`, the last item moving into its place. The
/// list is the poller's own, which the scheduler's lock guards, whichever
/// task runs.
fn remove<T: Copy>(g: &mut Grow<T>, at: usize) {
    let _mine = crate::races::mine();
    let last = g.len().saturating_sub(1);
    g.as_mut_slice().swap(at, last);
    g.truncate(last);
}

/// A helper thread: runs its job, hands the record back through the wake
/// pipe, and goes on with the next job while one comes in time.
extern "C" fn helper(p: *mut u8) -> *mut u8 {
    let mut next = Some(p);
    while let Some(p) = next {
        let job = p.cast::<Job>();
        // SAFETY: the record `submit` made, this thread's alone until the
        // write hands it back.
        let (run, arg, wake, helpers) =
            unsafe { ((*job).run, (*job).arg, (*job).wake, (*job).helpers) };
        // As on a new thread: no job sees an error of the one before.
        set_errno(0);
        crate::races::starts();
        crate::races::take(arg);
        run(arg);
        crate::races::give(arg);
        crate::races::ends();
        // Listed before the job is handed back: a task that then has another
        // finds this thread, which has only the write left to do.
        let slot = helpers.rest();
        hand_back(wake, p);
        next = slot.and_then(|slot| helpers.next(slot));
    }
    null_mut()
}

/// Writes the address of record `job` to the wake pipe at `wake`.
fn hand_back(wake: i32, job: *mut u8) {
    // The pipe is the poller's, and what orders the job is its record's.
    let _mine = crate::races::mine();
    // SAFETY: one word, to the pipe of a poller, which lasts.
    while unsafe { write(wake, (&raw const job).cast(), size_of::<usize>()) } < 0
        && errno() == EINTR
    {}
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

/// Held while a descriptor is made and until it is marked to close on exec,
/// and while a program is started: started in between on another worker, it
/// would get the descriptor, and keep a connection open that this one closed.
pub(crate) fn new_fds() -> crate::lock::Held<'static> {
    static MAKING: crate::lock::Lock = crate::lock::Lock::new();
    MAKING.lock()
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

/// Ends the wait under way on the poller that gave `fd`
/// ([`Poller::interrupt_at`]), or its next. Any thread may call this.
pub(crate) fn interrupt(fd: i32) {
    // SAFETY: one word, as a helper thread writes, to the pipe of a poller,
    // which lasts.
    while unsafe { write(fd, (&raw const INTERRUPT).cast(), size_of::<usize>()) } < 0
        && errno() == EINTR
    {}
}

/// The word on the wake pipe that is no job's record ([`interrupt`]).
static INTERRUPT: usize = 0;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::sync::atomic::Ordering;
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
        assert!(p.abandon(j, drop_bump).is_none(), "it still runs");
        while v.load(Ordering::SeqCst) < 100 {
            assert!(p.wait(Some(10_000_000_000)));
        }
        assert_eq!(v.load(Ordering::SeqCst), 101);
        assert!(!p.finished(j) && p.take(j).is_none());
        // Already finished: the caller drops it.
        let k = p.submit(bump, arg).unwrap();
        while !p.finished(k) {
            assert!(p.wait(Some(10_000_000_000)));
        }
        p.abandon(k, drop_bump).unwrap().drop();
        assert_eq!(v.load(Ordering::SeqCst), 202);
        assert!(!p.finished(k));
    }

    #[cfg(agl_sanitize)]
    #[test]
    fn a_job_given_up_is_the_pollers_until_its_record_is_back() {
        use std::sync::atomic::AtomicU64;
        let mut p = Poller::new().unwrap();
        let v = Box::new(AtomicU64::new(0));
        let arg = (&raw const *v).cast_mut().cast::<u8>();
        let j = p.submit(bump, arg).unwrap();
        assert!(p.abandon(j, drop_bump).is_none(), "it still runs");
        // The thread may be done, its record in the pipe: still held.
        while v.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
        assert_eq!(p.out.len(), 1);
        while v.load(Ordering::SeqCst) < 100 {
            assert!(p.wait(Some(10_000_000_000)));
        }
        assert_eq!(p.out.len(), 0);
    }

    #[test]
    fn a_refused_socket_watch_names_its_own_error() {
        const EMFILE: i32 = 24;
        let mut p = Poller::new().unwrap();
        // A descriptor no test can have open.
        let fd = i32::MAX;
        // A stale `errno` from earlier is not what the refusal reports.
        // SAFETY: libc's thread-local `errno` location.
        unsafe { *errno_at() = EMFILE };
        assert_eq!(p.watch_sock(fd).map(|_| ()), Err(9), "EBADF");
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

    fn ready(w: *mut Watch, d: Dir) -> bool {
        // SAFETY: the tests never free a watch.
        unsafe { (*w).is_ready(d) }
    }

    /// A call in direction `d` that would block, and the park after it.
    fn park(w: *mut Watch, p: &Poller, d: Dir) {
        // SAFETY: as above.
        unsafe {
            (*w).calls(d);
            assert_eq!(Watch::park(w, p, d), Park::Wait);
        }
    }

    /// The kernel reports bytes that came after a call found none, and another
    /// worker records that before the task parks. It is not reported again.
    #[test]
    fn an_event_between_a_call_and_its_park_is_not_lost() {
        use std::io::Read;
        let (mut a, mut b) = pair();
        let mut p = Poller::new().unwrap();
        let w = p.watch_sock(a.as_raw_fd()).unwrap();
        // SAFETY: as in `ready`.
        let sock = || unsafe { &mut *w };
        sock().calls(Dir::Read);
        let mut got = [0; 8];
        let empty = a.read(&mut got).unwrap_err();
        assert_eq!(empty.kind(), std::io::ErrorKind::WouldBlock);
        b.write_all(b"x").unwrap();
        until_ready(&mut p, w, Dir::Read);
        // SAFETY: as in `ready`.
        let parks = || unsafe { Watch::park(w, &p, Dir::Read) };
        assert_eq!(parks(), Park::Again);
        sock().calls(Dir::Read);
        assert_eq!(a.read(&mut got).unwrap(), 1);
        sock().calls(Dir::Read);
        assert!(a.read(&mut got).is_err());
        assert_eq!(parks(), Park::Wait, "nothing came since");
    }

    /// The kernel's events may name a watch until they are recorded, so one
    /// given up meanwhile is freed after that.
    #[test]
    fn a_watch_freed_during_a_wait_outlives_its_events() {
        let last_freed = || crate::sys::LAST_FREED.get();
        let (a, mut b) = pair();
        let mut p = Poller::new().unwrap();
        let w = p.watch_sock(a.as_raw_fd()).unwrap();
        b.write_all(b"x").unwrap();
        let mut look = p.begin(Some(1_000_000_000)).unwrap();
        assert!(p.begin(Some(0)).is_none(), "one worker at a time waits");
        look.wait();
        assert!(look.got > 0, "an event that names the watch");
        // Another worker closes the socket before that is recorded.
        // SAFETY: as in `ready`.
        unsafe { (*w).unwatch(&p) };
        drop(a);
        p.free_watch(w);
        assert_ne!(last_freed(), w.cast(), "still named");
        assert!(!p.record(&mut look), "the wait is over");
        assert_eq!(last_freed(), w.cast());
        // With no wait under way it goes at once.
        let (a, _b) = pair();
        let w = p.watch_sock(a.as_raw_fd()).unwrap();
        p.free_watch(w);
        assert_eq!(last_freed(), w.cast());
    }

    /// However many helpers end a wait, the pipe has one word to say so.
    #[test]
    fn a_wait_is_interrupted_once_until_it_is_seen() {
        let mut p = Poller::new().unwrap();
        let fd = p.interrupt_at().unwrap();
        assert!(p.interrupt_at().is_none(), "one is on its way");
        interrupt(fd);
        let start = Instant::now();
        assert!(p.wait(Some(10_000_000_000)));
        assert!(start.elapsed() < Duration::from_secs(9));
        assert!(p.interrupt_at().is_some());
    }

    /// Waits until `w` is reported ready in direction `d`.
    fn until_ready(p: &mut Poller, w: *mut Watch, d: Dir) {
        let start = Instant::now();
        while !ready(w, d) {
            assert!(start.elapsed() < Duration::from_secs(10));
            assert!(p.wait(Some(100_000_000)));
        }
    }

    #[test]
    fn a_reader_and_a_writer_parked_on_one_socket_both_wake() {
        let (a, mut b) = pair();
        let mut p = Poller::new().unwrap();
        let w = p.watch_sock(a.as_raw_fd()).unwrap();
        park(w, &p, Dir::Read);
        // The socket is writable already: the first watch for writing
        // reports it.
        park(w, &p, Dir::Write);
        until_ready(&mut p, w, Dir::Write);
        b.write_all(b"x").unwrap();
        until_ready(&mut p, w, Dir::Read);
        // Readiness lasts until a task parks there again.
        assert!(p.wait(Some(0)));
        assert!(p.host_ready(HostWait::Sock(w, Dir::Read)));
        park(w, &p, Dir::Read);
        assert!(!ready(w, Dir::Read));
        assert!(ready(w, Dir::Write));
    }

    #[test]
    fn a_drained_socket_reports_the_bytes_that_come_after_the_park() {
        use std::io::Read;
        let (mut a, mut b) = pair();
        let mut p = Poller::new().unwrap();
        let w = p.watch_sock(a.as_raw_fd()).unwrap();
        for round in 0..3 {
            b.write_all(b"xy").unwrap();
            until_ready(&mut p, w, Dir::Read);
            let mut got = [0; 8];
            assert_eq!(a.read(&mut got).unwrap(), 2);
            let empty = a.read(&mut got).unwrap_err();
            assert_eq!(empty.kind(), std::io::ErrorKind::WouldBlock);
            park(w, &p, Dir::Read);
            assert!(p.wait(Some(0)));
            assert!(!ready(w, Dir::Read), "round {round}");
        }
        // Bytes that come between the last look and the park count too.
        b.write_all(b"z").unwrap();
        park(w, &p, Dir::Read);
        until_ready(&mut p, w, Dir::Read);
    }

    #[test]
    fn a_parked_reader_is_not_woken_by_writability() {
        use crate::wake::{Board, Node, Order};
        let (a, _b) = pair();
        let mut p = Poller::new().unwrap();
        let w = p.watch_sock(a.as_raw_fd()).unwrap();
        park(w, &p, Dir::Read);
        for _ in 0..3 {
            assert!(p.wait(Some(20_000_000)));
            assert!(!ready(w, Dir::Read));
            assert!(!ready(w, Dir::Write), "not watched for writing");
        }
        // Task 0 waits to read and task 1 to write.
        let mut b = Box::new(Board::new(Order::Oldest));
        for (id, d) in [(0, Dir::Read), (1, Dir::Write)] {
            let n = Box::into_raw(Box::new(Node::new(id)));
            b.add(n);
            // SAFETY: a fresh node, and a watch never freed.
            unsafe { Node::wait_on(n, p.waiters(HostWait::Sock(w, d))) };
        }
        let mut woken = || {
            let mut ids: Vec<u64> = std::iter::from_fn(|| b.candidate())
                // SAFETY: the test never frees a node.
                .map(|n| unsafe { (*n).id })
                .collect();
            ids.sort_unstable();
            ids
        };
        let writes = Dir::Write.bit();
        // SAFETY: as in `ready`.
        unsafe { (*w).report(writes) };
        assert_eq!(woken(), [1]);
        // An abort has no event: it wakes both itself.
        // SAFETY: as above.
        unsafe { (*w).wake_all() };
        assert_eq!(woken(), [0, 1]);
        assert!(p.host_ready(HostWait::Sock(w, Dir::Read)));
        assert!(p.host_ready(HostWait::Sock(w, Dir::Write)));
    }

    #[test]
    fn a_closed_socket_is_reported_no_more() {
        let (a, mut b) = pair();
        let mut p = Poller::new().unwrap();
        let w = p.watch_sock(a.as_raw_fd()).unwrap();
        park(w, &p, Dir::Write);
        b.write_all(b"x").unwrap();
        // A cancelled connect gives its socket up with reports unread.
        // SAFETY: as in `ready`.
        unsafe { (*w).unwatch(&p) };
        drop(a);
        assert!(p.wait(Some(30_000_000)));
        assert!(!ready(w, Dir::Read) && !ready(w, Dir::Write));
        // A park to read asks the host nothing.
        park(w, &p, Dir::Read);
    }

    /// A watch given up before the last batch is recorded stays until then, as
    /// a later one may name it too.
    #[test]
    fn one_wait_takes_more_events_than_one_batch_holds() {
        let last_freed = || crate::sys::LAST_FREED.get();
        let mut p = Poller::new().unwrap();
        let socks: Vec<_> = (0..BATCH + 10)
            .map(|_| {
                let (a, mut b) = pair();
                let w = p.watch_sock(a.as_raw_fd()).unwrap();
                b.write_all(b"x").unwrap();
                (a, b, w)
            })
            .collect();
        // Every byte is there before the one wait.
        for (a, _, _) in &socks {
            a.set_nonblocking(false).unwrap();
            assert_eq!(a.peek(&mut [0]).unwrap(), 1);
        }
        let (first, second) = (socks[0].2, socks[1].2);
        let mut look = p.begin(Some(1_000_000_000)).unwrap();
        look.wait();
        p.free_watch(first);
        assert!(p.record(&mut look), "a full batch, so there may be more");
        assert_ne!(last_freed(), first.cast(), "the wait goes on");
        p.free_watch(second);
        assert_ne!(last_freed(), second.cast(), "the wait goes on");
        look.wait();
        assert!(!p.record(&mut look), "that was all");
        assert_eq!(last_freed(), second.cast());
        assert!(socks[2..].iter().all(|s| ready(s.2, Dir::Read)));
    }
}
