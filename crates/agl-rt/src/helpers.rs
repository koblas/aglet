//! The threads that make the host's blocking calls (BK-160). One that is done
//! with a job lies idle for a while, where the next job finds it; a job that
//! finds none gets a new thread. So a job never waits for another's call, and
//! a thread stuck in a call that was given up (AR-31, AR-81) holds up nothing.
//!
//! An idle thread has a [`Slot`], whose word says who acts next: it takes the
//! word from idle back to free when its time is over, or a worker puts a job
//! there. Only one of the two can, so a job is never left with a thread that
//! ends. The slots are in a static, as whoever hands a job over still wakes
//! the slot's gate when the thread may have taken the job and gone.
//!
//! These threads have no task's stack, and so no head to ask for
//! (`head.rs`). They take no lock of `lock.rs`, which goes by plain loads and
//! stores until a second worker comes.

use crate::gate::Gate;
use core::ptr::null;
use core::sync::atomic::{
    AtomicUsize,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};

unsafe extern "C" {
    fn pthread_create(
        thread: *mut usize,
        attr: *const u8,
        start: extern "C" fn(*mut u8) -> *mut u8,
        arg: *mut u8,
    ) -> i32;
    fn pthread_detach(thread: usize) -> i32;
}

/// The most threads that lie idle at once. Tasks that read files in turn need
/// one for each call under way, and most of those are busy; past this, a
/// thread costs what it did before.
const MOST: usize = 8;

/// How long a thread lies idle, in nanoseconds.
const REST: i64 = 1_000_000_000;

/// A thread that ran one task's job and then another's would order the two
/// tasks for the thread sanitizer, and hide a race between them, where it
/// knows of no order but a hand-off (`races.rs`). There each job gets a thread.
const KEEP: usize = if cfg!(all(agl_sanitize_thread, not(agl_sanitize_workers))) {
    0
} else {
    MOST
};

/// The program's own.
pub(crate) static HELPERS: Helpers = Helpers::new(KEEP, REST);

/// Nobody has it, and its gate is not set up.
const NEW: usize = 0;
/// A thread sets its gate up.
const SETUP: usize = 1;
/// Nobody has it.
const FREE: usize = 2;
/// A thread has it, and waits there for a job or soon will. Any other word is
/// the job for that thread: the address of its record.
const IDLE: usize = 3;

pub(crate) struct Slot {
    word: AtomicUsize,
    gate: Gate,
}

pub(crate) struct Helpers {
    slots: [Slot; MOST],
    /// How many of the slots are in use.
    keep: usize,
    /// How long a thread lies idle, in nanoseconds.
    rest: i64,
    /// The threads made so far.
    #[cfg(test)]
    made: AtomicUsize,
    /// Whether to make none, as a host short of threads does.
    #[cfg(test)]
    refuse: core::sync::atomic::AtomicBool,
}

impl Helpers {
    pub(crate) const fn new(keep: usize, rest: i64) -> Helpers {
        Helpers {
            slots: [const {
                Slot {
                    word: AtomicUsize::new(NEW),
                    gate: Gate::new(),
                }
            }; MOST],
            keep,
            rest,
            #[cfg(test)]
            made: AtomicUsize::new(0),
            #[cfg(test)]
            refuse: core::sync::atomic::AtomicBool::new(false),
        }
    }

    fn slots(&self) -> impl Iterator<Item = &Slot> {
        self.slots.iter().take(self.keep)
    }

    /// Gives `job`, the address of a record, to an idle thread, or else to a
    /// new detached one that runs `thread` on it. False when none can be made:
    /// the job is then still the caller's.
    pub(crate) fn start(&self, job: *mut u8, thread: extern "C" fn(*mut u8) -> *mut u8) -> bool {
        for slot in self.slots() {
            let word = &slot.word;
            if word.load(Relaxed) == IDLE
                && word
                    .compare_exchange(IDLE, job.expose_provenance(), AcqRel, Relaxed)
                    .is_ok()
            {
                // The thread looks at the word with the gate held, before it
                // sleeps.
                slot.gate.lock().wake_one();
                return true;
            }
        }
        #[cfg(test)]
        if self.refuse.load(Relaxed) {
            return false;
        }
        let mut id = 0usize;
        // SAFETY: libc `pthread_create` with default attributes.
        if unsafe { pthread_create(&mut id, null(), thread, job) } != 0 {
            return false;
        }
        // SAFETY: the thread just made.
        unsafe { pthread_detach(id) };
        #[cfg(test)]
        self.made.fetch_add(1, Relaxed);
        true
    }

    /// Lists the calling thread as idle: from here on it may be given a job,
    /// which it takes with [`Helpers::next`]. `None` when enough others are.
    pub(crate) fn rest(&self) -> Option<&Slot> {
        self.slots().find(|slot| {
            let word = &slot.word;
            if word.compare_exchange(FREE, IDLE, AcqRel, Relaxed).is_ok() {
                return true;
            }
            if word.compare_exchange(NEW, SETUP, Relaxed, Relaxed).is_err() {
                return false;
            }
            slot.gate.begin();
            word.store(IDLE, Release);
            true
        })
    }

    /// The calling thread's next job, for which it waits in `slot`, where
    /// [`Helpers::rest`] put it. `None` when none came in time: the thread is
    /// then listed no more, and ends.
    pub(crate) fn next(&self, slot: &Slot) -> Option<*mut u8> {
        if let Some(job) = slot.take() {
            return Some(job);
        }
        let until = crate::cap::monotonic().saturating_add(self.rest);
        let held = slot.gate.lock();
        loop {
            if let Some(job) = slot.take() {
                return Some(job);
            }
            let left = until.saturating_sub(crate::cap::monotonic());
            if left > 0 {
                held.wait_for(left);
            } else if slot
                .word
                .compare_exchange(IDLE, FREE, Release, Relaxed)
                .is_ok()
            {
                return None;
            }
            // Else a job came just now.
        }
    }
}

impl Slot {
    /// The job that came for the thread that has this slot, which is free
    /// then.
    fn take(&self) -> Option<*mut u8> {
        let job = self.word.load(Acquire);
        if job == IDLE {
            return None;
        }
        self.word.store(FREE, Release);
        Some(core::ptr::with_exposed_provenance_mut(job))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::poll::Poller;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
    use std::time::{Duration, Instant};

    /// Helpers of the test's own, which last as the program's do.
    fn helpers(keep: usize, rest: Duration) -> &'static Helpers {
        let rest = rest.as_nanos().try_into().unwrap();
        Box::leak(Box::new(Helpers::new(keep, rest)))
    }

    const LONG: Duration = Duration::from_secs(600);

    /// Counts a run.
    extern "C" fn count(p: *mut u8) {
        // SAFETY: the test's counter.
        unsafe { &*p.cast::<AtomicU64>() }.fetch_add(1, SeqCst);
    }

    /// Runs until the test says so.
    extern "C" fn stuck(p: *mut u8) {
        // SAFETY: the test's flag.
        while !unsafe { &*p.cast::<AtomicBool>() }.load(SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Waits for job `j`. A wait whose wake is lost ends all the same, so it is
    /// the time over all that shows one.
    fn finish(p: &mut Poller, j: u64) {
        let start = Instant::now();
        while !p.finished(j) {
            assert!(p.wait(Some(60_000_000_000)));
            assert!(start.elapsed() < Duration::from_secs(60), "a lost wake");
        }
        assert!(p.take(j).is_some());
    }

    /// The slots that a thread has.
    fn idle(h: &Helpers) -> usize {
        let has = |s: &&Slot| s.word.load(SeqCst) == IDLE;
        h.slots.iter().filter(has).count()
    }

    fn wait_until(what: &str, f: impl Fn() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(60), "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn one_thread_runs_jobs_that_come_one_after_another() {
        let h = helpers(MOST, LONG);
        let mut p = Poller::with(h).unwrap();
        let runs = AtomicU64::new(0);
        for _ in 0..500 {
            let j = p
                .submit(count, (&raw const runs).cast_mut().cast())
                .unwrap();
            finish(&mut p, j);
        }
        assert_eq!(runs.load(SeqCst), 500);
        assert_eq!(h.made.load(SeqCst), 1);
    }

    #[test]
    fn an_idle_thread_ends_after_its_wait() {
        let h = helpers(MOST, Duration::from_millis(20));
        let mut p = Poller::with(h).unwrap();
        let runs = AtomicU64::new(0);
        let arg = (&raw const runs).cast_mut().cast();
        let j = p.submit(count, arg).unwrap();
        finish(&mut p, j);
        wait_until("it lies idle for good", || idle(h) == 0);
        let j = p.submit(count, arg).unwrap();
        finish(&mut p, j);
        assert_eq!(h.made.load(SeqCst), 2);
    }

    #[test]
    fn a_stuck_thread_holds_up_no_later_job() {
        let h = helpers(MOST, LONG);
        let mut p = Poller::with(h).unwrap();
        let (runs, go) = (AtomicU64::new(0), AtomicBool::new(false));
        let first = p.submit(stuck, (&raw const go).cast_mut().cast()).unwrap();
        for _ in 0..20 {
            let j = p
                .submit(count, (&raw const runs).cast_mut().cast())
                .unwrap();
            finish(&mut p, j);
        }
        assert_eq!(h.made.load(SeqCst), 2);
        assert!(!p.finished(first));
        go.store(true, SeqCst);
        finish(&mut p, first);
    }

    #[test]
    fn a_job_handed_over_as_the_wait_ends_still_runs() {
        extern "C" fn none(_: *mut u8) -> *mut u8 {
            core::ptr::null_mut()
        }
        // A wait of no time ends as it begins, again and again, while jobs
        // come as fast as they can.
        let h = helpers(MOST, Duration::ZERO);
        h.refuse.store(true, SeqCst);
        let over = AtomicBool::new(false);
        let job = 0u64;
        let (given, got) = std::thread::scope(|s| {
            let idler = s.spawn(|| {
                let mut got = 0;
                while !over.load(SeqCst) {
                    let slot = h.rest().expect("a job was left in a slot");
                    got += u32::from(h.next(slot).is_some());
                }
                got
            });
            let start = Instant::now();
            let mut given = 0;
            while start.elapsed() < Duration::from_millis(200) && !idler.is_finished() {
                given += u32::from(h.start((&raw const job).cast_mut().cast(), none));
            }
            over.store(true, SeqCst);
            (given, idler.join().unwrap())
        });
        assert_eq!(given, got);
    }

    /// Workers start jobs at the same time, with no lock between them, so two
    /// go for one slot, and one may wake a slot whose thread has changed.
    #[test]
    fn jobs_from_many_threads_each_run_once() {
        const THREADS: u64 = 6;
        const BURSTS: u64 = 60;
        fn work(h: &'static Helpers) {
            let mut p = Poller::with(h).unwrap();
            for burst in 0..BURSTS {
                let runs: Vec<_> = (0..=burst % 4).map(|_| AtomicU64::new(0)).collect();
                let submit =
                    |r: &AtomicU64| p.submit(count, (&raw const *r).cast_mut().cast()).unwrap();
                let jobs: Vec<u64> = runs.iter().map(submit).collect();
                for j in jobs {
                    finish(&mut p, j);
                }
                assert!(runs.iter().all(|r| r.load(SeqCst) == 1));
            }
        }
        for (keep, rest) in [(1, 0), (2, 20), (MOST, 5), (MOST, 200)] {
            let h = helpers(keep, Duration::from_micros(rest));
            // Joined, as the thread sanitizer cannot follow how `std` frees a
            // thread that is not.
            let threads: Vec<_> = (0..THREADS)
                .map(|_| std::thread::spawn(move || work(h)))
                .collect();
            for t in threads {
                t.join().unwrap();
            }
        }
    }

    #[test]
    fn no_more_threads_lie_idle_than_are_kept() {
        let h = helpers(2, LONG);
        let mut p = Poller::with(h).unwrap();
        let go = AtomicBool::new(false);
        let arg = (&raw const go).cast_mut().cast();
        let jobs: Vec<u64> = (0..5).map(|_| p.submit(stuck, arg).unwrap()).collect();
        assert_eq!(h.made.load(SeqCst), 5);
        go.store(true, SeqCst);
        for j in jobs {
            finish(&mut p, j);
        }
        assert_eq!(idle(h), 2);
    }

    #[test]
    fn a_job_that_gets_no_thread_is_the_callers_again() {
        let h = helpers(MOST, LONG);
        let mut p = Poller::with(h).unwrap();
        h.refuse.store(true, SeqCst);
        let runs = AtomicU64::new(0);
        let arg = (&raw const runs).cast_mut().cast();
        assert!(p.submit(count, arg).is_none());
        #[cfg(agl_sanitize)]
        assert_eq!(p.out(), 0);
        h.refuse.store(false, SeqCst);
        let j = p.submit(count, arg).unwrap();
        finish(&mut p, j);
        // An idle thread takes a job even when no more can be made.
        h.refuse.store(true, SeqCst);
        let j = p.submit(count, arg).unwrap();
        finish(&mut p, j);
        assert_eq!(runs.load(SeqCst), 2);
    }

    #[test]
    fn a_job_starts_without_the_error_of_the_one_before() {
        extern "C" fn fails(_: *mut u8) {
            crate::poll::set_errno(9);
        }
        extern "C" fn looks(p: *mut u8) {
            // SAFETY: the test's counter.
            let seen = unsafe { &*p.cast::<AtomicU64>() };
            seen.store(crate::poll::errno().try_into().unwrap(), SeqCst);
        }
        let h = helpers(MOST, LONG);
        let mut p = Poller::with(h).unwrap();
        let seen = AtomicU64::new(1);
        let arg = (&raw const seen).cast_mut().cast();
        for run in [fails, looks] {
            let run: extern "C" fn(*mut u8) = run;
            let j = p.submit(run, arg).unwrap();
            finish(&mut p, j);
        }
        assert_eq!(h.made.load(SeqCst), 1);
        assert_eq!(seen.load(SeqCst), 0);
    }
}
