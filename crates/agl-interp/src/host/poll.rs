//! The host poller of the real `Io` (design 844): one per run, made on
//! first use. A task parks on a descriptor's readiness or on a job run on
//! a helper thread, and the scheduler's idle step waits here, bounded by
//! its next timer (DOC-SPEC 11, "Scheduling"). Built on `mio`: kqueue on
//! macOS, epoll on Linux, and a `Waker` that a finished job wakes it by.
//!
//! mio registers edge-triggered, and descriptor 0 stays blocking, so a
//! descriptor is never drained to `EAGAIN`: [`Poller::rearm`] before every
//! park is the level check, and readiness is a one-shot token that
//! [`Poller::take_ready`] consumes for the one `read` that follows.
//!
//! A job owns what it touches and hands back an owned value over a
//! channel; it never sees an AGL value, a task or the world. The channel
//! is the only thing two threads share.

use mio::unix::SourceFd;
use mio::{Events, Interest, Poll, Token, Waker};
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::RawFd;
use std::sync::{Arc, mpsc};
use std::time::Duration;

/// A descriptor [`Poller::watch`] registered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Watch(usize);

/// A job [`Poller::submit`] started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct JobId(u64);

/// What a job hands back: an owned host value.
pub(crate) type Done = Box<dyn Any + Send>;

/// The waker's token, which no watch gets.
const WAKE: Token = Token(usize::MAX);

pub(crate) struct Poller {
    poll: Poll,
    events: Events,
    waker: Arc<Waker>,
    send: mpsc::Sender<(JobId, Done)>,
    recv: mpsc::Receiver<(JobId, Done)>,
    /// The descriptors watched under each watch, with their interests.
    fds: BTreeMap<usize, Vec<(RawFd, Interest)>>,
    /// The watches reported ready and not yet taken.
    ready: BTreeSet<usize>,
    /// The jobs that finished, with what they handed back, until taken.
    done: BTreeMap<JobId, Done>,
    /// The jobs no caller waits for: what each hands back is dropped as it
    /// arrives, which closes its descriptors and unlinks its temporary
    /// file (design 846).
    abandoned: BTreeSet<JobId>,
    next_watch: usize,
    next_job: u64,
}

impl std::fmt::Debug for Poller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Poller")
            .field("ready", &self.ready)
            .field("done", &self.done.len())
            .finish_non_exhaustive()
    }
}

impl Poller {
    pub(crate) fn new() -> std::io::Result<Self> {
        let poll = Poll::new()?;
        let waker = Arc::new(Waker::new(poll.registry(), WAKE)?);
        let (send, recv) = mpsc::channel();
        Ok(Poller {
            poll,
            events: Events::with_capacity(64),
            waker,
            send,
            recv,
            fds: BTreeMap::new(),
            ready: BTreeSet::new(),
            done: BTreeMap::new(),
            abandoned: BTreeSet::new(),
            next_watch: 0,
            next_job: 0,
        })
    }

    /// Registers descriptor `fd` for `interest`. `Err` when the kernel
    /// refuses it (epoll gives `EPERM` for a regular file or `/dev/null`).
    pub(crate) fn watch(&mut self, fd: RawFd, interest: Interest) -> std::io::Result<Watch> {
        let w = self.next_watch;
        self.poll
            .registry()
            .register(&mut SourceFd(&fd), Token(w), interest)?;
        self.next_watch += 1;
        self.fds.insert(w, vec![(fd, interest)]);
        Ok(Watch(w))
    }

    /// Registers descriptor `fd` for `interest` under `w` too: readiness
    /// of any of `w`'s descriptors gives `w`'s token.
    pub(crate) fn watch_also(
        &mut self,
        w: Watch,
        fd: RawFd,
        interest: Interest,
    ) -> std::io::Result<()> {
        let Some(fds) = self.fds.get_mut(&w.0) else {
            return Err(std::io::Error::other("a descriptor added to no watch"));
        };
        self.poll
            .registry()
            .register(&mut SourceFd(&fd), Token(w.0), interest)?;
        fds.push((fd, interest));
        Ok(())
    }

    /// Stops watching `fd` under `w`, before it is closed; `w` goes, its
    /// token with it, with its last descriptor.
    pub(crate) fn unwatch(&mut self, w: Watch, fd: RawFd) -> std::io::Result<()> {
        let Some(fds) = self.fds.get_mut(&w.0) else {
            return Ok(());
        };
        fds.retain(|(f, _)| *f != fd);
        if fds.is_empty() {
            self.fds.remove(&w.0);
            self.ready.remove(&w.0);
        }
        self.poll.registry().deregister(&mut SourceFd(&fd))
    }

    /// Registers `w`'s descriptors again, so the kernel reports each at
    /// the next wait if it is ready now: the level check before every
    /// park.
    pub(crate) fn rearm(&mut self, w: Watch) -> std::io::Result<()> {
        let Some(fds) = self.fds.get(&w.0) else {
            return Err(std::io::Error::other("rearm of a descriptor not watched"));
        };
        for (fd, interest) in fds {
            self.poll
                .registry()
                .reregister(&mut SourceFd(fd), Token(w.0), *interest)?;
        }
        Ok(())
    }

    /// Runs `job` on a new detached helper thread; the wait after it
    /// finishes sees what it handed back.
    pub(crate) fn submit(
        &mut self,
        job: impl FnOnce() -> Done + Send + 'static,
    ) -> std::io::Result<JobId> {
        let id = JobId(self.next_job);
        let send = self.send.clone();
        let waker = Arc::clone(&self.waker);
        std::thread::Builder::new()
            .name("agl-host-job".into())
            .spawn(move || {
                let out = job();
                // The receiver goes only with the run.
                if send.send((id, out)).is_ok() {
                    let _ = waker.wake();
                }
            })?;
        self.next_job += 1;
        Ok(id)
    }

    /// Blocks until a watched descriptor is ready, a job finishes, or
    /// `timeout` passes (`None`: no bound); `Some(ZERO)` only looks.
    pub(crate) fn wait(&mut self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self.poll.poll(&mut self.events, timeout) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
        for e in &self.events {
            let t = e.token();
            if t != WAKE && self.fds.contains_key(&t.0) {
                self.ready.insert(t.0);
            }
        }
        // The waker is edge-triggered too: every finished job is taken.
        while let Ok((id, out)) = self.recv.try_recv() {
            if !self.abandoned.remove(&id) {
                self.done.insert(id, out);
            }
        }
        Ok(())
    }

    /// Gives up job `j`: what it hands back, now or when it finishes, is
    /// dropped unseen.
    pub(crate) fn abandon(&mut self, j: JobId) {
        if self.done.remove(&j).is_none() {
            self.abandoned.insert(j);
        }
    }

    /// Whether `w` was reported ready and its token not yet taken.
    pub(crate) fn ready(&self, w: Watch) -> bool {
        self.ready.contains(&w.0)
    }

    /// Takes `w`'s readiness token: true when there was one, and the one
    /// `read` it allows cannot block.
    pub(crate) fn take_ready(&mut self, w: Watch) -> bool {
        self.ready.remove(&w.0)
    }

    /// Whether job `j` finished and its value is not yet taken.
    pub(crate) fn finished(&self, j: JobId) -> bool {
        self.done.contains_key(&j)
    }

    /// What job `j` handed back, once it finished.
    pub(crate) fn take(&mut self, j: JobId) -> Option<Done> {
        self.done.remove(&j)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::time::Instant;

    #[test]
    fn a_pipe_wakes_the_wait_when_it_becomes_readable() {
        let (r, mut w) = std::io::pipe().unwrap();
        let mut p = Poller::new().unwrap();
        let at = p.watch(r.as_raw_fd(), Interest::READABLE).unwrap();
        p.wait(Some(Duration::ZERO)).unwrap();
        assert!(!p.ready(at));
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            w.write_all(b"x\n").unwrap();
            w
        });
        p.wait(Some(Duration::from_secs(10))).unwrap();
        assert!(p.take_ready(at));
        assert!(!p.take_ready(at), "the token is one-shot");
        drop(writer.join().unwrap());
    }

    #[test]
    fn a_wait_with_nothing_ready_ends_at_its_bound() {
        let (r, _w) = std::io::pipe().unwrap();
        let mut p = Poller::new().unwrap();
        let at = p.watch(r.as_raw_fd(), Interest::READABLE).unwrap();
        let start = Instant::now();
        p.wait(Some(Duration::from_millis(30))).unwrap();
        assert!(start.elapsed() >= Duration::from_millis(25));
        assert!(!p.ready(at));
    }

    #[test]
    fn a_finished_job_wakes_the_wait_and_hands_back_its_value() {
        let mut p = Poller::new().unwrap();
        let j = p
            .submit(|| {
                std::thread::sleep(Duration::from_millis(10));
                Box::new(7_u32)
            })
            .unwrap();
        while !p.finished(j) {
            p.wait(Some(Duration::from_secs(10))).unwrap();
        }
        let v = p.take(j).unwrap().downcast::<u32>().unwrap();
        assert_eq!(*v, 7);
        assert!(p.take(j).is_none());
    }

    #[test]
    fn a_read_and_a_write_end_share_one_watch_until_the_last_goes() {
        let (r, mut w) = std::io::pipe().unwrap();
        let (_r2, w2) = std::io::pipe().unwrap();
        let mut p = Poller::new().unwrap();
        let at = p.watch(r.as_raw_fd(), Interest::READABLE).unwrap();
        p.watch_also(at, w2.as_raw_fd(), Interest::WRITABLE)
            .unwrap();
        // Only the write end is ready: an empty pipe takes a write.
        p.wait(Some(Duration::from_secs(1))).unwrap();
        assert!(p.take_ready(at), "write interest wakes the shared watch");
        // Without the write end the watch stays, woken by the read end.
        p.unwatch(at, w2.as_raw_fd()).unwrap();
        p.rearm(at).unwrap();
        p.wait(Some(Duration::ZERO)).unwrap();
        assert!(!p.ready(at), "the unwatched write end no longer wakes it");
        w.write_all(b"x").unwrap();
        p.wait(Some(Duration::from_secs(1))).unwrap();
        assert!(p.ready(at));
        // The last descriptor takes the watch, and its token, with it.
        p.unwatch(at, r.as_raw_fd()).unwrap();
        assert!(!p.ready(at));
        assert!(p.rearm(at).is_err());
        assert!(
            p.watch_also(at, w2.as_raw_fd(), Interest::WRITABLE)
                .is_err()
        );
    }

    #[test]
    fn a_rearm_reports_a_descriptor_still_readable() {
        let (r, mut w) = std::io::pipe().unwrap();
        w.write_all(b"abc").unwrap();
        let mut p = Poller::new().unwrap();
        let at = p.watch(r.as_raw_fd(), Interest::READABLE).unwrap();
        p.wait(Some(Duration::from_secs(1))).unwrap();
        assert!(p.take_ready(at));
        // Nothing was read: the edge is spent, the level is not.
        p.wait(Some(Duration::ZERO)).unwrap();
        assert!(!p.ready(at));
        p.rearm(at).unwrap();
        p.wait(Some(Duration::from_secs(1))).unwrap();
        assert!(p.ready(at));
    }
}
