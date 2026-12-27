//! `List.par_map` on several workers (DOC-SPEC 11 Data parallelism; design
//! 997, choice 7). The program cannot tell it from `map`: the results are the
//! same, and so is the trap, that of the first item that has one.
//!
//! The task that calls it starts alone, a chunk of items at a time. After
//! [`ALONE`], once what others would save it is worth waking them ([`helpers`]),
//! it opens a *job*, wakes as many idle workers as that pays for, and takes
//! chunks of its own until none is left. Then it waits for the
//! others, while its worker runs other tasks. Chunks are handed out in order.
//! So when an item traps, every item before it is some worker's already, and
//! *stop*, the first such item, is known once all have left. `map` never
//! reaches those after it, and one may take for ever, so whoever runs one
//! gives it up: at an item's start, at a loop's check, or at a call
//! ([`Head::past`](crate::head::Head::past)). The emitted loop then goes on as
//! `map` from *stop*, which traps again, now with its report.
//!
//! The other workers, the *helpers*, run nothing else. They never touch the
//! scheduler, and of a job only until they leave it. A `par_map` in an item of
//! another, in a `with` body or in a constant's initializer runs as `map`:
//! the first would wait for workers that are busy, and nothing may switch in
//! the others. Under a simulated `Io` one worker runs everything.

use crate::grow::Grow;
use crate::wake::Waiters;
use core::cell::Cell;
use core::sync::atomic::{
    AtomicI64, AtomicUsize,
    Ordering::{Relaxed, SeqCst},
};

/// How long the caller runs items alone at least, in nanoseconds, so that it
/// knows what one takes.
const ALONE: i64 = 20_000;

/// How long a chunk of the caller's is to take while it is alone, in
/// nanoseconds. After each it asks again if help pays.
const LOOK: i64 = 10_000;

/// How long it is to take at least where the items allow, in nanoseconds, so
/// that to ask again costs little beside it.
const GLANCE: i64 = 250;

/// How long a chunk of a job's is to take, in nanoseconds.
const CHUNK: i64 = 50_000;

/// What a job has to save its caller, in nanoseconds: a wake costs it a few
/// microseconds, and it may wait at the end for an item that began late.
const PAYS: i64 = 20_000;

/// How much work there is to be for each helper but the first, in nanoseconds.
const SHARE: i64 = 40_000;

/// The most workers `AGL_WORKERS` may ask for.
const MOST: usize = 256;

/// How many workers `asked`, the value of `AGL_WORKERS`, stands for; `None`
/// when it is to be ignored.
fn workers(asked: &str) -> Option<usize> {
    asked.parse().ok().filter(|n| (1..=MOST).contains(n))
}

/// How many of the `most` helpers are to take part in `left` items of about
/// `each` nanoseconds: one for each [`SHARE`] of work, but no more than there
/// are items beside the caller's own. None when they would save the caller less
/// than [`PAYS`].
fn helpers(each: i64, left: i64, most: i64) -> i64 {
    let share = (each.saturating_mul(left) / SHARE).max(1);
    let k = most.min(left - 1).min(share);
    if k < 1 || each.saturating_mul(left * k / (k + 1)) < PAYS {
        return 0;
    }
    k
}

/// How many of the `left` items the caller runs before it asks again if help
/// pays, after a chunk of `step` whose items took `each` nanoseconds. It is a
/// small part of them, as those to come may take far longer than those before.
fn next_step(step: i64, each: i64, left: i64) -> i64 {
    let part = (left / 16).max(GLANCE / each).min(left / 2);
    (2 * step).min(LOOK / each).min(part).max(1)
}

/// What a worker does for a job. The emitted code writes the first field and
/// reads what the second names (`agl-llvm` `par.rs`).
#[repr(C)]
pub(crate) struct Turn {
    /// The item it is at.
    at: Cell<i64>,
    /// The last item that `map` reaches, as far as is known.
    stop: *const AtomicI64,
    /// Whether it is a helper's.
    helps: bool,
    /// The frame room of its task ([`crate::head::Frames`]).
    room: *const AtomicUsize,
    /// The job's next, under [`SCHED`](run).
    next: Cell<*const Turn>,
}

impl Turn {
    fn new(stop: &AtomicI64, helps: bool, room: &AtomicUsize) -> Turn {
        Turn {
            at: Cell::new(0),
            stop,
            helps,
            room,
            next: Cell::new(core::ptr::null()),
        }
    }

    /// Whether `map` never reaches the item it is at.
    pub(crate) fn past(&self) -> bool {
        // SAFETY: the job outlives its turns.
        self.at.get() > unsafe { &*self.stop }.load(SeqCst)
    }

    /// Has the task of this turn look at *stop*, just stored, before its next
    /// call opens a frame. Any thread may ask, while the turn is in the job.
    fn look(&self) {
        // SAFETY: the task's head, which it does not leave before the job.
        unsafe { &*self.room }.store(0, SeqCst);
        // Where a test's other thread may come in, were *stop* yet to be stored.
        #[cfg(test)]
        std::thread::yield_now();
    }
}

/// `map` reaches no item after `i`: stores that in `stop`, and only then has
/// `turn` and those after it look ([`crate::head::Head::set_room`]). None of
/// them leaves the job meanwhile.
fn stop_after(stop: &AtomicI64, i: i64, mut turn: *const Turn) {
    stop.store(i, SeqCst);
    // SAFETY: null, or a turn in the job.
    while let Some(t) = unsafe { turn.as_ref() } {
        t.look();
        turn = t.next.get();
    }
}

/// The items of a job yet to be handed out.
struct Items {
    next: AtomicI64,
    n: i64,
}

impl Items {
    /// The next chunk, for one of `workers` that takes `each` nanoseconds an
    /// item: about [`CHUNK`] long, but at most its half share of what is left,
    /// so that the last chunks are short. `None` when none is left at or
    /// before `stop`.
    fn claim(&self, stop: i64, each: i64, workers: i64) -> Option<(i64, i64)> {
        let mut from = self.next.load(Relaxed);
        loop {
            if from >= self.n || from > stop {
                return None;
            }
            let most = (self.n - from) / (2 * workers.max(1));
            let to = from + (CHUNK / each.max(1)).min(most).max(1);
            match (self.next).compare_exchange_weak(from, to, Relaxed, Relaxed) {
                Ok(_) => return Some((from, to)),
                Err(now) => from = now,
            }
        }
    }

    /// How many are left at or before `stop`.
    fn left(&self, stop: i64) -> i64 {
        (self.n.min(stop.saturating_add(1)) - self.next.load(Relaxed)).max(0)
    }
}

/// Runs of items whose results are stored, each `from` up to `to`.
struct Made(Grow<(i64, i64)>);

impl Made {
    const fn new() -> Made {
        Made(Grow::new())
    }

    fn add(&mut self, from: i64, to: i64) {
        if from >= to {
            return;
        }
        match self.0.as_mut_slice().last_mut() {
            Some(last) if last.1 == from => last.1 = to,
            _ => self.0.push((from, to)),
        }
    }

    /// Calls `f` with each item from `first` on, and forgets them all.
    fn drain(&mut self, first: i64, mut f: impl FnMut(i64)) {
        for (from, to) in self.0.as_slice() {
            (*from.max(&first)..*to).for_each(&mut f);
        }
        self.0.free();
    }
}

/// What a caller waits on once it has no chunk left. Its worker's alone.
// reason: the unit tests build without the callers.
#[cfg_attr(test, allow(dead_code))]
pub(crate) struct Parked {
    over: Cell<bool>,
    waiter: Waiters,
}

// reason: as above.
#[cfg_attr(test, allow(dead_code))]
impl Parked {
    const fn new() -> Parked {
        Parked {
            over: Cell::new(false),
            waiter: Waiters::new(),
        }
    }

    /// Whether every helper has left the job, as a decision saw.
    pub(crate) fn over(&self) -> bool {
        self.over.get()
    }

    /// The list the caller's node waits in.
    pub(crate) fn waiter(&self) -> *mut Waiters {
        (&raw const self.waiter).cast_mut()
    }

    /// Every helper has left: the caller can go on.
    fn end(&self) {
        if !self.over.replace(true) {
            self.waiter.wake();
        }
    }
}

#[cfg(not(test))]
pub(crate) use run::{
    asks, await_end, count_workers, given_up, helps, latch, polled, rest, waits_for,
};

/// The calls, the helpers and what they share.
#[cfg(not(test))]
pub(crate) mod run {
    use super::{ALONE, Items, Made, Parked, Turn, helpers, next_step, stop_after, workers};
    use crate::chan::Wait;
    use crate::count::{self, Drop};
    use crate::gate::Gate;
    use crate::head::{self, Report, head};
    use crate::lock::Lock;
    use crate::worker::Worker;
    use crate::{arch, cap, cstr, fiber, getenv, list, poll, pool, sched, stacks};
    use core::cell::{Cell, UnsafeCell};
    use core::ptr::{from_ref, null, null_mut};
    use core::sync::atomic::{
        AtomicBool, AtomicI64, AtomicPtr, AtomicUsize,
        Ordering::{Relaxed, SeqCst},
    };

    unsafe extern "C" {
        fn pthread_create(
            thread: *mut usize,
            attr: *const u8,
            start: extern "C" fn(*mut u8) -> *mut u8,
            arg: *mut u8,
        ) -> i32;
        fn pthread_detach(thread: usize) -> i32;
        static agl_stack_mask: i64;
    }

    /// The `trapped` of a call that had no trap.
    const NO_TRAP: i64 = -1;

    /// A `par_map` as the emitted code hands it over (`agl-llvm` `par.rs`).
    #[repr(C)]
    pub struct Call {
        /// Runs the items of this call from the third argument up to the
        /// fourth, each on its turn. Gives how far it came, or a negative
        /// number when an item trapped or was given up in the middle.
        run: extern "C" fn(*const Call, *const Turn, i64, i64) -> i64,
        items: *mut u8,
        /// The release helper of the list `items`.
        drop_items: Drop,
        code: *const u8,
        env: *mut u8,
        /// The results' list, of length 0 and with room for `n`.
        out: *mut u8,
        /// The size of a result, and its release helper.
        size: i64,
        drop_result: Drop,
        n: i64,
        trapped: i64,
        site: i32,
    }

    impl Call {
        /// Where the result of item `i` goes.
        fn result(&self, i: i64) -> *mut u8 {
            // SAFETY: inside the list's room.
            unsafe { self.out.add(list::HEAD + (i * self.size) as usize) }
        }
    }

    /// A `par_map` that other workers may take part in, in its caller's frame.
    pub(crate) struct Job {
        call: *const Call,
        items: Items,
        stop: AtomicI64,
        /// Nanoseconds an item took the caller, alone.
        each: i64,
        /// How many helpers it called.
        called: AtomicI64,
        /// The caller's calls, base and seed, which each helper starts with, so
        /// that an item has as many calls left on it as under `map`.
        depth: usize,
        base: usize,
        seed: u64,
        /// What [`SCHED`] guards: the turns in the job, the results made, and
        /// the next open job.
        turns: Cell<*const Turn>,
        made: UnsafeCell<Made>,
        next: Cell<*const Job>,
        /// The caller has parked ([`SCHED`]); the last to leave says so.
        parked: Cell<bool>,
        waits: UnsafeCell<Parked>,
    }

    /// The open jobs, and what of them is not atomic.
    static SCHED: Lock = Lock::new();
    static JOBS: AtomicPtr<Job> = AtomicPtr::new(null_mut());

    /// How many workers the program may have, the first included.
    static WORKERS: AtomicUsize = AtomicUsize::new(1);

    /// Where helpers sleep, and who waits for them to. It guards the next
    /// five.
    static IDLE: Gate = Gate::new();
    /// Counts the calls for helpers.
    static OPENED: AtomicUsize = AtomicUsize::new(0);
    /// How many helpers there are, and how many the open jobs called.
    static HELPERS: AtomicUsize = AtomicUsize::new(0);
    static CALLED: AtomicUsize = AtomicUsize::new(0);
    static ASLEEP: AtomicUsize = AtomicUsize::new(0);
    static RESTING: AtomicBool = AtomicBool::new(false);

    /// Whether the last left a job whose caller is parked, since
    /// [`latch`]; and where the first worker sleeps for it.
    static ENDED: AtomicBool = AtomicBool::new(false);
    static END: Gate = Gate::new();
    /// Whether the first worker is about to wait on the poller, which then has
    /// to be interrupted ([`polled`]).
    static POLLED: AtomicBool = AtomicBool::new(false);

    /// How many jobs are open, and how many callers are parked. The first
    /// worker's alone.
    static OPEN: AtomicUsize = AtomicUsize::new(0);
    static PARKED: AtomicUsize = AtomicUsize::new(0);

    /// Reads `AGL_WORKERS`: 1 to 256 workers. Anything else is ignored, and
    /// there is one.
    pub(crate) fn count_workers() {
        // SAFETY: libc `getenv` with a NUL-terminated name, whose value
        // is NUL-terminated.
        let p = unsafe { getenv(c"AGL_WORKERS".as_ptr().cast()) };
        if p.is_null() || cfg!(all(agl_sanitize_thread, not(agl_sanitize_workers))) {
            return;
        }
        if let Some(n) = core::str::from_utf8(cstr(p)).ok().and_then(workers) {
            WORKERS.store(n, Relaxed);
        }
    }

    /// Whether the running task is to raise, as the item it runs is given up.
    /// Where it cannot, its next count of a loop asks again.
    pub(crate) fn given_up() -> bool {
        let h = head();
        let past = h.past();
        if past {
            h.ask_soon();
        }
        past
    }

    /// Whether the caller is a helper, which has no task.
    pub(crate) fn helps() -> bool {
        // SAFETY: null, or the turn of a caller's or helper's frame.
        unsafe { head().turn.get().as_ref() }.is_some_and(|t| t.helps)
    }

    /// Whether loops are to ask if they are given up.
    pub(crate) fn asks() -> bool {
        OPEN.load(Relaxed) > 0
    }

    /// Whether a parked caller waits for helpers.
    pub(crate) fn waits_for() -> bool {
        PARKED.load(Relaxed) > 0
    }

    /// Runs the items of `call` with the help of other workers, and gives the
    /// one that the emitted loop goes on from: the first that trapped, or how
    /// many there are, or 0 where this is `map`. The results before it are in
    /// the list, whose length says so.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_par(call: *mut Call) -> i64 {
        // SAFETY: the emitted frame's record, filled in.
        let c = unsafe { &mut *call };
        let h = head();
        if WORKERS.load(Relaxed) < 2
            || c.n < 2
            || crate::simulated()
            || sched::held()
            || !h.turn.get().is_null()
        {
            return 0;
        }
        let stop = AtomicI64::new(i64::MAX);
        let turn = Turn::new(&stop, false, &h.frames.cap);
        h.turn.set(&raw const turn);
        let began = cap::agl_rt_clock_now();
        let (mut done, mut step, mut trapped) = (0, 1, false);
        let (mut now, mut opens) = (began, None);
        while done < c.n && !trapped && opens.is_none() {
            let (to, raised) = chunk(c, &turn, done, c.n.min(done + step));
            let then = cap::agl_rt_clock_now();
            let each = ((then - now) / (to - done).max(1)).max(1);
            (now, done, trapped) = (then, to, raised);
            step = next_step(step, each, c.n - done);
            let pays = now - began >= ALONE && helpers(each, c.n - done, most_helpers()) > 0;
            opens = pays.then_some(each);
        }
        h.turn.set(null());
        if let Some(each) = opens.filter(|_| !trapped) {
            (done, trapped) = open(c, done, each);
        }
        if trapped {
            c.trapped = done;
        }
        list::set_len(c.out, done as usize);
        done
    }

    /// The emitted loop ran every item. One that trapped before did not now,
    /// though its function is pure: a debug build says so.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_par_done(call: *const Call) {
        // SAFETY: as in `agl_rt_par`.
        if cfg!(agl_audit) && unsafe { &*call }.trapped != NO_TRAP {
            sched::run::internal(b"an item of a `par_map` trapped once only");
        }
    }

    /// Runs items `from` up to `to` of `call` on `turn`, the head's: how far it
    /// came, and whether it raised there. What a raise leaves is put right.
    fn chunk(call: &Call, turn: &Turn, from: i64, to: i64) -> (i64, bool) {
        let h = head();
        let depth = h.frames.depth.get();
        let (report, pending) = (h.report.replace(Report::NONE), h.pending.replace(false));
        let came = (call.run)(call, turn, from, to);
        h.report.replace(report).drop();
        h.pending.set(pending);
        if came < 0 {
            h.frames.depth.set(depth);
            h.ask_anew();
            return (turn.at.get(), true);
        }
        (came, false)
    }

    /// Runs the items of `call` from `from` on, which take about `each`
    /// nanoseconds, with whoever is idle: the item the loop goes on from, and
    /// whether that one trapped.
    fn open(call: &Call, from: i64, each: i64) -> (i64, bool) {
        let h = head();
        // An owner more, so that the walk marks each and all it reaches: other
        // workers will add and drop owners of what is inside.
        count::retain(call.env);
        count::retain(call.items);
        count::cross_env(call.env);
        let items = (&raw const call.items).cast_mut().cast::<u8>();
        count::cross_value(items, call.drop_items);
        let job = Job {
            call,
            items: Items {
                next: AtomicI64::new(from),
                n: call.n,
            },
            stop: AtomicI64::new(i64::MAX),
            each,
            called: AtomicI64::new(0),
            depth: h.frames.depth.get(),
            base: h.base.get(),
            seed: h.seed.get(),
            turns: Cell::new(null()),
            made: UnsafeCell::new(Made::new()),
            next: Cell::new(null()),
            parked: Cell::new(false),
            waits: UnsafeCell::new(Parked::new()),
        };
        let turn = Turn::new(&job.stop, false, &h.frames.cap);
        {
            let _held = SCHED.lock();
            job.join(&turn);
            job.next.set(JOBS.load(Relaxed));
            JOBS.store(from_ref(&job).cast_mut(), Relaxed);
        }
        OPEN.store(OPEN.load(Relaxed) + 1, Relaxed);
        sched::run::flag_loops();
        job.call(each);
        job.work(&turn);
        if !job.leave(&turn, true) {
            PARKED.store(PARKED.load(Relaxed) + 1, Relaxed);
            sched::run::wait_for_job(Wait::Par(job.waits.get()));
            PARKED.store(PARKED.load(Relaxed) - 1, Relaxed);
        }
        {
            let _held = SCHED.lock();
            unlink(&job);
        }
        {
            let _held = IDLE.lock();
            CALLED.store(
                CALLED.load(Relaxed) - job.called.load(Relaxed) as usize,
                Relaxed,
            );
        }
        OPEN.store(OPEN.load(Relaxed) - 1, Relaxed);
        sched::run::flag_loops();
        let stop = job.stop.load(Relaxed);
        let trapped = stop != i64::MAX;
        // SAFETY: every other has left the job.
        let made = unsafe { &mut *job.made.get() };
        made.drain(stop, |i| {
            if let Some(drop) = call.drop_result {
                drop(call.result(i));
            }
        });
        count::agl_rt_release_env(call.env);
        if let Some(drop) = call.drop_items {
            drop(items);
        }
        (if trapped { stop } else { call.n }, trapped)
    }

    /// Takes `job` off the open ones, under [`SCHED`].
    fn unlink(job: &Job) {
        let me = from_ref(job);
        if core::ptr::eq(JOBS.load(Relaxed), me) {
            JOBS.store(job.next.get().cast_mut(), Relaxed);
            return;
        }
        let mut at = JOBS.load(Relaxed).cast_const();
        // SAFETY: open jobs, whose callers wait for this lock to close them.
        while let Some(j) = unsafe { at.as_ref() } {
            if core::ptr::eq(j.next.get(), me) {
                j.next.set(job.next.get());
                return;
            }
            at = j.next.get();
        }
    }

    impl Job {
        /// Adds `turn` to the job, under [`SCHED`], for the calling task.
        fn join(&self, turn: &Turn) {
            turn.next.set(self.turns.get());
            self.turns.set(turn);
            head().turn.set(turn);
        }

        /// Calls more helpers where the items left, now that one takes `each`
        /// nanoseconds, pay for more than were called.
        fn call(&self, each: i64) {
            let k = helpers(
                each,
                self.items.left(self.stop.load(Relaxed)),
                most_helpers(),
            );
            let was = self.called.fetch_max(k, Relaxed);
            if k > was {
                call_helpers((k - was) as usize);
            }
        }

        /// Takes chunks until none is left.
        fn work(&self, turn: &Turn) {
            // SAFETY: the caller's record, which outlives the job.
            let call = unsafe { &*self.call };
            let mut each = self.each;
            let mut made = Made::new();
            let mut now = cap::agl_rt_clock_now();
            while let Some((from, to)) =
                self.items
                    .claim(self.stop.load(Relaxed), each, self.called.load(Relaxed) + 1)
            {
                let (came, raised) = chunk(call, turn, from, to);
                if turn.helps {
                    // The caller's own stay with the task that made them.
                    (from..came).for_each(|i| count::cross_value(call.result(i), call.drop_result));
                }
                if call.drop_result.is_some() {
                    made.add(from, came);
                }
                if raised {
                    self.stop_at(came);
                }
                let then = cap::agl_rt_clock_now();
                each = ((then - now) / (came - from).max(1)).max(1);
                now = then;
                if !raised {
                    self.call(each);
                }
            }
            if made.0.len() > 0 {
                let _held = SCHED.lock();
                // SAFETY: under the lock.
                let all = unsafe { &mut *self.made.get() };
                (made.0.as_slice().iter()).for_each(|(from, to)| all.add(*from, *to));
            }
            made.0.free();
        }

        /// Item `i` raised. Unless it was given up, `map` reaches none after
        /// it, and whoever runs one is to look.
        fn stop_at(&self, i: i64) {
            let _held = SCHED.lock();
            if i > self.stop.load(Relaxed) {
                return;
            }
            // A turn leaves the job under the lock.
            stop_after(&self.stop, i, self.turns.get());
        }

        /// The calling task is done with the job. For the caller of the
        /// `par_map`, whether all are; else it is to park. A helper touches
        /// nothing of the job after this, for the caller may free it.
        fn leave(&self, turn: &Turn, caller: bool) -> bool {
            let h = head();
            let held = SCHED.lock();
            let me = from_ref(turn);
            if core::ptr::eq(self.turns.get(), me) {
                self.turns.set(turn.next.get());
            } else {
                let mut at = self.turns.get();
                // SAFETY: a turn leaves the job under the lock.
                while let Some(t) = unsafe { at.as_ref() } {
                    if core::ptr::eq(t.next.get(), me) {
                        t.next.set(turn.next.get());
                        break;
                    }
                    at = t.next.get();
                }
            }
            h.turn.set(null());
            h.set_room(h.room());
            let last = self.turns.get().is_null();
            if caller {
                self.parked.set(!last);
                return last;
            }
            let ends = last && self.parked.get();
            drop(held);
            if ends {
                ended();
            }
            last
        }
    }

    /// The last left a job whose caller is parked: wakes the first worker.
    fn ended() {
        ENDED.store(true, SeqCst);
        if POLLED.load(SeqCst) {
            poll::interrupt();
        }
        END.lock().wake_all();
    }

    /// The first worker decides what runs next: queues the callers whose jobs
    /// are over.
    pub(crate) fn latch() {
        if !ENDED.load(Relaxed) || !ENDED.swap(false, SeqCst) {
            return;
        }
        let _held = SCHED.lock();
        let mut at = JOBS.load(Relaxed).cast_const();
        // SAFETY: open jobs, closed on this worker alone.
        while let Some(j) = unsafe { at.as_ref() } {
            if j.parked.get() && j.turns.get().is_null() {
                // SAFETY: this worker's alone.
                unsafe { &*j.waits.get() }.end();
            }
            at = j.next.get();
        }
    }

    /// Nothing can run before a job ends: sleeps until one may have.
    pub(crate) fn await_end() {
        let held = END.lock();
        while !ENDED.load(SeqCst) {
            held.wait();
        }
    }

    /// Runs `wait`, which waits on the poller, unless a job ended already. One
    /// that ends meanwhile interrupts it.
    pub(crate) fn polled(wait: impl FnOnce()) {
        POLLED.store(true, SeqCst);
        if !ENDED.load(SeqCst) {
            wait();
        }
        POLLED.store(false, SeqCst);
    }

    /// How many helpers the program may have.
    fn most_helpers() -> i64 {
        WORKERS.load(Relaxed) as i64 - 1
    }

    /// Wakes `k` more helpers for an open job, and makes those missing.
    fn call_helpers(k: usize) {
        {
            let held = IDLE.lock();
            CALLED.store(CALLED.load(Relaxed) + k, Relaxed);
            OPENED.store(OPENED.load(Relaxed) + 1, Relaxed);
            (0..k.min(ASLEEP.load(Relaxed))).for_each(|_| held.wake_one());
        }
        make_helper();
    }

    /// Makes a helper, which makes the next, if the open jobs called more than
    /// there are and the program is not at its end.
    fn make_helper() {
        {
            let _held = IDLE.lock();
            let there = HELPERS.load(Relaxed);
            let wanted = CALLED.load(Relaxed).min(WORKERS.load(Relaxed) - 1);
            if there >= wanted || RESTING.load(Relaxed) {
                return;
            }
            HELPERS.store(there + 1, Relaxed);
        }
        let mut thread = 0usize;
        // SAFETY: libc `pthread_create` with default attributes, and a detach
        // of the thread it made.
        unsafe {
            if pthread_create(&mut thread, null(), begin, null_mut()) != 0 {
                return no_helper();
            }
            pthread_detach(thread);
        }
    }

    /// A helper could not start. The program goes on with the workers it has,
    /// and asks the host for no more.
    fn no_helper() {
        let held = IDLE.lock();
        HELPERS.store(HELPERS.load(Relaxed) - 1, Relaxed);
        WORKERS.store(HELPERS.load(Relaxed) + 1, Relaxed);
        held.wake_all();
    }

    /// A helper's thread: makes the next, then what it needs of its own, which
    /// lasts as long as the process, and goes on on a stack like a task's.
    extern "C" fn begin(_: *mut u8) -> *mut u8 {
        make_helper();
        // SAFETY: a constant the emitted module defines.
        let len = unsafe { agl_stack_mask } as usize + 1;
        let Some(stack) = stacks::map_stack(len) else {
            no_helper();
            return null_mut();
        };
        crate::fault_stack();
        let w = crate::sys::alloc(size_of::<Worker>()).cast::<Worker>();
        fiber::never_freed(w.cast());
        let mut never = null_mut();
        // SAFETY: a fresh block for the worker, and a new stack, which this
        // one is left for for good.
        unsafe {
            w.write(Worker::new());
            (*w).begin();
            let h = head::lay(stack, len, 0);
            (*h).worker.store(w, Relaxed);
            let sp = arch::init_stack(h.cast(), helper, null_mut());
            fiber::leave(stack, len);
            arch::switch(&raw mut never, sp);
        }
        null_mut()
    }

    /// What a helper runs: takes part in a job, or sleeps until one opens.
    extern "C" fn helper(_: *mut u8) -> ! {
        fiber::arrive();
        loop {
            let seen = {
                let _held = IDLE.lock();
                OPENED.load(Relaxed)
            };
            while help() {}
            pool::sleeps(&crate::worker::worker().heap, || {
                let held = IDLE.lock();
                ASLEEP.store(ASLEEP.load(Relaxed) + 1, Relaxed);
                if RESTING.load(Relaxed) && ASLEEP.load(Relaxed) == HELPERS.load(Relaxed) {
                    held.wake_all();
                }
                while OPENED.load(Relaxed) == seen {
                    held.wait();
                }
                ASLEEP.store(ASLEEP.load(Relaxed) - 1, Relaxed);
            });
        }
    }

    /// Takes part in an open job with items left; false when there is none.
    fn help() -> bool {
        let h = head();
        let held = SCHED.lock();
        let mut at = JOBS.load(Relaxed).cast_const();
        // SAFETY: open jobs, closed under the lock.
        let job = loop {
            match unsafe { at.as_ref() } {
                Some(j) if j.items.left(j.stop.load(Relaxed)) > 0 => break j,
                Some(j) => at = j.next.get(),
                None => return false,
            }
        };
        h.frames.depth.set(job.depth);
        h.base.set(job.base);
        h.seed.set(job.seed);
        let turn = Turn::new(&job.stop, true, &h.frames.cap);
        job.join(&turn);
        drop(held);
        job.work(&turn);
        #[cfg(agl_counts)]
        (h.ledger).check(|| {}, || crate::err(b"a worker of a `par_map`"));
        job.leave(&turn, false);
        h.end().drop();
        true
    }

    /// The program ends: waits until every helper sleeps, so that what they
    /// counted can be summed.
    pub(crate) fn rest() {
        let held = IDLE.lock();
        RESTING.store(true, Relaxed);
        while ASLEEP.load(Relaxed) < HELPERS.load(Relaxed) {
            held.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::head::Head;
    use crate::worker::threads::{Meeting, at_once};

    /// The owner of a frame room sets it while another thread, whose item
    /// trapped, stores *stop* and closes the room. Whichever comes first, the
    /// room is closed when both are done, so the owner's next call looks.
    #[test]
    fn a_room_set_as_an_item_is_given_up_ends_closed() {
        const ROUNDS: usize = 20_000;
        struct Shared(Head, AtomicI64, Cell<*const Turn>);
        // SAFETY: the second thread changes the atomics alone.
        unsafe impl Sync for Shared {}
        let s = Shared(
            Head::new(0),
            AtomicI64::new(i64::MAX),
            Cell::new(core::ptr::null()),
        );
        let turn = Turn::new(&s.1, true, &s.0.frames.cap);
        turn.at.set(5);
        s.0.turn.set(&raw const turn);
        s.2.set(&raw const turn);
        let (start, end) = (Meeting::new(2), Meeting::new(2));
        let open = AtomicUsize::new(0);
        let s = &s;
        at_once(2, |me| {
            for round in 1..=ROUNDS {
                if me == 0 {
                    s.1.store(i64::MAX, SeqCst);
                }
                start.wait(round);
                // Each is first in some rounds, by a few instructions.
                let late = if me == 0 { round % 64 } else { round / 64 % 64 };
                (0..late).for_each(|_| core::hint::spin_loop());
                if me == 0 {
                    s.0.set_room(64);
                } else {
                    stop_after(&s.1, 3, s.2.get());
                }
                end.wait(round);
                if me == 0 && s.0.frames.cap.load(Relaxed) != 0 {
                    open.fetch_add(1, Relaxed);
                }
            }
        });
        s.0.turn.set(core::ptr::null());
        assert_eq!(open.into_inner(), 0, "rooms left open");
    }

    #[test]
    fn an_item_after_the_first_trap_is_past_and_its_room_shut() {
        let (stop, room) = (AtomicI64::new(i64::MAX), AtomicUsize::new(9));
        let turn = Turn::new(&stop, false, &room);
        turn.at.set(4);
        assert!(!turn.past());
        for (first, past) in [(5, false), (4, false), (3, true)] {
            stop.store(first, SeqCst);
            assert_eq!(turn.past(), past, "the first trap is that of {first}");
        }
        turn.look();
        assert_eq!(room.into_inner(), 0);
    }

    #[test]
    fn helpers_are_called_where_they_save_more_than_they_cost() {
        let (us, ms) = (1_000, 1_000_000);
        for (each, left, most, want) in [
            // The end of a short call.
            (10 * us, 2, 9, 0),
            (16 * us, 1, 255, 0),
            (8 * us, 7, 9, 1),
            // One item is the caller's own, however long.
            (50 * ms, 1, 9, 0),
            // Few long items: a worker for each.
            (50 * ms, 3, 9, 2),
            (50 * ms, 9, 9, 8),
            (50 * ms, 9, 3, 3),
            // No more than the work is worth.
            (10 * us, 100, 255, 25),
            (us, 1_000_000, 255, 255),
            // Nor where one worker runs everything, or a clock went mad.
            (50 * ms, 9, 0, 0),
            (i64::MAX, 9, 9, 8),
        ] {
            assert_eq!(helpers(each, left, most), want, "{left} of {each} ns");
        }
    }

    #[test]
    fn the_caller_asks_again_before_it_runs_out_of_items() {
        for (step, each, left, want) in [
            (1, 10, 10_000, 2),
            // No longer than a look takes.
            (512, 10, 100_000, 1_000),
            (1, LOOK * 5, 10_000, 1),
            // Quick items so far say nothing of the ones to come.
            (512, 10, 1_600, 100),
            // To ask costs something too.
            (512, 10, 100, 25),
            (512, 10, 30, 15),
            (512, 10, 3, 1),
            (512, 10, 1, 1),
            (512, 10, 0, 1),
        ] {
            assert_eq!(
                next_step(step, each, left),
                want,
                "{step}, {left} of {each} ns"
            );
        }
    }

    #[test]
    fn workers_are_1_to_256_or_the_value_is_ignored() {
        for no in [
            "",
            "0",
            "257",
            "x",
            "-1",
            "4 ",
            "4x",
            "99999999999999999999",
        ] {
            assert_eq!(workers(no), None, "{no:?}");
        }
        for (s, n) in [("1", 1), ("4", 4), ("256", 256)] {
            assert_eq!(workers(s), Some(n));
        }
    }

    #[test]
    fn chunks_cover_the_items_in_order_and_shrink_to_one() {
        let items = Items {
            next: AtomicI64::new(3),
            n: 100,
        };
        let mut at = 3;
        let mut sizes = Vec::new();
        while let Some((from, to)) = items.claim(i64::MAX, 1_000, 2) {
            assert_eq!(from, at);
            at = to;
            sizes.push(to - from);
        }
        assert_eq!(at, 100);
        assert_eq!(sizes.first(), Some(&24), "a quarter of what is left");
        assert_eq!(sizes.last(), Some(&1));
        assert_eq!(items.left(i64::MAX), 0);
    }

    #[test]
    fn a_chunk_is_as_long_as_its_items_take() {
        for (each, len) in [(50, 1_000), (50_000, 1), (1 << 40, 1), (0, 50_000)] {
            let items = Items {
                next: AtomicI64::new(0),
                n: 1 << 30,
            };
            assert_eq!(items.claim(i64::MAX, each, 4), Some((0, len)), "{each} ns");
        }
    }

    #[test]
    fn no_item_after_a_trap_is_handed_out() {
        let items = Items {
            next: AtomicI64::new(7),
            n: 100,
        };
        assert_eq!(items.claim(6, 1, 2), None);
        for (stop, left) in [(6, 0), (7, 1), (98, 92), (99, 93), (i64::MAX, 93)] {
            assert_eq!(items.left(stop), left, "up to {stop}");
        }
        assert_eq!(items.claim(7, 1 << 40, 2), Some((7, 8)));
    }

    #[test]
    fn the_results_from_a_trap_on_are_each_given_once() {
        let mut made = Made::new();
        for (from, to) in [(0, 2), (2, 4), (8, 8), (6, 9)] {
            made.add(from, to);
        }
        assert_eq!(made.0.as_slice(), [(0, 4), (6, 9)]);
        let mut got = Vec::new();
        made.drain(3, |i| got.push(i));
        assert_eq!(got, [3, 6, 7, 8]);
    }
}
