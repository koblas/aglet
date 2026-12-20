//! `Proc.run` under a compiled program's real `Io` (DOC-SPEC 13,
//! `std.proc`; design 847; `agl-interp` `host/proc.rs`). `posix_spawnp`
//! starts the program on three fresh pipes, every descriptor of ours
//! close-on-exec, `SIGPIPE` back to its default and the signal mask
//! empty, as Rust's `Command` leaves them. The parent's three ends are
//! non-blocking and watched under one token: each step writes and reads
//! every open end until it would block, then parks; once all are closed
//! it reaps the child, or backs off on the clock while it has not exited.
//! Every path that spawned reaps the child, so no zombie outlives a call.

use crate::grow::Grow;
use crate::poll::{self, HostWait, Poller};
use core::ptr::null;

#[cfg(target_os = "macos")]
mod os {
    /// `posix_spawn_file_actions_t` and `posix_spawnattr_t`: one pointer.
    pub(super) const ACTIONS_SIZE: usize = 8;
    pub(super) const ATTR_SIZE: usize = 8;
    /// `sigset_t`: one 32-bit word.
    pub(super) type SigSet = u32;
    pub(super) const O_NONBLOCK: i32 = 0x4;

    unsafe extern "C" {
        fn _NSGetEnviron() -> *mut *const *const u8;
    }

    /// The process's environment, which the child inherits.
    pub(super) fn environ() -> *const *const u8 {
        // SAFETY: libSystem's pointer to `environ`, valid for the run.
        unsafe { *_NSGetEnviron() }
    }
}

#[cfg(not(target_os = "macos"))]
mod os {
    /// glibc's `posix_spawn_file_actions_t` and `posix_spawnattr_t`.
    pub(super) const ACTIONS_SIZE: usize = 80;
    pub(super) const ATTR_SIZE: usize = 336;
    /// `sigset_t`: 1024 bits.
    pub(super) type SigSet = [u64; 16];
    pub(super) const O_NONBLOCK: i32 = 0x800;

    unsafe extern "C" {
        #[link_name = "environ"]
        static ENVIRON: *const *const u8;
    }

    /// The process's environment, which the child inherits.
    pub(super) fn environ() -> *const *const u8 {
        // SAFETY: libc's `environ`, read on the worker alone.
        unsafe { ENVIRON }
    }
}

/// An opaque libc spawn object: `N` bytes, aligned for its pointers.
#[repr(C, align(8))]
struct Opaque<const N: usize>([u8; N]);

// reason: `*mut u8` for `void *` is the same ABI as `poll.rs`'s
// declarations; the lint fires in the unit tests, where `std` declares
// some of these too.
#[allow(suspicious_runtime_symbol_definitions)]
unsafe extern "C" {
    fn pipe(fds: *mut i32) -> i32;
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn close(fd: i32) -> i32;
    fn write(fd: i32, buf: *const u8, n: usize) -> isize;
    fn kill(pid: i32, sig: i32) -> i32;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
    fn posix_spawnp(
        pid: *mut i32,
        file: *const u8,
        actions: *const u8,
        attr: *const u8,
        argv: *const *const u8,
        envp: *const *const u8,
    ) -> i32;
    fn posix_spawn_file_actions_init(a: *mut u8) -> i32;
    fn posix_spawn_file_actions_adddup2(a: *mut u8, fd: i32, to: i32) -> i32;
    fn posix_spawn_file_actions_destroy(a: *mut u8) -> i32;
    fn posix_spawnattr_init(a: *mut u8) -> i32;
    fn posix_spawnattr_setflags(a: *mut u8, flags: i16) -> i32;
    fn posix_spawnattr_setsigdefault(a: *mut u8, set: *const os::SigSet) -> i32;
    fn posix_spawnattr_setsigmask(a: *mut u8, set: *const os::SigSet) -> i32;
    fn posix_spawnattr_destroy(a: *mut u8) -> i32;
}

// The same on macOS and Linux.
const F_GETFL: i32 = 3;
const F_SETFL: i32 = 4;
const F_GETFD: i32 = 1;
const F_SETFD: i32 = 2;
const FD_CLOEXEC: i32 = 1;
const POSIX_SPAWN_SETSIGDEF: i16 = 0x4;
const POSIX_SPAWN_SETSIGMASK: i16 = 0x8;
const SIGKILL: i32 = 9;
const SIGPIPE: i32 = 13;
const WNOHANG: i32 = 1;
const EPERM: i32 = 1;
const ENOENT: i32 = 2;
const EINTR: i32 = 4;
const EBADF: i32 = 9;
const ENOMEM: i32 = 12;
const EACCES: i32 = 13;
const EPIPE: i32 = 32;

/// The most one `read` asks for, as in `agl-interp` (AR-39).
const CHUNK: usize = 64 * 1024;
/// The first and the longest backoff while a child that closed its
/// streams has not exited, in nanoseconds.
const FIRST_BACKOFF: i64 = 1_000_000;
const LAST_BACKOFF: i64 = 64_000_000;

/// Why a run gave no output (`proc.Error`, decision AR-36).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Fail {
    NotFound,
    Denied,
    /// `Failed("os error N")`.
    Os(i32),
    /// `Failed("argument holds a NUL byte")`.
    Nul,
}

/// What one step of a run gives.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Park on this, then step again.
    Park(HostWait),
    /// The streams ended and the child has not exited: wait this many
    /// nanoseconds, then step again.
    Sleep(i64),
    /// The child exited with this status and was reaped.
    Done(i64),
}

/// A started child and the parent's ends of its pipes, each -1 once
/// closed. `input` is the caller's, alive for the whole call.
pub(crate) struct Run {
    pid: i32,
    reaped: bool,
    /// The watch over the three ends, `None` until `register` gets one:
    /// token 0 is a real token, so no default stands in for it.
    token: Option<u32>,
    stdin: i32,
    stdout: i32,
    stderr: i32,
    input: *const u8,
    input_len: usize,
    written: usize,
    pub(crate) out: Grow<u8>,
    pub(crate) err: Grow<u8>,
    backoff: i64,
}

/// Sets `FD_CLOEXEC` on `fd`, and `O_NONBLOCK` when `nonblock`: whether
/// both took.
fn set_flags(fd: i32, nonblock: bool) -> bool {
    // SAFETY: libc `fcntl`; a bad `fd` only fails.
    unsafe {
        let fd_fl = fcntl(fd, F_GETFD);
        if fd_fl < 0 || fcntl(fd, F_SETFD, fd_fl | FD_CLOEXEC) != 0 {
            return false;
        }
        if !nonblock {
            return true;
        }
        let fl = fcntl(fd, F_GETFL);
        fl >= 0 && fcntl(fd, F_SETFL, fl | os::O_NONBLOCK) == 0
    }
}

/// Closes `*fd` if open, after it stops being watched.
fn close_end(fd: &mut i32, p: &mut Poller) {
    if *fd >= 0 {
        p.unwatch(*fd);
        // SAFETY: a descriptor this run owns, closed once.
        unsafe { close(*fd) };
        *fd = -1;
    }
}

/// `status` from `waitpid` as `Output.status`: the exit code, or 128 + n
/// after signal n (AR-38).
fn exit_status(status: i32) -> i64 {
    let sig = status & 0x7f;
    if sig == 0 {
        i64::from((status >> 8) & 0xff)
    } else {
        128 + i64::from(sig)
    }
}

/// NUL-terminated copies of `program` then each of `args`, and a
/// null-ended `argv` over them, in one block: `argv`, or null when no
/// memory. `argv[0]` is `program`. The caller frees it with `raw_free`.
fn argv_block<'a>(
    program: &'a [u8],
    args: impl Iterator<Item = &'a [u8]> + Clone,
) -> *mut *const u8 {
    let n = args.clone().count() + 1;
    let ptrs = (n + 1) * core::mem::size_of::<*const u8>();
    let text = args.clone().map(|a| a.len() + 1).sum::<usize>() + program.len() + 1;
    let block = poll::raw_alloc(ptrs + text);
    if block.is_null() {
        return block.cast();
    }
    let argv = block.cast::<*const u8>();
    // SAFETY: `block` holds `n + 1` pointers then `text` bytes, which
    // the copies below fill exactly.
    unsafe {
        let mut at = block.add(ptrs);
        for (i, s) in core::iter::once(program).chain(args).enumerate() {
            core::ptr::copy_nonoverlapping(s.as_ptr(), at, s.len());
            at.add(s.len()).write(0);
            argv.add(i).write(at);
            at = at.add(s.len() + 1);
        }
        argv.add(n).write(null());
    }
    argv
}

/// Starts `program` with `argv`, its standard streams the child ends of
/// `pipes` (`[in_r, in_w, out_r, out_w, err_r, err_w]`): the pid, or the
/// `posix_spawnp` error.
fn spawn(argv: *const *const u8, pipes: &[i32; 6]) -> Result<i32, i32> {
    let [in_r, _, _, out_w, _, err_w] = *pipes;
    let mut actions = Opaque([0u8; os::ACTIONS_SIZE]);
    let mut attr = Opaque([0u8; os::ATTR_SIZE]);
    let a = actions.0.as_mut_ptr();
    let t = attr.0.as_mut_ptr();
    let mut pipe_default: os::SigSet = Default::default();
    let empty: os::SigSet = Default::default();
    // SAFETY: `SigSet` is plain words; signal n is bit n - 1 of the set.
    unsafe {
        let words = (&raw mut pipe_default).cast::<u32>();
        *words |= 1 << (SIGPIPE - 1);
    }
    let mut pid = 0;
    // SAFETY: libc spawn calls on objects sized for this target (the
    // tests pin it), each destroyed once; `argv` is null-ended.
    let r = unsafe {
        let r = posix_spawn_file_actions_init(a);
        if r != 0 {
            return Err(r);
        }
        let r = posix_spawnattr_init(t);
        if r != 0 {
            posix_spawn_file_actions_destroy(a);
            return Err(r);
        }
        let set = [
            posix_spawn_file_actions_adddup2(a, in_r, 0),
            posix_spawn_file_actions_adddup2(a, out_w, 1),
            posix_spawn_file_actions_adddup2(a, err_w, 2),
            posix_spawnattr_setflags(t, POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK),
            posix_spawnattr_setsigdefault(t, &pipe_default),
            posix_spawnattr_setsigmask(t, &empty),
        ];
        let r = match set.iter().find(|r| **r != 0) {
            Some(e) => *e,
            None => posix_spawnp(&mut pid, *argv, a, t, argv, os::environ()),
        };
        posix_spawnattr_destroy(t);
        posix_spawn_file_actions_destroy(a);
        r
    };
    if r == 0 { Ok(pid) } else { Err(r) }
}

impl Run {
    /// Starts `program` (looked up in `PATH` when it has no `/`) with
    /// `args`, to be fed `input`, its ends watched by `p`. A NUL byte is
    /// refused before any spawn (AR-36).
    pub(crate) fn start<'a>(
        program: &'a [u8],
        args: impl Iterator<Item = &'a [u8]> + Clone,
        input: &[u8],
        p: &mut Poller,
    ) -> Result<Run, Fail> {
        if program.contains(&0) || args.clone().any(|a| a.contains(&0)) {
            return Err(Fail::Nul);
        }
        let mut pipes = [-1i32; 6];
        for k in 0..3 {
            let mut two = [-1i32; 2];
            // SAFETY: room for two descriptors.
            let made = unsafe { pipe(two.as_mut_ptr()) } == 0;
            if made && let Some(s) = pipes.get_mut(2 * k..2 * k + 2) {
                s.copy_from_slice(&two);
            }
            // The parent writes the input and reads the outputs.
            let [r, w] = two;
            let ours = if k == 0 { w } else { r };
            let ok = made && two.iter().all(|fd| set_flags(*fd, *fd == ours));
            if !ok {
                let e = crate::poll::errno();
                close_all(&mut pipes);
                return Err(Fail::Os(e));
            }
        }
        let argv = argv_block(program, args);
        if argv.is_null() {
            close_all(&mut pipes);
            return Err(Fail::Os(ENOMEM));
        }
        let spawned = spawn(argv, &pipes);
        poll::raw_free(argv.cast());
        let [in_r, in_w, out_r, out_w, err_r, err_w] = pipes;
        close_all(&mut [in_r, out_w, err_w]);
        let pid = match spawned {
            Ok(pid) => pid,
            Err(e) => {
                close_all(&mut [in_w, out_r, err_r]);
                return Err(match e {
                    ENOENT => Fail::NotFound,
                    EACCES | EPERM => Fail::Denied,
                    _ => Fail::Os(e),
                });
            }
        };
        let mut run = Run {
            pid,
            reaped: false,
            token: None,
            stdin: in_w,
            stdout: out_r,
            stderr: err_r,
            input: input.as_ptr(),
            input_len: input.len(),
            written: 0,
            out: Grow::new(),
            err: Grow::new(),
            backoff: FIRST_BACKOFF,
        };
        if !run.register(p) {
            let e = crate::poll::errno();
            run.cancel(p);
            return Err(Fail::Os(e));
        }
        Ok(run)
    }

    /// Watches the three ends under one token; an input with nothing to
    /// write is closed at once.
    fn register(&mut self, p: &mut Poller) -> bool {
        let Some(w) = p.watch(self.stdout) else {
            return false;
        };
        self.token = Some(w);
        if !p.watch_also(w, self.stderr, false) {
            return false;
        }
        if self.input_len == 0 {
            close_end(&mut self.stdin, p);
            return true;
        }
        p.watch_also(w, self.stdin, true)
    }

    /// One step: writes and reads every open end until it would block,
    /// then parks while one is open; after that, reaps the child if it
    /// exited, else backs off. `Err(errno)` on a pipe or poller failure,
    /// after which the caller cancels the run.
    pub(crate) fn step(&mut self, p: &mut Poller) -> Result<Step, i32> {
        if let Some(w) = self.token {
            p.take_ready(w);
        }
        self.pump(p)?;
        if self.stdin >= 0 || self.stdout >= 0 || self.stderr >= 0 {
            // `start` hands back only a registered run.
            let Some(w) = self.token else {
                return Err(EBADF);
            };
            if !p.rearm(w) {
                return Err(crate::poll::errno());
            }
            return Ok(Step::Park(HostWait::Fd(w)));
        }
        let mut status = 0;
        loop {
            // SAFETY: our child's pid, not yet reaped.
            let r = unsafe { waitpid(self.pid, &mut status, WNOHANG) };
            if r == self.pid {
                self.reaped = true;
                return Ok(Step::Done(exit_status(status)));
            }
            if r == 0 {
                let d = self.backoff;
                self.backoff = (d * 2).min(LAST_BACKOFF);
                return Ok(Step::Sleep(d));
            }
            let e = crate::poll::errno();
            if e != EINTR {
                return Err(e);
            }
        }
    }

    /// Writes the rest of the input and reads both outputs, each until
    /// it would block. A child that stopped reading (`EPIPE`) has its
    /// input closed; an output at its end is closed.
    fn pump(&mut self, p: &mut Poller) -> Result<(), i32> {
        while self.stdin >= 0 {
            let rest = self.input_len - self.written;
            if rest == 0 {
                close_end(&mut self.stdin, p);
                break;
            }
            // SAFETY: `input` holds `input_len` bytes for the call.
            let n = unsafe { write(self.stdin, self.input.add(self.written), rest) };
            if let Ok(n) = usize::try_from(n) {
                if n == 0 {
                    break;
                }
                self.written += n;
            } else if crate::poll::errno() == EPIPE {
                close_end(&mut self.stdin, p);
            } else if poll::try_again() {
                if !poll::interrupted() {
                    break;
                }
            } else {
                return Err(crate::poll::errno());
            }
        }
        let chunk = poll::raw_alloc(CHUNK);
        if chunk.is_null() {
            return Err(ENOMEM);
        }
        let got = drain(&mut self.stdout, &mut self.out, chunk, p)
            .and_then(|()| drain(&mut self.stderr, &mut self.err, chunk, p));
        poll::raw_free(chunk);
        got
    }

    /// Ends the run early: kills the child, closes every end without
    /// draining it, and reaps the child; what it wrote is dropped.
    pub(crate) fn cancel(&mut self, p: &mut Poller) {
        if !self.reaped {
            // SAFETY: our child, not yet reaped, so the pid is still its.
            unsafe { kill(self.pid, SIGKILL) };
        }
        close_end(&mut self.stdin, p);
        close_end(&mut self.stdout, p);
        close_end(&mut self.stderr, p);
        while !self.reaped {
            let mut status = 0;
            // SAFETY: as above; a blocking wait, prompt after `SIGKILL`.
            let r = unsafe { waitpid(self.pid, &mut status, 0) };
            self.reaped = r == self.pid || crate::poll::errno() != EINTR;
        }
        // Without a watch there is no token of ours to clear; token 0
        // may be another task's.
        if let Some(w) = self.token.take() {
            p.take_ready(w);
        }
        self.free();
    }

    /// Lets go of what was read.
    pub(crate) fn free(&mut self) {
        self.out.free();
        self.err.free();
    }
}

/// Reads `*fd` into `buf` through `chunk` until it would block, closing
/// it at its end.
fn drain(fd: &mut i32, buf: &mut Grow<u8>, chunk: *mut u8, p: &mut Poller) -> Result<(), i32> {
    while *fd >= 0 {
        let n = poll::read_fd(*fd, chunk, CHUNK);
        match usize::try_from(n) {
            Ok(0) => close_end(fd, p),
            // SAFETY: `read` wrote `n` bytes to `chunk`.
            Ok(n) => buf.extend(unsafe { core::slice::from_raw_parts(chunk, n) }),
            Err(_) if poll::interrupted() => {}
            Err(_) if poll::try_again() => break,
            Err(_) => return Err(crate::poll::errno()),
        }
    }
    Ok(())
}

/// Closes each open descriptor of `fds`.
fn close_all(fds: &mut [i32]) {
    for fd in fds.iter_mut().filter(|fd| **fd >= 0) {
        // SAFETY: a descriptor made here, closed once.
        unsafe { close(*fd) };
        *fd = -1;
    }
}

#[cfg(not(test))]
mod entry {
    use super::{Fail, Run, Step};
    use crate::Str;
    use crate::chan::Wait;
    use crate::poll;
    use crate::sched::run::{Scope, agl_rt_sleep, block, blocked, internal};

    /// What `agl_rt_proc_run` writes: on 0, the status, stdout and
    /// stderr; on 2, the `proc.Error` variant (0 `NotFound`, 1 `Denied`,
    /// 2 `Failed`) and its text in `a`.
    #[repr(C)]
    pub struct ProcOut {
        code: i64,
        a: Str,
        b: Str,
    }

    /// The bytes of string or bytes value `s`.
    fn view<'a>(s: *const Str) -> &'a [u8] {
        // SAFETY: the emitted code passes a live value; its bytes stay
        // alive for the call, which holds it.
        unsafe {
            let s = &*s;
            match usize::try_from(s.len) {
                Ok(n) if n > 0 && !s.ptr.is_null() => {
                    core::slice::from_raw_parts(s.ptr.add(s.off as usize), n)
                }
                _ => &[],
            }
        }
    }

    /// `Proc.run(program, args:, stdin:)` under the real `Io` through
    /// `scope`, after its io point, at `site` (design 847): 0 with the
    /// output in `out`, 1 when `scope` was cancelled while it ran (the
    /// child killed and reaped, its output dropped, AR-40), 2 with the
    /// error in `out`. A broken poller stops the program (INV-11).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_proc_run(
        scope: *mut Scope,
        program: *const Str,
        args: *const *mut u8,
        stdin: *const Str,
        out: *mut ProcOut,
        site: i32,
    ) -> i32 {
        let Some(p) = poll::global() else {
            internal(b"the host poller could not be made")
        };
        // SAFETY: the emitted code passes a slot holding a live list.
        let l = unsafe { *args };
        let es = core::mem::size_of::<Str>();
        let argv = (0..crate::list::len(l)).map(|i| view(crate::list::at(l, es, i).cast()));
        let mut run = match Run::start(view(program), argv, view(stdin), p) {
            Ok(r) => r,
            Err(e) => return error(out, e, program),
        };
        loop {
            let Some(p) = poll::global() else {
                internal(b"the host poller could not be made")
            };
            if p.broken {
                run.cancel(p);
                internal(b"waiting on a program's pipes failed");
            }
            match run.step(p) {
                Ok(Step::Park(h)) => block(Wait::Host(h), scope, site),
                Ok(Step::Sleep(ns)) => {
                    // No reference to the poller is held across the switch.
                    if agl_rt_sleep(scope, ns) == 1 {
                        if let Some(p) = poll::global() {
                            run.cancel(p);
                        }
                        return 1;
                    }
                }
                Ok(Step::Done(status)) => {
                    // SAFETY: the emitted code passes a `ProcOut` slot.
                    unsafe {
                        (*out).code = status;
                        crate::str_of(&raw mut (*out).a, run.out.as_slice());
                        crate::str_of(&raw mut (*out).b, run.err.as_slice());
                    }
                    run.free();
                    return 0;
                }
                Err(e) => {
                    run.cancel(p);
                    return error(out, Fail::Os(e), program);
                }
            }
            if blocked(scope) {
                if let Some(p) = poll::global() {
                    run.cancel(p);
                }
                return 1;
            }
        }
    }

    /// Writes `e` to `out`: 2.
    fn error(out: *mut ProcOut, e: Fail, program: *const Str) -> i32 {
        let mut digits = [0u8; 24];
        let (code, text): (i64, &[u8]) = match e {
            Fail::NotFound => (0, view(program)),
            Fail::Denied => (1, view(program)),
            Fail::Nul => (2, b"argument holds a NUL byte"),
            Fail::Os(n) => {
                let at = crate::decimal(u64::from(n.unsigned_abs()), n < 0, &mut digits);
                (2, digits.get(at..).unwrap_or_default())
            }
        };
        // SAFETY: the emitted code passes a `ProcOut` slot.
        unsafe {
            (*out).code = code;
            if let Fail::Os(_) = e {
                let mut t = crate::grow::Grow::new();
                t.extend(b"os error ");
                t.extend(text);
                crate::str_of(&raw mut (*out).a, t.as_slice());
                t.free();
            } else {
                crate::str_of(&raw mut (*out).a, text);
            }
        }
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steps `run` to its end, waiting on the poller or sleeping between:
    /// the status, stdout, and how many backoffs it took.
    /// A lost wake or a child that never exits fails the test instead of
    /// hanging it.
    fn finish(mut run: Run, p: &mut Poller) -> (i64, Vec<u8>, usize) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut sleeps = 0;
        loop {
            assert!(
                std::time::Instant::now() < deadline,
                "the run ends within 30 s"
            );
            match run.step(p).unwrap() {
                Step::Park(h) => {
                    assert!(p.wait(Some(10_000_000_000)));
                    assert!(p.host_ready(h), "a parked run is woken within 10 s");
                }
                Step::Sleep(d) => {
                    sleeps += 1;
                    std::thread::sleep(std::time::Duration::from_nanos(d as u64));
                }
                Step::Done(st) => {
                    let out = run.out.as_slice().to_vec();
                    run.free();
                    return (st, out, sleeps);
                }
            }
        }
    }

    fn sh(script: &str, input: &[u8], p: &mut Poller) -> Run {
        let args = [b"-c".as_slice(), script.as_bytes()];
        Run::start(b"sh", args.iter().copied(), input, p).unwrap()
    }

    #[test]
    fn spawn_objects_fit_the_buffers_given_them() {
        // `init` writes the whole object and nothing past it.
        let mut a = Opaque([0xa5u8; os::ACTIONS_SIZE + 64]);
        let mut t = Opaque([0xa5u8; os::ATTR_SIZE + 64]);
        // SAFETY: room for each object and the guard after it.
        unsafe {
            assert_eq!(posix_spawn_file_actions_init(a.0.as_mut_ptr()), 0);
            assert_eq!(posix_spawnattr_init(t.0.as_mut_ptr()), 0);
        }
        assert!(a.0[os::ACTIONS_SIZE..].iter().all(|b| *b == 0xa5));
        assert!(t.0[os::ATTR_SIZE..].iter().all(|b| *b == 0xa5));
        // SAFETY: as initialised above.
        unsafe {
            posix_spawn_file_actions_destroy(a.0.as_mut_ptr());
            posix_spawnattr_destroy(t.0.as_mut_ptr());
        }
    }

    #[test]
    fn cat_gives_back_more_than_a_pipe_holds() {
        let mut p = Poller::new().unwrap();
        let data: Vec<u8> = (0..300_000_u32).map(|i| i as u8).collect();
        let run = Run::start(b"cat", [].iter().copied(), &data, &mut p).unwrap();
        let (st, out, _) = finish(run, &mut p);
        assert_eq!(st, 0);
        assert!(out == data);
    }

    #[test]
    fn a_child_that_never_reads_its_input_is_not_an_error() {
        let mut p = Poller::new().unwrap();
        let data = vec![b'x'; 1 << 20];
        let run = Run::start(b"true", [].iter().copied(), &data, &mut p).unwrap();
        assert_eq!(finish(run, &mut p).0, 0);
    }

    #[test]
    fn a_child_that_closes_its_streams_before_it_exits_is_waited_for() {
        let mut p = Poller::new().unwrap();
        let run = sh("exec >&- 2>&-; sleep 0.05; exit 3", b"", &mut p);
        let (st, _, sleeps) = finish(run, &mut p);
        assert_eq!(st, 3);
        assert!(sleeps >= 1, "the backoff path was taken");
    }

    #[test]
    fn a_cancelled_run_leaves_no_zombie() {
        let mut p = Poller::new().unwrap();
        let mut run = sh("sleep 10", b"", &mut p);
        assert!(matches!(run.step(&mut p), Ok(Step::Park(_))));
        let pid = run.pid;
        run.cancel(&mut p);
        let mut status = 0;
        // SAFETY: libc `waitpid` on a pid that was our child.
        let r = unsafe { waitpid(pid, &mut status, WNOHANG) };
        assert_eq!((r, crate::poll::errno()), (-1, 10), "ECHILD: reaped");
    }

    #[test]
    fn a_run_that_never_got_a_watch_leaves_token_0_ready() {
        use std::io::Write;
        use std::os::fd::AsRawFd;
        let (r, mut w) = std::io::pipe().unwrap();
        w.write_all(b"x").unwrap();
        let mut p = Poller::new().unwrap();
        let other = p.watch(r.as_raw_fd()).unwrap();
        assert_eq!(other, 0, "a fresh poller's first token");
        assert!(p.wait(Some(1_000_000_000)));
        assert!(p.ready(other));
        // What `start` cancels when `register` fails: a child, no watch.
        let mut child = std::process::Command::new("sh")
            .args(["-c", "sleep 10"])
            .spawn()
            .unwrap();
        let mut run = Run {
            pid: i32::try_from(child.id()).unwrap(),
            reaped: false,
            token: None,
            stdin: -1,
            stdout: -1,
            stderr: -1,
            input: null(),
            input_len: 0,
            written: 0,
            out: Grow::new(),
            err: Grow::new(),
            backoff: FIRST_BACKOFF,
        };
        run.cancel(&mut p);
        assert!(run.reaped);
        assert!(child.try_wait().is_err(), "ECHILD: `cancel` reaped it");
        assert!(p.take_ready(other), "the other task's wake survives");
    }

    #[test]
    fn errors_map_by_errno_and_nul_is_refused_first() {
        let mut p = Poller::new().unwrap();
        let mut err =
            |prog: &[u8], args: &[&[u8]]| Run::start(prog, args.iter().copied(), b"", &mut p).err();
        assert_eq!(err(b"no-such-agl-prog", &[]), Some(Fail::NotFound));
        assert_eq!(err(b"/", &[]), Some(Fail::Denied));
        assert_eq!(err(b"/etc/passwd/x", &[]), Some(Fail::Os(20)));
        assert_eq!(err(b"no-such-agl-prog", &[b"a\0b"]), Some(Fail::Nul));
    }

    #[test]
    fn a_signal_gives_128_and_its_number() {
        let mut p = Poller::new().unwrap();
        assert_eq!(finish(sh("kill -9 $$", b"", &mut p), &mut p).0, 137);
    }
}
