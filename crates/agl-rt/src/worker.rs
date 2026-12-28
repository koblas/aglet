//! What a worker thread has of its own (design 997, choice 5): the heap it
//! allocates from, its counters, what its releases and crossing walks have
//! yet to do, and which task it runs. The head of that task names it
//! ([`worker`]), which the scheduler writes each time a task resumes.
//!
//! Only the worker itself uses these, but for the blocks others free into
//! its heap and the counters, which are summed at exit. They are atomics,
//! loaded and stored relaxed, for that sum and for the thread sanitizer, to
//! which each task is a thread of its own.

use crate::head::head;
#[cfg(not(test))]
use crate::sched;
use crate::{count, pool};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

unsafe extern "C" {
    fn pthread_self() -> usize;
    fn posix_memalign(out: *mut *mut u8, align: usize, n: usize) -> i32;
}

/// Room for a worker's record, whose parts sit on cache lines of their own,
/// as `malloc` would not have them. `None` if the host has none.
// reason: the unit tests build without the caller.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn room() -> Option<*mut Worker> {
    let _mine = crate::races::mine();
    let mut p = null_mut();
    // SAFETY: libc `posix_memalign`, for a power of two above a pointer's size.
    let r = unsafe { posix_memalign(&mut p, align_of::<Worker>(), size_of::<Worker>()) };
    (r == 0).then_some(p.cast())
}

pub(crate) struct Worker {
    // reason: a build with a sanitizer leaves the pool out.
    #[cfg_attr(any(agl_sanitize, agl_sanitize_thread), allow(dead_code))]
    pub(crate) heap: pool::Heap,
    pub(crate) counts: count::Own,
    #[cfg(not(test))]
    pub(crate) runs: sched::run::Own,
    /// Its tasks that are ready or may be, and where it sleeps while it has
    /// none. The scheduler's lock guards the first.
    #[cfg(not(test))]
    pub(crate) lane: sched::run::OwnLane,
    #[cfg(not(test))]
    pub(crate) bed: sched::run::idle::Bed,
    pub(crate) seat: crate::bias::Seat,
    /// Whether it holds the scheduler's lock, which a debug build asks.
    #[cfg(any(agl_audit, test))]
    pub(crate) locked: core::sync::atomic::AtomicBool,
    /// The thread it is.
    thread: AtomicUsize,
    /// The one that began before it.
    next: AtomicPtr<Worker>,
    /// The bounds of the stack it runs on, for `crate::fiber`.
    #[cfg(all(agl_sanitize, not(test)))]
    pub(crate) low: AtomicUsize,
    #[cfg(all(agl_sanitize, not(test)))]
    pub(crate) top: AtomicUsize,
}

/// The worker that began last. A worker is there until the process ends:
/// pages and heads name it.
static LAST: AtomicPtr<Worker> = AtomicPtr::new(null_mut());

impl Worker {
    pub(crate) const fn new() -> Worker {
        Worker {
            heap: pool::Heap::new(),
            counts: count::Own::new(),
            #[cfg(not(test))]
            runs: sched::run::Own::new(),
            #[cfg(not(test))]
            lane: sched::run::OwnLane::new(),
            #[cfg(not(test))]
            bed: sched::run::idle::Bed::new(),
            seat: crate::bias::Seat::new(),
            #[cfg(any(agl_audit, test))]
            locked: core::sync::atomic::AtomicBool::new(false),
            thread: AtomicUsize::new(0),
            next: AtomicPtr::new(null_mut()),
            #[cfg(all(agl_sanitize, not(test)))]
            low: AtomicUsize::new(0),
            #[cfg(all(agl_sanitize, not(test)))]
            top: AtomicUsize::new(0),
        }
    }

    /// The calling thread is this worker from now on. Called once, before
    /// any head names it.
    pub(crate) fn begin(&'static self) {
        #[cfg(not(test))]
        self.bed.begin();
        // SAFETY: libc `pthread_self`.
        self.thread
            .store(unsafe { pthread_self() }, Ordering::Relaxed);
        let me = core::ptr::from_ref(self).cast_mut();
        let mut last = LAST.load(Ordering::Relaxed);
        loop {
            self.next.store(last, Ordering::Relaxed);
            match LAST.compare_exchange_weak(last, me, Ordering::Release, Ordering::Relaxed) {
                Ok(_) => return,
                Err(now) => last = now,
            }
        }
    }
}

/// Every worker that began.
pub(crate) fn all() -> impl Iterator<Item = &'static Worker> {
    let mut at = LAST.load(Ordering::Acquire);
    core::iter::from_fn(move || {
        // SAFETY: null or a worker, which lasts.
        let w: &Worker = unsafe { at.as_ref()? };
        at = w.next.load(Ordering::Relaxed);
        Some(w)
    })
}

/// The worker that runs the calling task. Never held over a switch, after
/// which the task may be another's.
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn worker<'a>() -> &'a Worker {
    #[cfg(agl_audit)]
    check();
    // SAFETY: whoever resumed the task wrote it, and a worker lasts.
    unsafe { &*head().worker.load(Ordering::Relaxed) }
}

/// The worker that the calling thread is.
#[cfg(all(any(agl_audit, agl_sanitize), not(test)))]
pub(crate) fn mine() -> Option<&'static Worker> {
    // SAFETY: libc `pthread_self`.
    let me = unsafe { pthread_self() };
    all().find(|w| w.thread.load(Ordering::Relaxed) == me)
}

/// A debug build ends the program when a thread that is no worker asks for
/// its worker: a helper thread, whose stack has no head to ask, or a task
/// that still names the worker it was last on.
#[cfg(all(agl_audit, not(test)))]
fn check() {
    let named = |w: &Worker| core::ptr::eq(w, head().worker.load(Ordering::Relaxed));
    if !mine().is_some_and(named) {
        crate::sys::err(b"agl: count error: an object was made or freed on no worker\n");
        crate::sys::die(3);
    }
}

/// A debug build ends the program when a thread that is no worker asks for
/// its head ([`crate::head`]), before it reads a stack that has none.
#[cfg(all(agl_audit, not(test)))]
#[inline(never)]
pub(crate) fn check_thread() {
    if mine().is_none() {
        crate::sys::err(b"agl: internal error: a thread that is no worker ran a task's code\n");
        crate::sys::die(4);
    }
}

/// Each thread of the unit tests is a worker, from when it first asks.
#[cfg(test)]
pub(crate) fn worker<'a>() -> &'a Worker {
    let at = &head().worker;
    if at.load(Ordering::Relaxed).is_null() {
        let w: &'static Worker = Box::leak(Box::new(Worker::new()));
        w.begin();
        at.store(core::ptr::from_ref(w).cast_mut(), Ordering::Relaxed);
    }
    // SAFETY: just made sure of.
    unsafe { &*at.load(Ordering::Relaxed) }
}

/// For tests of what several workers do at once, which run under the thread
/// sanitizer too. It does not see what `std`'s threads and locks order, as
/// it did not build `std`, so these use none.
#[cfg(test)]
pub(crate) mod threads {
    use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

    unsafe extern "C" {
        fn pthread_create(
            thread: *mut usize,
            attr: *const u8,
            start: extern "C" fn(*mut u8) -> *mut u8,
            arg: *mut u8,
        ) -> i32;
        fn pthread_join(thread: usize, value: *mut *mut u8) -> i32;
    }

    /// Where `n` threads wait for each other, as often as they like. It
    /// orders nothing they did before, which would hide a race.
    pub(crate) struct Meeting {
        n: usize,
        arrived: AtomicUsize,
    }

    impl Meeting {
        pub(crate) const fn new(n: usize) -> Meeting {
            Meeting {
                n,
                arrived: AtomicUsize::new(0),
            }
        }

        /// Waits until every thread was here `times` times. The caller was
        /// here one time less.
        pub(crate) fn wait(&self, times: usize) {
            self.arrived.fetch_add(1, Relaxed);
            while self.arrived.load(Relaxed) < self.n * times {
                std::thread::yield_now();
            }
        }
    }

    /// Whose turn it is of the two threads of [`in_turns`], and which are
    /// done.
    static TURN: AtomicUsize = AtomicUsize::new(0);
    static DONE: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];

    std::thread_local! {
        /// Which of the two this thread is, if either.
        static ME: core::cell::Cell<Option<usize>> = const { core::cell::Cell::new(None) };
    }

    /// Waits until it is the turn of thread `me`, or the other is done.
    fn await_turn(me: usize) {
        while TURN.load(Relaxed) != me && !DONE[1 - me].load(Relaxed) {
            std::thread::yield_now();
        }
    }

    /// An owner has made its copy and is about to drop the original
    /// (`count::let_go`): in [`in_turns`], the other thread then runs up to
    /// there too.
    pub(crate) fn step() {
        if let Some(me) = ME.get() {
            TURN.store(1 - me, Relaxed);
            await_turn(me);
        }
    }

    /// Runs `f(0)` and `f(1)`, each on a thread of its own, one at a time:
    /// the other goes on at each [`step`]. The caller holds `count::serial`,
    /// so that no two tests take turns at once.
    pub(crate) fn in_turns<F: Fn(usize) + Sync>(f: F) {
        TURN.store(0, Relaxed);
        DONE.iter().for_each(|d| d.store(false, Relaxed));
        at_once(2, |me| {
            ME.set(Some(me));
            await_turn(me);
            f(me);
            ME.set(None);
            DONE[me].store(true, Relaxed);
        });
    }

    struct Job<'a, F> {
        f: &'a F,
        i: usize,
        start: &'a Meeting,
        failed: &'a AtomicBool,
    }

    extern "C" fn run<F: Fn(usize) + Sync>(job: *mut u8) -> *mut u8 {
        // SAFETY: `at_once` gave a job that lives until this thread ends.
        let job = unsafe { &*job.cast::<Job<'_, F>>() };
        job.start.wait(1);
        let f = std::panic::AssertUnwindSafe(|| (job.f)(job.i));
        if std::panic::catch_unwind(f).is_err() {
            job.failed.store(true, Relaxed);
        }
        core::ptr::null_mut()
    }

    /// Runs `f(0)` to `f(n - 1)`, each on a thread of its own, at once.
    pub(crate) fn at_once<F: Fn(usize) + Sync>(n: usize, f: F) {
        let (start, failed) = (Meeting::new(n), AtomicBool::new(false));
        let job = |i| Job {
            f: &f,
            i,
            start: &start,
            failed: &failed,
        };
        let jobs: Vec<_> = (0..n).map(job).collect();
        let mut threads = vec![0; n];
        for (t, job) in threads.iter_mut().zip(&jobs) {
            let job = core::ptr::from_ref(job).cast_mut().cast();
            // SAFETY: libc; `job` outlives the thread, joined below.
            let rc = unsafe { pthread_create(t, core::ptr::null(), run::<F>, job) };
            assert_eq!(rc, 0, "a thread");
        }
        for t in threads {
            // SAFETY: a thread made above, joined once.
            assert_eq!(unsafe { pthread_join(t, core::ptr::null_mut()) }, 0);
        }
        assert!(!failed.into_inner(), "a thread panicked");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workers_record_starts_on_a_cache_line() {
        const { assert!(align_of::<Worker>() >= 128) };
        for _ in 0..100 {
            let p = room().expect("room");
            // SAFETY: room for a record, which is never freed.
            unsafe { p.write(Worker::new()) };
            assert!(p.is_aligned());
        }
    }
}
