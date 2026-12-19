//! `Proc.run` under the real `Io` (DOC-SPEC 13, `std.proc`; design 847):
//! starts a program on three pipes, feeds its input and collects its
//! output without ever blocking the worker, then waits for it to exit.
//! Each step either parks on the poller (one watch for the three parent
//! ends), sleeps a backoff while the child has closed its streams but not
//! exited, or ends with the child's status. Every path that spawned reaps
//! the child, so no zombie outlives a call.

use super::poll::{Poller, Watch};
use crate::sched::HostWait;
use mio::Interest;
use mio::unix::pipe::{Receiver, Sender};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, Stdio};

/// The most one `read` asks for, as in `agl-rt` (AR-39).
const CHUNK: usize = 64 * 1024;
/// The first and the longest backoff while a child that closed its
/// streams has not exited, in nanoseconds.
const FIRST_BACKOFF: i128 = 1_000_000;
const LAST_BACKOFF: i128 = 64_000_000;

/// Why a run gave no output (`proc.Error`, decision AR-36).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    NotFound,
    Denied,
    Failed(String),
}

/// What one step of a run gives.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Park on this, then step again.
    Park(HostWait),
    /// The streams ended and the child has not exited: wait this many
    /// nanoseconds, then step again.
    Sleep(i128),
    /// The child exited and was reaped.
    Done {
        status: i128,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
}

/// A started child and the parent's ends of its pipes, each `None` once
/// closed.
#[derive(Debug)]
pub(crate) struct Run {
    child: Child,
    reaped: bool,
    watch: Option<Watch>,
    stdin: Option<Sender>,
    stdout: Option<Receiver>,
    stderr: Option<Receiver>,
    input: Vec<u8>,
    written: usize,
    out: Vec<u8>,
    err: Vec<u8>,
    backoff: i128,
}

/// `Failed` with `e`'s `errno`, the same text as `agl-rt` gives.
fn failed(e: &std::io::Error) -> Error {
    Error::Failed(match e.raw_os_error() {
        Some(n) => format!("os error {n}"),
        None => e.to_string(),
    })
}

impl Run {
    /// Starts `program` (looked up in `PATH` when it has no `/`) with
    /// `args`, to be fed `input`, its ends registered with `poller`. A NUL
    /// byte is refused before any spawn (AR-36).
    pub(crate) fn start(
        program: &str,
        args: &[String],
        input: &[u8],
        poller: &mut Poller,
    ) -> Result<Run, Error> {
        if program.contains('\0') || args.iter().any(|a| a.contains('\0')) {
            return Err(Error::Failed("argument holds a NUL byte".into()));
        }
        let spawned = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                return Err(match e.raw_os_error() {
                    Some(2) => Error::NotFound,
                    Some(1 | 13) => Error::Denied,
                    _ => failed(&e),
                });
            }
        };
        let (stdin, stdout, stderr) = (
            child.stdin.take().map(Sender::from),
            child.stdout.take().map(Receiver::from),
            child.stderr.take().map(Receiver::from),
        );
        let mut run = Run {
            child,
            reaped: false,
            watch: None,
            stdin,
            stdout,
            stderr,
            input: input.to_vec(),
            written: 0,
            out: Vec::new(),
            err: Vec::new(),
            backoff: FIRST_BACKOFF,
        };
        if let Err(e) = run.register(poller) {
            run.cancel(poller);
            return Err(failed(&e));
        }
        Ok(run)
    }

    /// Makes the three ends non-blocking and watches them under one
    /// token; an input with nothing to write is closed at once.
    fn register(&mut self, poller: &mut Poller) -> std::io::Result<()> {
        let (Some(o), Some(e)) = (&self.stdout, &self.stderr) else {
            return Err(std::io::Error::other("a child's output was not piped"));
        };
        o.set_nonblocking(true)?;
        e.set_nonblocking(true)?;
        let w = poller.watch(o.as_raw_fd(), Interest::READABLE)?;
        self.watch = Some(w);
        poller.watch_also(w, e.as_raw_fd(), Interest::READABLE)?;
        if self.input.is_empty() {
            close(&mut self.stdin, self.watch, poller);
        } else if let Some(i) = &self.stdin {
            i.set_nonblocking(true)?;
            poller.watch_also(w, i.as_raw_fd(), Interest::WRITABLE)?;
        }
        Ok(())
    }

    /// One step: writes and reads every open end until it would block,
    /// then parks while one is open; after that, reaps the child if it
    /// exited, else backs off. `Err` on a pipe or poller failure, after
    /// which the caller cancels the run.
    pub(crate) fn step(&mut self, poller: &mut Poller) -> Result<Step, Error> {
        if let Some(w) = self.watch {
            poller.take_ready(w);
        }
        self.pump(poller).map_err(|e| failed(&e))?;
        if self.stdin.is_some() || self.stdout.is_some() || self.stderr.is_some() {
            let Some(w) = self.watch else {
                return Err(Error::Failed("a child's pipes are not watched".into()));
            };
            poller.rearm(w).map_err(|e| failed(&e))?;
            return Ok(Step::Park(HostWait::Fd(w)));
        }
        match self.child.try_wait() {
            Ok(Some(st)) => {
                self.reaped = true;
                let status = match (st.code(), st.signal()) {
                    (Some(c), _) => i128::from(c),
                    (None, Some(n)) => 128 + i128::from(n),
                    (None, None) => 0,
                };
                Ok(Step::Done {
                    status,
                    stdout: std::mem::take(&mut self.out),
                    stderr: std::mem::take(&mut self.err),
                })
            }
            Ok(None) => {
                let d = self.backoff;
                self.backoff = (d * 2).min(LAST_BACKOFF);
                Ok(Step::Sleep(d))
            }
            Err(e) => Err(failed(&e)),
        }
    }

    /// Writes the rest of the input and reads both outputs, each until
    /// it would block. A child that stopped reading (`EPIPE`) has its
    /// input closed; an output at its end is closed.
    fn pump(&mut self, poller: &mut Poller) -> std::io::Result<()> {
        while let Some(s) = &mut self.stdin {
            let rest = self.input.get(self.written..).unwrap_or_default();
            if rest.is_empty() {
                close(&mut self.stdin, self.watch, poller);
                break;
            }
            match s.write(rest) {
                Ok(0) => break,
                Ok(n) => self.written += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::BrokenPipe => {
                    close(&mut self.stdin, self.watch, poller);
                }
                Err(e) => return Err(e),
            }
        }
        let mut chunk = vec![0; CHUNK];
        drain(
            &mut self.stdout,
            &mut self.out,
            &mut chunk,
            self.watch,
            poller,
        )?;
        drain(
            &mut self.stderr,
            &mut self.err,
            &mut chunk,
            self.watch,
            poller,
        )
    }

    /// Ends the run early: kills the child, closes every end without
    /// draining it, and reaps the child; what it wrote is dropped.
    pub(crate) fn cancel(mut self, poller: &mut Poller) {
        let _ = self.child.kill();
        close(&mut self.stdin, self.watch, poller);
        close(&mut self.stdout, self.watch, poller);
        close(&mut self.stderr, self.watch, poller);
        self.reap();
    }

    /// Kills and reaps the child unless it was reaped.
    fn reap(&mut self) {
        if !self.reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.reaped = true;
        }
    }
}

impl Drop for Run {
    /// A run its caller left (a stopped task) still reaps its child.
    fn drop(&mut self) {
        self.reap();
    }
}

/// Closes `end` if open, after it stops being watched under `w`.
fn close<T: AsRawFd>(end: &mut Option<T>, w: Option<Watch>, poller: &mut Poller) {
    if let Some(e) = end.take() {
        if let Some(w) = w {
            // A registration the kernel no longer has goes with the close.
            let _ = poller.unwatch(w, e.as_raw_fd());
        }
        drop(e);
    }
}

/// Reads `end` into `buf` in `chunk`-sized reads until it would block,
/// closing it at its end.
fn drain(
    end: &mut Option<Receiver>,
    buf: &mut Vec<u8>,
    chunk: &mut [u8],
    w: Option<Watch>,
    poller: &mut Poller,
) -> std::io::Result<()> {
    while let Some(r) = end {
        match r.read(chunk) {
            Ok(0) => close(end, w, poller),
            Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Steps `run` to its end, waiting on the poller or sleeping between;
    /// the result and how many backoffs it took. A lost wake or a child
    /// that never exits fails the test instead of hanging it.
    fn finish(mut run: Run, p: &mut Poller) -> (Step, usize) {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut sleeps = 0;
        loop {
            assert!(
                std::time::Instant::now() < deadline,
                "the run ends within 30 s"
            );
            match run.step(p).unwrap() {
                Step::Park(h) => {
                    p.wait(Some(Duration::from_secs(10))).unwrap();
                    let HostWait::Fd(w) = h else {
                        panic!("a run parks only on its own watch");
                    };
                    assert!(p.ready(w), "a parked run is woken within 10 s");
                }
                Step::Sleep(d) => {
                    sleeps += 1;
                    std::thread::sleep(Duration::from_nanos(u64::try_from(d).unwrap()));
                }
                done => return (done, sleeps),
            }
        }
    }

    fn sh(script: &str, input: &[u8], p: &mut Poller) -> Run {
        Run::start("sh", &["-c".into(), script.into()], input, p).unwrap()
    }

    #[test]
    fn cat_gives_back_more_than_a_pipe_holds() {
        let mut p = Poller::new().unwrap();
        let data: Vec<u8> = (0..300_000_u32).map(|i| i as u8).collect();
        let run = Run::start("cat", &[], &data, &mut p).unwrap();
        let (done, _) = finish(run, &mut p);
        assert_eq!(
            done,
            Step::Done {
                status: 0,
                stdout: data,
                stderr: Vec::new()
            }
        );
    }

    #[test]
    fn a_child_that_never_reads_its_input_is_not_an_error() {
        let mut p = Poller::new().unwrap();
        let run = Run::start("true", &[], &vec![b'x'; 1 << 20], &mut p).unwrap();
        let (done, _) = finish(run, &mut p);
        assert!(matches!(done, Step::Done { status: 0, .. }));
    }

    #[test]
    fn a_child_that_closes_its_streams_before_it_exits_is_waited_for() {
        let mut p = Poller::new().unwrap();
        let run = sh("exec >&- 2>&-; sleep 0.05; exit 3", b"", &mut p);
        let (done, sleeps) = finish(run, &mut p);
        assert!(matches!(done, Step::Done { status: 3, .. }));
        assert!(sleeps >= 1, "the backoff path was taken");
    }

    #[test]
    fn a_cancelled_run_leaves_no_zombie() {
        let mut p = Poller::new().unwrap();
        let mut run = sh("sleep 10", b"", &mut p);
        let pid = run.child.id();
        assert!(matches!(run.step(&mut p), Ok(Step::Park(_))));
        run.cancel(&mut p);
        // `kill -0` succeeds on a zombie: it fails only once reaped. It is
        // the shell's builtin, and this test already needs `sh`, so no
        // other binary is looked for.
        let alive = Command::new("sh")
            .args(["-c", &format!("kill -0 {pid} 2>/dev/null")])
            .status()
            .expect("sh, which started the child, runs");
        assert!(!alive.success());
    }

    #[test]
    fn errors_map_by_errno_and_nul_is_refused_first() {
        let mut p = Poller::new().unwrap();
        let err =
            |prog: &str, args: &[String], p: &mut Poller| Run::start(prog, args, b"", p).err();
        assert_eq!(err("no-such-agl-prog", &[], &mut p), Some(Error::NotFound));
        assert_eq!(err("/", &[], &mut p), Some(Error::Denied));
        assert_eq!(
            err("/etc/passwd/x", &[], &mut p),
            Some(Error::Failed("os error 20".into()))
        );
        assert_eq!(
            err("no-such-agl-prog", &["a\0b".into()], &mut p),
            Some(Error::Failed("argument holds a NUL byte".into()))
        );
    }

    #[test]
    fn a_signal_gives_128_and_its_number() {
        let mut p = Poller::new().unwrap();
        let (done, _) = finish(sh("kill -9 $$", b"", &mut p), &mut p);
        assert!(matches!(done, Step::Done { status: 137, .. }));
    }
}
