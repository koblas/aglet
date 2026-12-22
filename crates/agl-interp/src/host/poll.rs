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
//! A socket's watch is *level* instead (design 848): its owner registers
//! it again, for the directions some task is parked on, before every
//! park; the readiness a wait reports, per direction, wakes every task
//! parked on that direction and lasts until one parks there again.
//!
//! A job owns what it touches and hands back an owned value over a
//! channel; it never sees an AGL value, a task or the world. The channel
//! is the only thing two threads share. The poller shares one registry
//! handle and the level readiness with its level watches, so an abort can
//! wake the tasks parked on its socket.

use mio::unix::SourceFd;
use mio::{Events, Interest, Poll, Registry, Token, Waker};
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

/// A descriptor [`Poller::watch`] registered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Watch(usize);

/// A job [`Poller::submit`] started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct JobId(u64);

/// A direction of a socket's level watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// What a job hands back: an owned host value.
pub(crate) type Done = Box<dyn Any + Send>;

/// The waker's token, which no watch gets.
const WAKE: Token = Token(usize::MAX);

/// What a poller shares with its level watches: one handle of its
/// registry, and each level watch's readiness, by watch: the directions
/// ([`Dir::bit`]) a wait reported since a task last parked there. A
/// watch's entry goes with its [`Level`].
struct Shared {
    registry: Registry,
    levels: Mutex<BTreeMap<usize, u8>>,
}

impl Shared {
    fn levels(&self) -> MutexGuard<'_, BTreeMap<usize, u8>> {
        self.levels.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets level watch `w`'s readiness to `f` of what it was.
    fn update(&self, w: Watch, f: impl FnOnce(u8) -> u8) {
        if let Some(b) = self.levels().get_mut(&w.0) {
            *b = f(*b);
        }
    }
}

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
    shared: Arc<Shared>,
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
        let shared = Arc::new(Shared {
            registry: poll.registry().try_clone()?,
            levels: Mutex::new(BTreeMap::new()),
        });
        Ok(Poller {
            poll,
            events: Events::with_capacity(64),
            waker,
            send,
            recv,
            fds: BTreeMap::new(),
            ready: BTreeSet::new(),
            shared,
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

    /// Registers socket `fd` as a level watch, readable for now, through
    /// which its owner arms it ([`Level::arm`]) and unwatches it before it
    /// closes.
    pub(crate) fn watch_level(&mut self, fd: RawFd) -> std::io::Result<Level> {
        let w = self.next_watch;
        self.shared
            .registry
            .register(&mut SourceFd(&fd), Token(w), Interest::READABLE)?;
        self.next_watch += 1;
        self.shared.levels().insert(w, 0);
        Ok(Level {
            watch: Watch(w),
            fd,
            shared: Arc::clone(&self.shared),
            parked: [AtomicU32::new(0), AtomicU32::new(0)],
            gone: AtomicBool::new(false),
        })
    }

    /// Whether a wait reported level watch `w` ready in direction `d`
    /// since a task last parked on it there.
    pub(crate) fn level_ready(&self, w: Watch, d: Dir) -> bool {
        self.shared
            .levels()
            .get(&w.0)
            .is_some_and(|b| b & d.bit() != 0)
    }

    /// Forgets that `w` was ready in direction `d`: a task parks there
    /// again, after a try that would block, and the [`Level::arm`] that
    /// follows has the kernel report it again if it is ready now.
    pub(crate) fn park_level(&mut self, w: Watch, d: Dir) {
        self.shared.update(w, |b| b & !d.bit());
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
            if t == WAKE {
                continue;
            }
            if self.fds.contains_key(&t.0) {
                self.ready.insert(t.0);
                continue;
            }
            // A level watch: an error or a hang-up wakes both directions,
            // whose next call reports it.
            let mut bits = 0;
            if e.is_readable() || e.is_read_closed() || e.is_error() {
                bits |= Dir::Read.bit();
            }
            if e.is_writable() || e.is_write_closed() || e.is_error() {
                bits |= Dir::Write.bit();
            }
            if bits != 0 {
                self.shared.update(Watch(t.0), |b| b | bits);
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

/// A socket's level watch, which its owner holds next to the socket and
/// drops first: dropping it unwatches the socket.
pub(crate) struct Level {
    pub(crate) watch: Watch,
    fd: RawFd,
    shared: Arc<Shared>,
    /// How many tasks are parked on each direction, read and write.
    parked: [AtomicU32; 2],
    gone: AtomicBool,
}

impl std::fmt::Debug for Level {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Level")
            .field("watch", &self.watch)
            .finish_non_exhaustive()
    }
}

/// A task parked on a [`Level`] in a direction, until it is dropped.
pub(crate) struct Parked<'a>(&'a Level, Dir);

impl Drop for Parked<'_> {
    fn drop(&mut self) {
        self.0.count(self.1).fetch_sub(1, Ordering::Relaxed);
    }
}

impl Level {
    fn count(&self, d: Dir) -> &AtomicU32 {
        let [r, w] = &self.parked;
        match d {
            Dir::Read => r,
            Dir::Write => w,
        }
    }

    /// Parks a task on direction `d`: registers the watch again for the
    /// directions some task is parked on, `d` among them, so the next
    /// wait reports each that is ready now.
    pub(crate) fn arm(&self, d: Dir) -> std::io::Result<Parked<'_>> {
        self.count(d).fetch_add(1, Ordering::Relaxed);
        let parked = Parked(self, d);
        let on = |d: Dir| self.count(d).load(Ordering::Relaxed) > 0;
        let interest = match (on(Dir::Read), on(Dir::Write)) {
            (true, true) => Interest::READABLE.add(Interest::WRITABLE),
            (false, true) => Interest::WRITABLE,
            _ => Interest::READABLE,
        };
        self.shared
            .registry
            .reregister(&mut SourceFd(&self.fd), Token(self.watch.0), interest)?;
        Ok(parked)
    }
}

impl Drop for Level {
    fn drop(&mut self) {
        self.unwatch();
        self.shared.levels().remove(&self.watch.0);
    }
}

impl Level {
    /// Unwatches the socket, before its owner closes it; once. What a
    /// wait reported for it is forgotten.
    pub(crate) fn unwatch(&self) {
        if !self.gone.swap(true, Ordering::Relaxed) {
            let _ = self.shared.registry.deregister(&mut SourceFd(&self.fd));
            self.shared.update(self.watch, |_| 0);
        }
    }

    /// Unwatches the socket of a connection aborted under the tasks
    /// parked on it, and marks both directions ready, so each wakes and
    /// its call sees the abort.
    pub(crate) fn abort(&self) {
        self.unwatch();
        self.shared
            .update(self.watch, |_| Dir::Read.bit() | Dir::Write.bit());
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
        let lv = p.watch_level(a.as_raw_fd()).unwrap();
        let _r = lv.arm(Dir::Read).unwrap();
        let _w = lv.arm(Dir::Write).unwrap();
        b.write_all(b"x").unwrap();
        let start = Instant::now();
        while !(p.level_ready(lv.watch, Dir::Read) && p.level_ready(lv.watch, Dir::Write)) {
            assert!(start.elapsed() < Duration::from_secs(10));
            p.wait(Some(Duration::from_millis(100))).unwrap();
        }
        // Readiness lasts until a task parks there again.
        p.wait(Some(Duration::ZERO)).unwrap();
        assert!(p.level_ready(lv.watch, Dir::Read));
        p.park_level(lv.watch, Dir::Read);
        assert!(!p.level_ready(lv.watch, Dir::Read));
        assert!(p.level_ready(lv.watch, Dir::Write));
    }

    #[test]
    fn a_parked_reader_is_not_woken_by_writability() {
        let (a, _b) = pair();
        let mut p = Poller::new().unwrap();
        let lv = p.watch_level(a.as_raw_fd()).unwrap();
        p.wait(Some(Duration::from_millis(20))).unwrap();
        p.park_level(lv.watch, Dir::Read);
        p.park_level(lv.watch, Dir::Write);
        let _r = lv.arm(Dir::Read).unwrap();
        for _ in 0..3 {
            p.wait(Some(Duration::from_millis(20))).unwrap();
            assert!(!p.level_ready(lv.watch, Dir::Read));
            assert!(!p.level_ready(lv.watch, Dir::Write), "write is not armed");
        }
    }

    #[test]
    fn an_abort_wakes_the_tasks_parked_on_both_directions() {
        let (a, _b) = pair();
        let mut p = Poller::new().unwrap();
        let lv = p.watch_level(a.as_raw_fd()).unwrap();
        p.park_level(lv.watch, Dir::Read);
        p.park_level(lv.watch, Dir::Write);
        let _r = lv.arm(Dir::Read).unwrap();
        assert!(!p.level_ready(lv.watch, Dir::Read));
        // Another task aborts the connection under the parked reader.
        lv.abort();
        assert!(p.level_ready(lv.watch, Dir::Read));
        assert!(p.level_ready(lv.watch, Dir::Write));
    }

    #[test]
    fn a_park_cut_short_leaves_nothing_watched() {
        let (a, mut b) = pair();
        let mut p = Poller::new().unwrap();
        let lv = p.watch_level(a.as_raw_fd()).unwrap();
        let w = lv.watch;
        {
            let _w = lv.arm(Dir::Write).unwrap();
            p.wait(Some(Duration::from_millis(30))).unwrap();
            assert!(p.level_ready(w, Dir::Write));
        }
        // A cancelled connect drops its socket while the wait's report
        // stands: nothing of it is left, and nothing of it is reported.
        drop(lv);
        assert!(!p.level_ready(w, Dir::Write));
        b.write_all(b"x").unwrap();
        p.wait(Some(Duration::from_millis(30))).unwrap();
        assert!(!p.level_ready(w, Dir::Read));
    }

    #[test]
    fn level_watches_share_one_registry_handle() {
        let mut p = Poller::new().unwrap();
        let pairs: Vec<_> = (0..4).map(|_| pair()).collect();
        let levels: Vec<_> = pairs
            .iter()
            .map(|(a, _)| p.watch_level(a.as_raw_fd()).unwrap())
            .collect();
        // The poller's handle and each watch's are one allocation.
        assert_eq!(Arc::strong_count(&p.shared), 1 + levels.len());
        assert_eq!(p.shared.levels().len(), levels.len());
        drop(levels);
        assert_eq!(p.shared.levels().len(), 0, "a dropped watch leaves nothing");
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
