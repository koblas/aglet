//! What a worker thread has of its own (design 997, choice 5): the heap it
//! allocates from, its counters, and what its releases and crossing walks
//! have yet to do. The head of the task it runs names it ([`worker`]), which
//! the scheduler writes each time a task resumes.
//!
//! Only the worker itself uses these, but for the blocks others free into
//! its heap and the counters, which are summed at exit. They are atomics,
//! loaded and stored relaxed, for that sum and for the thread sanitizer, to
//! which each task is a thread of its own.

use crate::head::head;
use crate::{count, pool};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

unsafe extern "C" {
    fn pthread_self() -> usize;
}

pub(crate) struct Worker {
    // reason: a build with a sanitizer leaves the pool out.
    #[cfg_attr(any(agl_sanitize, agl_sanitize_thread), allow(dead_code))]
    pub(crate) heap: pool::Heap,
    pub(crate) counts: count::Own,
    /// The thread it is.
    thread: AtomicUsize,
    /// The one that began before it.
    next: AtomicPtr<Worker>,
}

/// The worker that began last. A worker is there until the process ends:
/// pages and heads name it.
static LAST: AtomicPtr<Worker> = AtomicPtr::new(null_mut());

impl Worker {
    pub(crate) const fn new() -> Worker {
        Worker {
            heap: pool::Heap::new(),
            counts: count::Own::new(),
            thread: AtomicUsize::new(0),
            next: AtomicPtr::new(null_mut()),
        }
    }

    /// The calling thread is this worker from now on. Called once, before
    /// any head names it.
    pub(crate) fn begin(&'static self) {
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

/// A debug build ends the program when a thread that is no worker asks for
/// its worker: a helper thread, whose stack has no head to ask, or a task
/// that still names the worker it was last on.
#[cfg(all(agl_audit, not(test)))]
fn check() {
    // SAFETY: libc `pthread_self`.
    let me = unsafe { pthread_self() };
    let mine = all().find(|w| w.thread.load(Ordering::Relaxed) == me);
    let named = |w: &Worker| core::ptr::eq(w, head().worker.load(Ordering::Relaxed));
    if !mine.is_some_and(named) {
        crate::sys::err(b"agl: count error: an object was made or freed on no worker\n");
        crate::sys::die(3);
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
