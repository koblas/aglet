//! `Console.read_line`'s standard input under the real `Io` (DOC-SPEC 13,
//! `Console`; design 844; `agl-interp` `host/stdin.rs`): the bytes read
//! and not yet returned, and how more are read. A FIFO, socket or
//! character device the poller accepts is read when it is ready (Fd);
//! anything else, a regular file included, on a helper thread (Helper).
//! Lines split as a stream's `read_line` does (ST-7); a bad UTF-8
//! sequence decodes as U+FFFD and a read error ends the input (decision
//! AR-20).

use crate::grow::Grow;
use crate::poll::{self, HostWait, Poller};
use core::ptr::null_mut;

/// The most one `read` asks for.
const CHUNK: usize = 64 * 1024;

pub(crate) struct Stdin {
    /// Bytes read and not yet returned.
    buf: Grow<u8>,
    mode: Mode,
    /// The end was read, or a read failed: sticky.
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
    End,
    /// Nothing yet: park on this, then step again.
    Park(HostWait),
    /// The poller failed, or no helper could start.
    Fail,
}

/// A helper job's record: moved in, the descriptor; handed back, the
/// bytes read (a libc block) and whether the input ended.
#[repr(C)]
struct ReadJob {
    fd: i32,
    end: bool,
    out: *mut u8,
    len: usize,
}

impl Stdin {
    /// The state over `fd`, in the mode its type gives: Fd for a FIFO,
    /// socket or character device `p` accepts, else Helper.
    pub(crate) fn open(fd: i32, p: &mut Poller) -> Stdin {
        if poll::pollable(fd) {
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

    /// One step of a read: a whole line into `line`, the end, or what to
    /// park on. Consumes a readiness token only to `read` once, and a
    /// finished job only to keep what it read.
    pub(crate) fn step(&mut self, p: &mut Poller, line: &mut Grow<u8>) -> Step {
        if p.broken {
            return Step::Fail;
        }
        loop {
            if self.split(line) {
                return Step::Line;
            }
            if self.eof {
                if self.buf.len() == 0 {
                    return Step::End;
                }
                lossy(self.buf.as_slice(), line);
                self.buf.truncate(0);
                return Step::Line;
            }
            match self.mode {
                Mode::Fd { fd, watch } => {
                    if p.take_ready(watch) {
                        self.fill(fd);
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
                    unsafe {
                        let (out, len) = ((*job).out, (*job).len);
                        if !out.is_null() {
                            self.buf.extend(core::slice::from_raw_parts(out, len));
                        }
                        self.eof |= (*job).end;
                        poll::raw_free(out);
                    }
                    poll::raw_free(rec);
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
    /// step re-arms and parks. Any other error ends the input (AR-20).
    fn fill(&mut self, fd: i32) {
        let chunk = poll::raw_alloc(CHUNK);
        if chunk.is_null() {
            self.eof = true;
            return;
        }
        let n = poll::read_fd(fd, chunk, CHUNK);
        match usize::try_from(n) {
            Ok(0) => self.eof = true,
            // SAFETY: the read filled `n` bytes of `chunk`.
            Ok(n) => self
                .buf
                .extend(unsafe { core::slice::from_raw_parts(chunk, n) }),
            Err(_) => self.eof |= !poll::try_again(),
        }
        poll::raw_free(chunk);
    }

    /// Moves the first whole line of `buf`, without its `\n` or `\r\n`,
    /// into `line`, decoded: whether there was one.
    fn split(&mut self, line: &mut Grow<u8>) -> bool {
        let b = self.buf.as_slice();
        let Some(at) = b.iter().position(|c| *c == b'\n') else {
            return false;
        };
        let mut end = at;
        if at > 0 && b.get(at - 1) == Some(&b'\r') {
            end -= 1;
        }
        lossy(b.get(..end).unwrap_or_default(), line);
        let rest = b.len() - at - 1;
        self.buf.as_mut_slice().copy_within(at + 1.., 0);
        self.buf.truncate(rest);
        true
    }
}

/// `bytes` onto `out` as UTF-8, one U+FFFD for each bad sequence, as
/// `String::from_utf8_lossy` gives `agl run` (BK-4).
fn lossy(bytes: &[u8], out: &mut Grow<u8>) {
    for chunk in bytes.utf8_chunks() {
        out.extend(chunk.valid().as_bytes());
        if !chunk.invalid().is_empty() {
            out.extend("\u{FFFD}".as_bytes());
        }
    }
}

/// A helper job: reads its descriptor until a `\n` or the end into a
/// libc block, and records what it read in its record. A read error
/// ends the input.
extern "C" fn read_job(p: *mut u8) {
    let job = p.cast::<ReadJob>();
    // SAFETY: the record `step` submitted, this thread's alone.
    let fd = unsafe { (*job).fd };
    let (mut out, mut len, mut cap, mut end) = (null_mut::<u8>(), 0usize, 0usize, false);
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
            end = true;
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
    }
}

#[cfg(not(test))]
mod entry {
    use super::{Grow, Stdin, Step};
    use crate::Str;
    use crate::chan::Wait;
    use crate::poll;
    use crate::sched::run::{Scope, block, blocked, internal};
    use core::ptr::null_mut;
    use core::sync::atomic::{AtomicPtr, Ordering};

    static STDIN: AtomicPtr<Stdin> = AtomicPtr::new(null_mut());

    /// The process's standard input, opened on the first read.
    fn stdin<'a>(p: &mut poll::Poller) -> &'a mut Stdin {
        let mut s = STDIN.load(Ordering::Relaxed);
        if s.is_null() {
            s = crate::sys::alloc(core::mem::size_of::<Stdin>()).cast();
            // SAFETY: a fresh block the size of a `Stdin`.
            unsafe { s.write(Stdin::open(0, p)) };
            STDIN.store(s, Ordering::Relaxed);
        }
        // SAFETY: made above; the worker alone uses it, and no reference
        // is held across a switch.
        unsafe { &mut *s }
    }

    /// `Console.read_line` under the real `Io` through `scope`, after its
    /// io point, at `site` (design 844): 0 with the line written to `out`
    /// as a new string, 3 at the end of input, 1 when `scope` was
    /// cancelled while it waited, which consumes nothing (AR-19). A
    /// poller that cannot be made or fails stops the program (INV-11).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_console_read_line(scope: *mut Scope, out: *mut Str, site: i32) -> i32 {
        crate::sys::put_str(out, core::ptr::null(), 0);
        let mut line = Grow::new();
        loop {
            let Some(p) = poll::global() else {
                internal(b"the host poller could not be made")
            };
            match stdin(p).step(p, &mut line) {
                Step::Line => {
                    crate::str_of(out, line.as_slice());
                    line.free();
                    return 0;
                }
                Step::End => return 3,
                Step::Fail => internal(b"waiting on standard input failed"),
                Step::Park(h) => {
                    block(Wait::Host(h), scope, site);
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

    /// Steps until a line or the end, waiting on the poller between.
    fn next(s: &mut Stdin, p: &mut Poller) -> Option<String> {
        let mut line = Grow::new();
        loop {
            match s.step(p, &mut line) {
                Step::Park(_) => assert!(p.wait(Some(10_000_000_000))),
                Step::Line => return Some(String::from_utf8(line.as_slice().to_vec()).unwrap()),
                Step::End => return None,
                Step::Fail => panic!("the poller failed"),
            }
        }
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
        assert_eq!(next(&mut s, &mut p), some("\u{FFFD}x"));
        assert_eq!(next(&mut s, &mut p), None);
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

    // A failed read is a lasting end of input (AR-20): a directory as
    // standard input, whose read fails with `EISDIR`.
    #[test]
    fn a_directory_as_stdin_is_a_failed_read_and_a_lasting_end() {
        let mut p = Poller::new().unwrap();
        let dir = std::fs::File::open("/").unwrap();
        let mut s = Stdin::open(dir.as_raw_fd(), &mut p);
        assert!(matches!(s.mode, Mode::Helper { .. }));
        assert_eq!(next(&mut s, &mut p), None);
        // At once, with no new job.
        assert_eq!(s.step(&mut p, &mut Grow::new()), Step::End);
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
