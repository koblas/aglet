//! `Console.read_line`'s standard input under the real `Io` (DOC-SPEC 13,
//! `Console`; design 844): the bytes read and not yet returned, and how
//! more are read. A pipe, socket or terminal the poller accepts is read
//! when it is ready (Fd); anything else, a regular file included, on a
//! helper thread (Helper). Lines split as a stream's `read_line` does
//! (ST-7); a line that is not UTF-8 is consumed and reported, and a failed
//! read drops the bytes gathered for the line and is reported, leaving no
//! other state (ruling #867, decision AR-49).

use super::poll::{Done, JobId, Poller, Watch};
use crate::sched::HostWait;
use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileTypeExt;

/// The most one `read` asks for.
const CHUNK: usize = 64 * 1024;

#[derive(Debug)]
pub(crate) struct Stdin {
    /// Bytes read and not yet returned.
    buf: Vec<u8>,
    mode: Mode,
    /// The end was read: sticky.
    eof: bool,
}

#[derive(Debug)]
enum Mode {
    Fd {
        file: File,
        watch: Watch,
    },
    /// `reader` is away while job `pending` reads from it.
    Helper {
        reader: Option<File>,
        pending: Option<JobId>,
    },
}

/// What one step of `read_line` gives.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Line(String),
    /// A line, or a last part, that is not UTF-8: consumed.
    Bad,
    /// A read failed: the bytes gathered for the line are dropped.
    Failed,
    End,
    /// Nothing yet: park on this, then step again.
    Park(HostWait),
}

/// How a helper job's reading stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// It read a `\n`.
    Line,
    End,
    Failed,
}

/// What a helper job hands back: the reader, the bytes it read, and why
/// it stopped.
type Read1 = (File, Vec<u8>, Stop);

impl Stdin {
    /// The state over `file`, in the mode its type gives (design 844):
    /// Fd for a FIFO, socket or character device `poller` accepts, else
    /// Helper.
    pub(crate) fn open(file: File, poller: &mut Poller) -> Stdin {
        let pollable = file.metadata().is_ok_and(|m| {
            let t = m.file_type();
            t.is_fifo() || t.is_socket() || t.is_char_device()
        });
        if pollable {
            Stdin::fd(file, poller)
        } else {
            Stdin::helper(file)
        }
    }

    /// Fd mode over `file`, or Helper when the poller refuses it.
    pub(crate) fn fd(file: File, poller: &mut Poller) -> Stdin {
        let mode = match poller.watch(file.as_raw_fd(), mio::Interest::READABLE) {
            Ok(watch) => Mode::Fd { file, watch },
            Err(_) => Mode::Helper {
                reader: Some(file),
                pending: None,
            },
        };
        Stdin {
            buf: Vec::new(),
            mode,
            eof: false,
        }
    }

    /// No standard input to read (descriptor 0 is closed): the end.
    pub(crate) fn ended() -> Stdin {
        Stdin {
            buf: Vec::new(),
            mode: Mode::Helper {
                reader: None,
                pending: None,
            },
            eof: true,
        }
    }

    pub(crate) fn helper(file: File) -> Stdin {
        Stdin {
            buf: Vec::new(),
            mode: Mode::Helper {
                reader: Some(file),
                pending: None,
            },
            eof: false,
        }
    }

    /// One step of a read: a whole line, a line that is not UTF-8, a
    /// failed read, the end, or what to park on. Consumes a readiness
    /// token only to `read` once, and a finished job's value only to keep
    /// what it read. `Err` when the poller fails.
    pub(crate) fn step(&mut self, poller: &mut Poller) -> std::io::Result<Step> {
        loop {
            if let Some(line) = self.split() {
                return Ok(decode(line));
            }
            if self.eof {
                if self.buf.is_empty() {
                    return Ok(Step::End);
                }
                return Ok(decode(std::mem::take(&mut self.buf)));
            }
            match &mut self.mode {
                Mode::Fd { file, watch } => {
                    if poller.take_ready(*watch) {
                        let mut chunk = vec![0; CHUNK];
                        // An interrupted read, or one that finds nothing
                        // (another reader of an inherited non-blocking
                        // descriptor took it), reads nothing: the token is
                        // spent, so the next round re-arms and parks. Any
                        // other error fails this read (AR-49).
                        match file.read(&mut chunk) {
                            Ok(0) => self.eof = true,
                            Ok(n) => self.buf.extend(chunk.iter().take(n)),
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    std::io::ErrorKind::Interrupted
                                        | std::io::ErrorKind::WouldBlock
                                ) => {}
                            Err(_) => {
                                self.buf.clear();
                                return Ok(Step::Failed);
                            }
                        }
                        continue;
                    }
                    poller.rearm(*watch)?;
                    return Ok(Step::Park(HostWait::Fd(*watch)));
                }
                Mode::Helper { reader, pending } => {
                    if let Some(j) = *pending {
                        let Some(done) = poller.take(j) else {
                            return Ok(Step::Park(HostWait::Job(j)));
                        };
                        *pending = None;
                        let Ok(got) = done.downcast::<Read1>() else {
                            return Err(std::io::Error::other("a job handed back a stranger"));
                        };
                        let (file, bytes, stop) = *got;
                        *reader = Some(file);
                        if stop == Stop::Failed {
                            self.buf.clear();
                            return Ok(Step::Failed);
                        }
                        self.buf.extend(bytes);
                        self.eof |= stop == Stop::End;
                        continue;
                    }
                    let Some(file) = reader.take() else {
                        return Err(std::io::Error::other("standard input's reader is gone"));
                    };
                    let j = poller.submit(move || -> Done { Box::new(read_one_line(file)) })?;
                    *pending = Some(j);
                    return Ok(Step::Park(HostWait::Job(j)));
                }
            }
        }
    }

    /// The first whole line of `buf`, taken off without its `\n` or
    /// `\r\n`.
    fn split(&mut self) -> Option<Vec<u8>> {
        let at = self.buf.iter().position(|b| *b == b'\n')?;
        let mut line: Vec<u8> = self.buf.drain(..=at).collect();
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Some(line)
    }
}

/// `line` as a `Line` when it is UTF-8, else `Bad`: strict, no U+FFFD.
fn decode(line: Vec<u8>) -> Step {
    match String::from_utf8(line) {
        Ok(s) => Step::Line(s),
        Err(_) => Step::Bad,
    }
}

/// A helper job: reads from `file` until a `\n`, the end or a failed
/// read, and hands the reader back with what it read.
fn read_one_line(mut file: File) -> Read1 {
    let mut got = Vec::new();
    let mut chunk = vec![0; CHUNK];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return (file, got, Stop::End),
            Ok(n) => {
                let part = chunk.iter().take(n);
                let line = part.clone().any(|b| *b == b'\n');
                got.extend(part);
                if line {
                    return (file, got, Stop::Line);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return (file, got, Stop::Failed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::Duration;

    /// Steps until a line or the end, waiting on the poller between.
    fn next(s: &mut Stdin, p: &mut Poller) -> Step {
        loop {
            match s.step(p).unwrap() {
                Step::Park(_) => p.wait(Some(Duration::from_secs(10))).unwrap(),
                done => return done,
            }
        }
    }

    fn pipe_file() -> (File, std::io::PipeWriter) {
        let (r, w) = std::io::pipe().unwrap();
        (File::from(std::os::fd::OwnedFd::from(r)), w)
    }

    fn line(s: &str) -> Step {
        Step::Line(s.to_string())
    }

    #[test]
    fn a_pipe_is_read_in_fd_mode_as_it_becomes_ready() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = pipe_file();
        let mut s = Stdin::open(r, &mut p);
        assert!(matches!(s.mode, Mode::Fd { .. }));
        assert!(matches!(
            s.step(&mut p).unwrap(),
            Step::Park(HostWait::Fd(_))
        ));
        w.write_all(b"a\nb\r\nc").unwrap();
        assert_eq!(next(&mut s, &mut p), line("a"));
        assert_eq!(next(&mut s, &mut p), line("b"));
        drop(w);
        assert_eq!(next(&mut s, &mut p), line("c"));
        assert_eq!(next(&mut s, &mut p), Step::End);
        assert_eq!(next(&mut s, &mut p), Step::End);
    }

    #[test]
    fn a_line_longer_than_one_read_is_found_by_the_level_check() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = pipe_file();
        let mut s = Stdin::fd(r, &mut p);
        let long = "x".repeat(CHUNK + 10);
        let writer = std::thread::spawn(move || {
            w.write_all(long.as_bytes()).unwrap();
            w.write_all(b"\n").unwrap();
            w
        });
        // The first read leaves bytes in the pipe; only the rearm before
        // the next park reports them under edge triggering.
        let Step::Line(got) = next(&mut s, &mut p) else {
            panic!("no line")
        };
        assert_eq!(got.len(), CHUNK + 10);
        drop(writer.join().unwrap());
    }

    #[test]
    fn a_regular_file_is_read_on_a_helper_thread() {
        let mut p = Poller::new().unwrap();
        let path = std::env::temp_dir().join(format!("agl-stdin-{}", std::process::id()));
        std::fs::write(&path, b"one\n\xFFx\n").unwrap();
        let mut s = Stdin::open(File::open(&path).unwrap(), &mut p);
        let _ = std::fs::remove_file(&path);
        assert!(matches!(s.mode, Mode::Helper { .. }));
        assert_eq!(next(&mut s, &mut p), line("one"));
        assert_eq!(next(&mut s, &mut p), Step::Bad);
        assert_eq!(next(&mut s, &mut p), Step::End);
    }

    // A line that is not UTF-8 is consumed: the next line reads, and a
    // bad last part is `Bad` too, then the end.
    #[test]
    fn a_bad_line_is_consumed_and_the_next_one_reads() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = pipe_file();
        let mut s = Stdin::open(r, &mut p);
        w.write_all(b"\xFFx\nok\n\xFE").unwrap();
        drop(w);
        assert_eq!(next(&mut s, &mut p), Step::Bad);
        assert_eq!(next(&mut s, &mut p), line("ok"));
        assert_eq!(next(&mut s, &mut p), Step::Bad);
        assert_eq!(next(&mut s, &mut p), Step::End);
    }

    // A failed read drops the bytes gathered for the line and leaves no
    // other state: the next read reads again (AR-49).
    #[test]
    fn a_failed_read_drops_the_partial_line_and_the_next_read_works() {
        let mut p = Poller::new().unwrap();
        let mut s = Stdin::helper(File::open("/").unwrap());
        s.buf = b"part".to_vec();
        assert_eq!(next(&mut s, &mut p), Step::Failed);
        assert!(s.buf.is_empty());
        let (r, mut w) = pipe_file();
        s.mode = Mode::Helper {
            reader: Some(r),
            pending: None,
        };
        w.write_all(b"next\n").unwrap();
        assert_eq!(next(&mut s, &mut p), line("next"));
    }

    // Fd mode: a read that fails with anything but `EINTR` or `EAGAIN` is
    // `Failed`, and drops the partial line. The watch is a pipe's, made
    // ready by a write; the read is a directory's, which fails.
    #[test]
    fn a_failed_read_in_fd_mode_is_failed() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = pipe_file();
        let watch = p.watch(r.as_raw_fd(), mio::Interest::READABLE).unwrap();
        let mut s = Stdin {
            buf: b"part".to_vec(),
            mode: Mode::Fd {
                file: File::open("/").unwrap(),
                watch,
            },
            eof: false,
        };
        w.write_all(b"x").unwrap();
        assert_eq!(next(&mut s, &mut p), Step::Failed);
        assert!(s.buf.is_empty());
        assert!(!s.eof);
        // The next call reads again (AR-49): with the read now the pipe's,
        // its `x` and a further write make a line.
        if let Mode::Fd { file, .. } = &mut s.mode {
            *file = r;
        }
        w.write_all(b"y\n").unwrap();
        assert_eq!(next(&mut s, &mut p), line("xy"));
    }

    // A job left pending by a cancelled read (AR-19) that comes back with
    // an error gives `Failed` to the read that adopts it.
    #[test]
    fn an_adopted_job_that_failed_gives_failed() {
        let mut p = Poller::new().unwrap();
        let mut s = Stdin::helper(File::open("/").unwrap());
        let Step::Park(HostWait::Job(j)) = s.step(&mut p).unwrap() else {
            panic!("no job")
        };
        while !p.finished(j) {
            p.wait(Some(Duration::from_secs(10))).unwrap();
        }
        assert_eq!(s.step(&mut p).unwrap(), Step::Failed);
    }

    #[test]
    fn a_pending_job_is_adopted_by_the_next_read() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = pipe_file();
        let mut s = Stdin::helper(r);
        let Step::Park(HostWait::Job(j)) = s.step(&mut p).unwrap() else {
            panic!("no job")
        };
        // The read is cut short here: nothing consumed, the job stays.
        w.write_all(b"kept\n").unwrap();
        while !p.finished(j) {
            p.wait(Some(Duration::from_secs(10))).unwrap();
        }
        assert_eq!(s.step(&mut p).unwrap(), line("kept"));
        let Step::Park(HostWait::Job(k)) = s.step(&mut p).unwrap() else {
            panic!("no job")
        };
        assert_ne!(j, k);
        drop(w);
        assert_eq!(next(&mut s, &mut p), Step::End);
    }

    #[test]
    fn a_cancelled_fd_wait_keeps_its_token_for_the_next_read() {
        let mut p = Poller::new().unwrap();
        let (r, mut w) = pipe_file();
        let mut s = Stdin::fd(r, &mut p);
        assert!(matches!(s.step(&mut p).unwrap(), Step::Park(_)));
        w.write_all(b"z\n").unwrap();
        p.wait(Some(Duration::from_secs(10))).unwrap();
        // A cancelled waiter returns without stepping; the next read
        // takes the token.
        assert_eq!(s.step(&mut p).unwrap(), line("z"));
    }

    // A failed read is not the end (AR-49): a directory as standard
    // input, whose read fails with `EISDIR`, fails every read.
    #[test]
    fn a_directory_as_stdin_fails_every_read() {
        let mut p = Poller::new().unwrap();
        let mut s = Stdin::open(File::open("/").unwrap(), &mut p);
        assert!(matches!(s.mode, Mode::Helper { .. }));
        assert_eq!(next(&mut s, &mut p), Step::Failed);
        assert_eq!(next(&mut s, &mut p), Step::Failed);
    }

    #[test]
    fn a_closed_stdin_is_the_end_every_time() {
        let mut p = Poller::new().unwrap();
        let mut s = Stdin::ended();
        assert_eq!(s.step(&mut p).unwrap(), Step::End);
        assert_eq!(s.step(&mut p).unwrap(), Step::End);
    }

    // An inherited non-blocking descriptor another process also reads:
    // a token whose bytes are gone parks again rather than ending.
    #[test]
    fn a_read_that_finds_nothing_after_a_token_parks_again() {
        let mut p = Poller::new().unwrap();
        let (a, mut peer) = std::os::unix::net::UnixStream::pair().unwrap();
        a.set_nonblocking(true).unwrap();
        let mut other = a.try_clone().unwrap();
        let mut s = Stdin::open(File::from(std::os::fd::OwnedFd::from(a)), &mut p);
        assert!(matches!(s.mode, Mode::Fd { .. }));
        assert!(matches!(s.step(&mut p).unwrap(), Step::Park(_)));
        peer.write_all(b"a").unwrap();
        p.wait(Some(Duration::from_secs(10))).unwrap();
        let mut one = [0u8; 1];
        other.read_exact(&mut one).unwrap();
        assert!(matches!(s.step(&mut p).unwrap(), Step::Park(_)));
        peer.write_all(b"b\n").unwrap();
        assert_eq!(next(&mut s, &mut p), line("b"));
    }
}
