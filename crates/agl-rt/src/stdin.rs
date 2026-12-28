//! `Console.read_line`'s standard input under the real `Io` (DOC-SPEC 13,
//! `Console`; design 844; `agl-interp` `host/stdin.rs`): the bytes read
//! and not yet returned, and how more are read. A FIFO, socket or
//! character device the poller accepts is read when it is ready (Fd);
//! anything else, a regular file included, on a helper thread (Helper).
//! Lines split as a stream's `read_line` does (ST-7); a line that is not
//! UTF-8 is consumed and reported, and a failed read drops the bytes
//! gathered for the line and is reported, leaving no other state (ruling
//! #867, decision AR-49). A closed descriptor is the end.

use crate::grow::Grow;
use crate::poll::{self, HostWait, Poller};
use core::ptr::null_mut;

/// The most one `read` asks for.
const CHUNK: usize = 64 * 1024;

pub(crate) struct Stdin {
    /// Bytes read and not yet returned.
    buf: Grow<u8>,
    mode: Mode,
    /// The end was read: sticky.
    eof: bool,
}

#[derive(Clone, Copy)]
enum Mode {
    Fd {
        fd: i32,
        watch: u32,
    },
    /// Job `pending` reads `fd` while it runs; nothing else does.
    Helper {
        fd: i32,
        pending: Option<u64>,
    },
}

/// What one step of `read_line` gives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Step {
    /// The caller's line buffer holds a whole line, decoded.
    Line,
    /// A line, or a last part, that is not UTF-8: consumed.
    Bad,
    /// A read failed: the bytes gathered for the line are dropped.
    Failed,
    End,
    /// Nothing yet: park on this, then step again.
    Park(HostWait),
    /// The poller failed, or no helper could start.
    Fail,
}

/// A helper job's record: moved in, the descriptor; handed back, the
/// bytes read (a libc block), whether the input ended and whether a read
/// failed.
#[repr(C)]
struct ReadJob {
    fd: i32,
    end: bool,
    failed: bool,
    out: *mut u8,
    len: usize,
}

impl Stdin {
    /// The state over `fd`, in the mode its type gives: the end when `fd`
    /// is closed, Fd for a FIFO, socket or character device `p` accepts,
    /// else Helper.
    pub(crate) fn open(fd: i32, p: &mut Poller) -> Stdin {
        if !poll::is_open(fd) {
            Stdin::ended()
        } else if poll::pollable(fd) {
            Stdin::fd(fd, p)
        } else {
            Stdin::helper(fd)
        }
    }

    /// Fd mode over `fd`, or Helper when the poller refuses it.
    pub(crate) fn fd(fd: i32, p: &mut Poller) -> Stdin {
        let mode = match p.watch(fd) {
            Some(watch) => Mode::Fd { fd, watch },
            None => Mode::Helper { fd, pending: None },
        };
        Stdin {
            buf: Grow::new(),
            mode,
            eof: false,
        }
    }

    pub(crate) fn helper(fd: i32) -> Stdin {
        Stdin {
            buf: Grow::new(),
            mode: Mode::Helper { fd, pending: None },
            eof: false,
        }
    }

    /// No standard input to read (descriptor 0 is closed): the end.
    pub(crate) fn ended() -> Stdin {
        Stdin {
            buf: Grow::new(),
            mode: Mode::Helper {
                fd: -1,
                pending: None,
            },
            eof: true,
        }
    }

    /// One step of a read: a whole line into `line`, a line that is not
    /// UTF-8, a failed read, the end, or what to park on. Consumes a
    /// readiness token only to `read` once, and a finished job only to
    /// keep what it read.
    pub(crate) fn step(&mut self, p: &mut Poller, line: &mut Grow<u8>) -> Step {
        // The program has one, which every task that reads a line uses. The
        // hand-over of a job is not made then, nor is `read_job` checked.
        let _mine = crate::races::mine();
        if p.broken {
            return Step::Fail;
        }
        loop {
            if let Some(s) = self.split(line) {
                return s;
            }
            if self.eof {
                if self.buf.len() == 0 {
                    return Step::End;
                }
                let s = decode(self.buf.as_slice(), line);
                self.buf.truncate(0);
                return s;
            }
            match self.mode {
                Mode::Fd { fd, watch } => {
                    if p.take_ready(watch) {
                        if self.fill(fd) {
                            self.buf.truncate(0);
                            return Step::Failed;
                        }
                        continue;
                    }
                    if !p.rearm(watch) {
                        return Step::Fail;
                    }
                    return Step::Park(HostWait::Fd(watch));
                }
                Mode::Helper {
                    fd,
                    pending: Some(j),
                } => {
                    let Some(rec) = p.take(j) else {
                        return Step::Park(HostWait::Job(j));
                    };
                    self.mode = Mode::Helper { fd, pending: None };
                    let job = rec.cast::<ReadJob>();
                    // SAFETY: the record this job was submitted with,
                    // handed back; `out` holds `len` bytes or is null.
                    let failed = unsafe {
                        let (out, len, failed) = ((*job).out, (*job).len, (*job).failed);
                        if !out.is_null() && !failed {
                            self.buf.extend(core::slice::from_raw_parts(out, len));
                        }
                        self.eof |= (*job).end && !failed;
                        poll::raw_free(out);
                        failed
                    };
                    poll::raw_free(rec);
                    if failed {
                        self.buf.truncate(0);
                        return Step::Failed;
                    }
                }
                Mode::Helper { fd, pending: None } => {
                    let rec = poll::raw_alloc(core::mem::size_of::<ReadJob>()).cast::<ReadJob>();
                    if rec.is_null() {
                        return Step::Fail;
                    }
                    // SAFETY: a fresh block the size of a `ReadJob`.
                    unsafe {
                        rec.write(ReadJob {
                            fd,
                            end: false,
                            failed: false,
                            out: null_mut(),
                            len: 0,
                        });
                    }
                    let Some(j) = p.submit(read_job, rec.cast()) else {
                        poll::raw_free(rec.cast());
                        return Step::Fail;
                    };
                    self.mode = Mode::Helper {
                        fd,
                        pending: Some(j),
                    };
                    return Step::Park(HostWait::Job(j));
                }
            }
        }
    }

    /// One `read` of `fd` onto `buf`. An interrupted read, or one that
    /// finds nothing (another reader of an inherited non-blocking
    /// descriptor took it), reads nothing: the token is spent, so the next
    /// step re-arms and parks. Any other error fails the read (AR-49):
    /// whether it did.
    fn fill(&mut self, fd: i32) -> bool {
        let chunk = poll::raw_alloc(CHUNK);
        if chunk.is_null() {
            self.eof = true;
            return false;
        }
        let n = poll::read_fd(fd, chunk, CHUNK);
        let failed = match usize::try_from(n) {
            Ok(0) => {
                self.eof = true;
                false
            }
            Ok(n) => {
                // SAFETY: the read filled `n` bytes of `chunk`.
                self.buf
                    .extend(unsafe { core::slice::from_raw_parts(chunk, n) });
                false
            }
            Err(_) => !poll::try_again(),
        };
        poll::raw_free(chunk);
        failed
    }

    /// Moves the first whole line of `buf`, without its `\n` or `\r\n`,
    /// into `line` as [`decode`] does: its step, or `None` when there is
    /// no whole line.
    fn split(&mut self, line: &mut Grow<u8>) -> Option<Step> {
        let b = self.buf.as_slice();
        let at = b.iter().position(|c| *c == b'\n')?;
        let mut end = at;
        if at > 0 && b.get(at - 1) == Some(&b'\r') {
            end -= 1;
        }
        let s = decode(b.get(..end).unwrap_or_default(), line);
        let rest = b.len() - at - 1;
        self.buf.as_mut_slice().copy_within(at + 1.., 0);
        self.buf.truncate(rest);
        Some(s)
    }
}

/// `bytes` onto `out` and `Line` when they are UTF-8, else `Bad` with
/// `out` untouched: strict, as `String::from_utf8` gives `agl run`.
fn decode(bytes: &[u8], out: &mut Grow<u8>) -> Step {
    if core::str::from_utf8(bytes).is_err() {
        return Step::Bad;
    }
    out.extend(bytes);
    Step::Line
}

/// A helper job: reads its descriptor until a `\n`, the end or a failed
/// read into a libc block, and records what it read in its record.
extern "C" fn read_job(p: *mut u8) {
    let job = p.cast::<ReadJob>();
    // SAFETY: the record `step` submitted, this thread's alone.
    let fd = unsafe { (*job).fd };
    let (mut out, mut len, mut cap, mut end) = (null_mut::<u8>(), 0usize, 0usize, false);
    let mut failed = false;
    loop {
        if len == cap {
            let more = cap.saturating_mul(2).max(CHUNK);
            let q = if out.is_null() {
                poll::raw_alloc(more)
            } else {
                poll::raw_grow(out, more)
            };
            if q.is_null() {
                end = true;
                break;
            }
            (out, cap) = (q, more);
        }
        // SAFETY: `out` holds `cap` bytes.
        let n = poll::read_fd(fd, unsafe { out.add(len) }, cap - len);
        let Ok(n) = usize::try_from(n) else {
            if poll::interrupted() {
                continue;
            }
            failed = true;
            break;
        };
        if n == 0 {
            end = true;
            break;
        }
        // SAFETY: the read filled these `n` bytes.
        let seen = unsafe { core::slice::from_raw_parts(out.add(len), n) }.contains(&b'\n');
        len += n;
        if seen {
            break;
        }
    }
    // SAFETY: as above.
    unsafe {
        (*job).out = out;
        (*job).len = len;
        (*job).end = end;
        (*job).failed = failed;
    }
}

#[cfg(not(test))]
pub(crate) mod entry {
    use super::{Grow, Stdin, Step};
    use crate::Str;
    use crate::chan::Wait;
    use crate::poll;
    use crate::sched::run::{Scope, block, blocked, internal, lock};
    use core::ptr::null_mut;
    use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

    static STDIN: AtomicPtr<Stdin> = AtomicPtr::new(null_mut());

    /// Descriptor 0 was closed when the process started.
    static CLOSED: AtomicBool = AtomicBool::new(false);

    /// Notes whether descriptor 0 is closed, before anything can open a
    /// descriptor that would take its number: a read then reads the end,
    /// never the poller's or a file's descriptor.
    pub(crate) fn at_start() {
        CLOSED.store(!poll::is_open(0), Ordering::Relaxed);
    }

    /// The process's standard input, opened on the first read.
    fn stdin<'a>(p: &mut poll::Poller) -> &'a mut Stdin {
        let mut s = STDIN.load(Ordering::Relaxed);
        if s.is_null() {
            s = crate::sys::alloc(core::mem::size_of::<Stdin>()).cast();
            let opened = if CLOSED.load(Ordering::Relaxed) {
                Stdin::ended()
            } else {
                Stdin::open(0, p)
            };
            // SAFETY: a fresh block the size of a `Stdin`.
            unsafe { s.write(opened) };
            STDIN.store(s, Ordering::Relaxed);
        }
        // SAFETY: made above; the scheduler's lock, which gave `p`, guards it,
        // and no reference is held across a switch.
        unsafe { &mut *s }
    }

    /// `Console.read_line` under the real `Io` through `scope`, after its
    /// io point, at `site` (design 844): 0 with the line written to `out`
    /// as a new string, 3 at the end of input, 1 when `scope` was
    /// cancelled while it waited, which consumes nothing (AR-19), 4 for a
    /// line that is not UTF-8 and 5 for a failed read (ruling #867). A
    /// poller that cannot be made or fails stops the program (INV-11).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_console_read_line(scope: *mut Scope, out: *mut Str, site: i32) -> i32 {
        crate::sys::put_str(out, core::ptr::null(), 0);
        let mut line = Grow::new();
        let mut w = lock();
        loop {
            // A step and the park after it are one hold: between them another
            // reader could take the job or the readiness this one waits for.
            let p = w.host();
            match stdin(p).step(p, &mut line) {
                Step::Line => {
                    drop(w);
                    crate::str_of(out, line.as_slice());
                    line.free();
                    return 0;
                }
                Step::End => return 3,
                Step::Bad => return 4,
                Step::Failed => return 5,
                Step::Fail => internal(b"waiting on standard input failed"),
                Step::Park(h) => {
                    w = block(w, Wait::Host(h), scope, site);
                    if blocked(scope) {
                        return 1;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::AsRawFd;

    /// Steps until anything but a park, waiting on the poller between.
    fn settle(s: &mut Stdin, p: &mut Poller, line: &mut Grow<u8>) -> Step {
        loop {
            match s.step(p, line) {
                Step::Park(_) => assert!(p.wait(Some(10_000_000_000))),
                done => return done,
            }
        }
    }

    /// Steps until a line or the end, waiting on the poller between.
    fn next(s: &mut Stdin, p: &mut Poller) -> Option<String> {
        let mut line = Grow::new();
        match settle(s, p, &mut line) {
            Step::Line => Some(String::from_utf8(line.as_slice().to_vec()).unwrap()),
            Step::End => None,
            other => panic!("not a line or the end: {other:?}"),
        }
    }

    /// Steps until anything but a park; the line, if any, is dropped.
    fn next_step(s: &mut Stdin, p: &mut Poller) -> Step {
        settle(s, p, &mut Grow::new())
    }

    fn some(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn a_pipe_is_read_in_fd_mode_as_it_becomes_ready() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = std::io::pipe().unwrap();
        let mut s = Stdin::open(r.as_raw_fd(), &mut p);
        assert!(matches!(s.mode, Mode::Fd { .. }));
        let mut line = Grow::new();
        assert!(matches!(
            s.step(&mut p, &mut line),
            Step::Park(HostWait::Fd(_))
        ));
        w.write_all(b"a\nb\r\nc").unwrap();
        assert_eq!(next(&mut s, &mut p), some("a"));
        assert_eq!(next(&mut s, &mut p), some("b"));
        drop(w);
        assert_eq!(next(&mut s, &mut p), some("c"));
        assert_eq!(next(&mut s, &mut p), None);
        assert_eq!(next(&mut s, &mut p), None);
    }

    #[test]
    fn a_line_longer_than_one_read_is_found_by_the_level_check() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = std::io::pipe().unwrap();
        let mut s = Stdin::fd(r.as_raw_fd(), &mut p);
        let long = "x".repeat(CHUNK + 10);
        let writer = std::thread::spawn(move || {
            w.write_all(long.as_bytes()).unwrap();
            w.write_all(b"\n").unwrap();
            w
        });
        // The first read leaves bytes in the pipe; only the rearm before
        // the next park reports them under edge triggering.
        assert_eq!(next(&mut s, &mut p).map(|l| l.len()), Some(CHUNK + 10));
        drop(writer.join().unwrap());
    }

    #[test]
    fn a_regular_file_is_read_on_a_helper_thread() {
        let mut p = Poller::new().unwrap();
        let path = std::env::temp_dir().join(format!("agl-rt-stdin-{}", std::process::id()));
        std::fs::write(&path, b"one\n\xFFx\n").unwrap();
        let f = std::fs::File::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let mut s = Stdin::open(f.as_raw_fd(), &mut p);
        assert!(matches!(s.mode, Mode::Helper { .. }));
        assert_eq!(next(&mut s, &mut p), some("one"));
        assert_eq!(next_step(&mut s, &mut p), Step::Bad);
        assert_eq!(next(&mut s, &mut p), None);
    }

    // A line that is not UTF-8 is consumed: the next line reads, and a
    // bad last part is `Bad` too, then the end.
    #[test]
    fn a_bad_line_is_consumed_and_the_next_one_reads() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = std::io::pipe().unwrap();
        let mut s = Stdin::open(r.as_raw_fd(), &mut p);
        w.write_all(b"\xFFx\nok\n\xFE").unwrap();
        drop(w);
        assert_eq!(next_step(&mut s, &mut p), Step::Bad);
        assert_eq!(next(&mut s, &mut p), some("ok"));
        assert_eq!(next_step(&mut s, &mut p), Step::Bad);
        assert_eq!(next(&mut s, &mut p), None);
    }

    // A failed read drops the bytes gathered for the line and leaves no
    // other state: the next read reads again (AR-49).
    #[test]
    fn a_failed_read_drops_the_partial_line_and_the_next_read_works() {
        let mut p = Poller::new().unwrap();
        let dir = std::fs::File::open("/").unwrap();
        let mut s = Stdin::helper(dir.as_raw_fd());
        s.buf.extend(b"part");
        assert_eq!(next_step(&mut s, &mut p), Step::Failed);
        assert_eq!(s.buf.len(), 0);
        let (r, mut w) = std::io::pipe().unwrap();
        s.mode = Mode::Helper {
            fd: r.as_raw_fd(),
            pending: None,
        };
        w.write_all(b"next\n").unwrap();
        assert_eq!(next(&mut s, &mut p), some("next"));
    }

    // Fd mode: a read that fails with anything but `EINTR` or `EAGAIN` is
    // `Failed`, and drops the partial line. The watch is a pipe's, made
    // ready by a write; the read is a directory's, which fails.
    #[test]
    fn a_failed_read_in_fd_mode_is_failed() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = std::io::pipe().unwrap();
        let dir = std::fs::File::open("/").unwrap();
        let watch = p.watch(r.as_raw_fd()).unwrap();
        let mut s = Stdin {
            buf: Grow::new(),
            mode: Mode::Fd {
                fd: dir.as_raw_fd(),
                watch,
            },
            eof: false,
        };
        s.buf.extend(b"part");
        w.write_all(b"x").unwrap();
        assert_eq!(next_step(&mut s, &mut p), Step::Failed);
        assert_eq!(s.buf.len(), 0);
        assert!(!s.eof);
        // The next call reads again (AR-49): with the read now the pipe's,
        // its `x` and a further write make a line.
        if let Mode::Fd { fd, .. } = &mut s.mode {
            *fd = r.as_raw_fd();
        }
        w.write_all(b"y\n").unwrap();
        assert_eq!(next(&mut s, &mut p), some("xy"));
    }

    // A job left pending by a cancelled read (AR-19) that comes back with
    // an error gives `Failed` to the read that adopts it.
    #[test]
    fn an_adopted_job_that_failed_gives_failed() {
        let mut p = Poller::new().unwrap();
        let dir = std::fs::File::open("/").unwrap();
        let mut s = Stdin::helper(dir.as_raw_fd());
        let Step::Park(HostWait::Job(j)) = s.step(&mut p, &mut Grow::new()) else {
            panic!("no job")
        };
        while !p.finished(j) {
            assert!(p.wait(Some(10_000_000_000)));
        }
        assert_eq!(s.step(&mut p, &mut Grow::new()), Step::Failed);
    }

    // A closed descriptor is the end every time, with no read.
    #[test]
    fn a_closed_stdin_is_the_end_every_time() {
        let mut p = Poller::new().unwrap();
        assert!(!poll::is_open(1 << 20));
        let mut s = Stdin::open(1 << 20, &mut p);
        assert_eq!(s.step(&mut p, &mut Grow::new()), Step::End);
        assert_eq!(s.step(&mut p, &mut Grow::new()), Step::End);
    }

    #[test]
    fn a_pending_job_is_adopted_by_the_next_read() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = std::io::pipe().unwrap();
        let mut s = Stdin::helper(r.as_raw_fd());
        let mut line = Grow::new();
        let Step::Park(HostWait::Job(j)) = s.step(&mut p, &mut line) else {
            panic!("no job")
        };
        // The read is cut short here: nothing consumed, the job stays.
        w.write_all(b"kept\n").unwrap();
        while !p.finished(j) {
            assert!(p.wait(Some(10_000_000_000)));
        }
        assert_eq!(s.step(&mut p, &mut line), Step::Line);
        assert_eq!(line.as_slice(), b"kept");
        let Step::Park(HostWait::Job(k)) = s.step(&mut p, &mut Grow::new()) else {
            panic!("no job")
        };
        assert_ne!(j, k);
        drop(w);
        assert_eq!(next(&mut s, &mut p), None);
    }

    #[test]
    fn a_cancelled_fd_wait_keeps_its_token_for_the_next_read() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = std::io::pipe().unwrap();
        let mut s = Stdin::fd(r.as_raw_fd(), &mut p);
        assert!(matches!(s.step(&mut p, &mut Grow::new()), Step::Park(_)));
        w.write_all(b"z\n").unwrap();
        assert!(p.wait(Some(10_000_000_000)));
        // A cancelled waiter returns without stepping; the next read
        // takes the token.
        assert_eq!(next(&mut s, &mut p), some("z"));
    }

    // A failed read is not the end (AR-49): a directory as standard
    // input, whose read fails with `EISDIR`, fails every read.
    #[test]
    fn a_directory_as_stdin_fails_every_read() {
        let mut p = Poller::new().unwrap();
        let dir = std::fs::File::open("/").unwrap();
        let mut s = Stdin::open(dir.as_raw_fd(), &mut p);
        assert!(matches!(s.mode, Mode::Helper { .. }));
        assert_eq!(next_step(&mut s, &mut p), Step::Failed);
        assert_eq!(next_step(&mut s, &mut p), Step::Failed);
    }

    // A failed wait wakes every host waiter, and its read stops the run.
    #[test]
    fn a_broken_poller_fails_the_read() {
        let mut p = Poller::new().unwrap();
        let (r, _w) = std::io::pipe().unwrap();
        let mut s = Stdin::open(r.as_raw_fd(), &mut p);
        p.broken = true;
        assert_eq!(s.step(&mut p, &mut Grow::new()), Step::Fail);
    }

    // An inherited non-blocking descriptor another process also reads:
    // a token whose bytes are gone parks again rather than ending.
    #[test]
    fn a_read_that_finds_nothing_after_a_token_parks_again() {
        use std::io::Read;
        let mut p = Poller::new().unwrap();
        let (a, mut peer) = std::os::unix::net::UnixStream::pair().unwrap();
        a.set_nonblocking(true).unwrap();
        let mut other = a.try_clone().unwrap();
        let mut s = Stdin::open(a.as_raw_fd(), &mut p);
        assert!(matches!(s.mode, Mode::Fd { .. }));
        assert!(matches!(s.step(&mut p, &mut Grow::new()), Step::Park(_)));
        peer.write_all(b"a").unwrap();
        assert!(p.wait(Some(10_000_000_000)));
        let mut one = [0u8; 1];
        other.read_exact(&mut one).unwrap();
        assert!(matches!(s.step(&mut p, &mut Grow::new()), Step::Park(_)));
        peer.write_all(b"b\n").unwrap();
        assert_eq!(next(&mut s, &mut p), some("b"));
    }
}
