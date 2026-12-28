//! What a worker does while it has no task to run (design 997, choice 4), and
//! how it is woken.
//!
//! It then runs an *idle stack*: a record like a task's, on no board, whose
//! code looks for a task and sleeps until there may be one ([`idle`]). A task
//! that pauses decides on its own stack, and for that keeps the scheduler's
//! lock ([`pick`]). What lets the lock go is done here, where the task that
//! paused is off its stack and another worker may resume it. An idle stack is
//! no worker's own: a worker that needs one takes any that is spare.
//!
//! Of the workers that sleep,
//!
//! - one at most waits on the poller, the *keeper*. While tasks run for a few
//!   microseconds each, nobody takes that over from a worker that came from the
//!   poller a moment ago and is awake: the watcher looks again soon;
//! - one at most sleeps for short whiles, the *watcher*. At each look it makes
//!   the tasks ready that were woken, in every worker's lane, and takes one
//!   that was ready at its last look too. So a task that its worker comes to
//!   soon stays where it is;
//! - the first timer or sleeping task is some sleeper's to see to
//!   ([`Crew::promised`]);
//! - the others are *parked* until someone wakes them.
//!
//! A worker that lets the lock go while nobody watches wakes one, if it leaves
//! something to look after ([`World::needs_a_look`]). The watcher goes on for
//! [`WINDOW`] with nothing to do, so that costs a busy program few wakes.

use super::{
    Guard, Records, SplitMix64, State, Task, World, arrive, deadlock, earlier, lock,
    not_given_back, own, pick, switch_to, task, task_of,
};
use crate::gate::Gate;
use crate::poll::Poller;
use crate::sched::Moment;
use crate::sched::stay::{self, NAP};
use crate::sys::{alloc, free_raw, out_of_memory};
use crate::worker::{Worker, room, worker};
use crate::{agl_stack_mask, arch, cap, cstr, fiber, getenv, head, par, pool, races, stacks};
use core::cell::Cell;
use core::ptr::{from_ref, null, null_mut};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// The watcher's longest sleep; [`NAP`] is its first.
const LONG_NAP: i64 = 1_000_000;
/// How long it goes on while no task is ready and none runs that did not
/// before.
const WINDOW: i64 = 10_000_000;

unsafe extern "C" {
    fn pthread_create(
        thread: *mut usize,
        attr: *const u8,
        start: extern "C" fn(*mut u8) -> *mut u8,
        arg: *mut u8,
    ) -> i32;
    fn pthread_detach(thread: usize) -> i32;
}

/// Where one worker sleeps.
pub(crate) struct Bed {
    gate: Gate,
    /// Whether someone woke it since it lay down. The gate guards it.
    roused: AtomicBool,
    /// Under the scheduler's lock: whether it sleeps and nobody has set out to
    /// wake it, and the one parked before it, or to be woken after it.
    asleep: Cell<bool>,
    next: Cell<*const Worker>,
}

// SAFETY: see its fields.
unsafe impl Sync for Bed {}

impl Bed {
    pub(crate) const fn new() -> Bed {
        Bed {
            gate: Gate::new(),
            roused: AtomicBool::new(false),
            asleep: Cell::new(false),
            next: Cell::new(null()),
        }
    }

    /// Readies it for timed sleeps. Called once, before the worker sleeps.
    pub(crate) fn begin(&self) {
        self.gate.begin();
    }

    fn rouse(&self) {
        let held = self.gate.lock();
        self.roused.store(true, Relaxed);
        held.wake_all();
    }

    /// Sleeps until it is roused or the clock reaches `until`; true for the
    /// first.
    fn sleep(&self, until: Option<i64>) -> bool {
        let held = self.gate.lock();
        while !self.roused.load(Relaxed) {
            let Some(until) = until else {
                held.wait();
                continue;
            };
            let left = until.saturating_sub(cap::agl_rt_clock_now());
            if left <= 0 {
                return false;
            }
            held.wait_for(left);
        }
        self.roused.store(false, Relaxed);
        true
    }
}

/// The workers, under the scheduler's lock.
pub(super) struct Crew {
    /// How many there may be, are, and are not asleep. One that is being made
    /// or woken counts as awake.
    most: usize,
    made: usize,
    awake: usize,
    /// How many a `par_map` asked for that are yet to be made, and how many
    /// are on their way to their first look.
    wanted: usize,
    coming: usize,
    parked: *const Worker,
    /// Null for none. The watcher may be awake, on its way to or from a look.
    watcher: *const Worker,
    keeper: *const Worker,
    /// When a worker last came from the poller, and which.
    polled: i64,
    by: *const Worker,
    /// How long the last turns took, in nanoseconds: a mean that each turn
    /// moves by a sixteenth.
    turn: i64,
    /// The instant at which some sleeper wakes to see to a timer.
    promised: i64,
    /// Whether nobody watches and someone could: only then does letting go of
    /// the lock look any further.
    quiet: bool,
    /// Whether a lane had a task when a worker went on with nobody watching.
    more: bool,
    /// Counts the decisions that ran a task.
    turns: u64,
    /// When the lanes were last marked.
    marked: i64,
    /// Where the worker sleeps that ends the program, once `main` has.
    ending: *const Worker,
    /// Idle stacks that no worker runs, linked by [`Task::spare`].
    spares: *mut Task,
}

impl Crew {
    /// The one worker there is. It may have others once a task or a `par_map`
    /// could use one ([`Crew::grow`]).
    pub(super) const fn new() -> Crew {
        Crew {
            most: 1,
            made: 1,
            awake: 1,
            wanted: 0,
            coming: 0,
            parked: null(),
            watcher: null(),
            keeper: null(),
            polled: 0,
            by: null(),
            turn: 0,
            promised: i64::MAX,
            quiet: false,
            more: false,
            turns: 0,
            marked: 0,
            ending: null(),
            spares: null_mut(),
        }
    }

    /// A second worker may be wanted from here on: there may be as many as the
    /// program may have.
    #[inline]
    fn grow(&mut self) {
        let most = par::most();
        if self.most != most {
            self.most = most;
            self.hush();
        }
    }

    /// Sets [`Crew::quiet`] anew, after what it rests on changed.
    fn hush(&mut self) {
        self.quiet = self.most > 1
            && self.ending.is_null()
            && self.watcher.is_null()
            && self.coming == 0
            && (!self.parked.is_null() || !self.keeper.is_null() || self.made < self.most);
    }

    /// The running worker took a task.
    pub(super) fn turned(&mut self) {
        self.turns = self.turns.wrapping_add(1);
    }

    /// Whether there may be more than one worker.
    #[inline]
    pub(super) fn may_spread(&self) -> bool {
        self.most > 1
    }

    /// A turn of `ns` nanoseconds ended.
    #[inline]
    pub(super) fn turn_took(&mut self, ns: i64) {
        self.turn += (ns - self.turn) / 16;
    }

    /// The calling worker came from the poller at `now`.
    fn came(&mut self, now: i64) {
        (self.polled, self.by) = (now, worker());
    }

    /// The worker parked last, to be woken, with none after it.
    fn pop(&mut self) -> Option<&'static Worker> {
        // SAFETY: null or a worker, which lasts.
        let x = unsafe { self.parked.as_ref() }?;
        self.parked = x.bed.next.replace(null());
        x.bed.asleep.set(false);
        self.awake += 1;
        Some(x)
    }

    /// Takes `x` off the parked, if it is there.
    fn unpark(&mut self, x: &Worker) {
        let next = x.bed.next.replace(null());
        if core::ptr::eq(self.parked, x) {
            self.parked = next;
            return;
        }
        let mut at = self.parked;
        // SAFETY: as above.
        while let Some(w) = unsafe { at.as_ref() } {
            if core::ptr::eq(w.bed.next.get(), x) {
                w.bed.next.set(next);
                return;
            }
            at = w.bed.next.get();
        }
    }

    /// The caller is to make a worker, if there may be one more.
    fn make(&mut self) -> bool {
        let makes = self.made < self.most;
        if makes {
            self.made += 1;
            self.awake += 1;
            self.coming += 1;
        }
        makes
    }
}

/// Whom to wake once the lock is let go. That touches nothing it guards.
#[must_use]
pub(crate) struct Rouse {
    /// The first of those to wake on their beds, each naming the next.
    beds: *const Worker,
    /// Where to send the poller's interrupt, or negative.
    host: i32,
    /// Whether to make a worker.
    make: bool,
}

impl Rouse {
    const NOBODY: Rouse = Rouse {
        beds: null(),
        host: -1,
        make: false,
    };

    #[inline]
    pub(crate) fn send(self) {
        if !self.beds.is_null() || self.host >= 0 || self.make {
            self.send_each();
        }
        #[cfg(agl_audit)]
        stress::dawdle();
    }

    #[cold]
    fn send_each(self) {
        let mut at = self.beds;
        // SAFETY: null or a worker, which lasts.
        while let Some(x) = unsafe { at.as_ref() } {
            // Read first: once awake it may park again.
            at = x.bed.next.replace(null());
            x.bed.rouse();
        }
        if self.host >= 0 {
            crate::poll::interrupt(self.host);
        }
        if self.make {
            make_worker();
        }
    }
}

/// Whether the holder of `w`, about to let it go, may have to wake someone.
#[inline(always)]
pub(crate) fn may_wake(w: &Guard) -> bool {
    cfg!(agl_audit) || w.crew.quiet
}

/// Lets `w` go, and then wakes whoever is to look after what is left.
#[inline(never)]
pub(crate) fn let_go_and_wake(w: &mut Guard) {
    let rouse = if w.crew.quiet {
        w.hand_over()
    } else {
        Rouse::NOBODY
    };
    w.let_go();
    rouse.send();
}

impl World {
    /// Whether the calling worker leaves something for another to look after:
    /// a task in its lane or one that it cancelled, a timer that no sleeper
    /// wakes for, or host events that nobody waits for.
    fn needs_a_look(&self) -> bool {
        self.crew.more
            || !self.board.is_quiet()
            || (self.crew.keeper.is_null() && self.board.host_waits())
            || earlier(self.board.next_due(), self.next_timer())
                .is_some_and(|t| t < self.crew.promised)
    }

    /// Nobody watches: wakes one who will, or makes it, if there is a need.
    fn hand_over(&mut self) -> Rouse {
        if !self.needs_a_look() {
            return Rouse::NOBODY;
        }
        let crew = &mut self.crew;
        crew.more = false;
        let mut rouse = Rouse::NOBODY;
        if let Some(x) = crew.pop() {
            crew.watcher = x;
            rouse.beds = x;
        } else if crew.make() {
            rouse.make = true;
        } else {
            crew.watcher = crew.keeper;
            rouse.host = (self.poller.as_mut())
                .and_then(Poller::interrupt_at)
                .unwrap_or(-1);
        }
        self.crew.hush();
        rouse
    }

    /// Wakes up to `k` idle workers for a `par_map`, and has those made that
    /// are missing.
    pub(crate) fn call(&mut self, k: usize) -> Rouse {
        let crew = &mut self.crew;
        crew.grow();
        let mut rouse = Rouse::NOBODY;
        let mut left = k;
        while left > 0
            && let Some(x) = crew.pop()
        {
            x.bed.next.set(rouse.beds);
            rouse.beds = x;
            left -= 1;
        }
        // SAFETY: null or a worker, which lasts.
        if left > 0
            && !core::ptr::eq(crew.watcher, crew.keeper)
            && let Some(x) = unsafe { crew.watcher.as_ref() }
            && x.bed.asleep.replace(false)
        {
            crew.awake += 1;
            x.bed.next.set(rouse.beds);
            rouse.beds = x;
            left -= 1;
        }
        if left > 0 && crew.make() {
            rouse.make = true;
            left -= 1;
        }
        crew.wanted = crew.wanted.max(left.min(crew.most - crew.made));
        crew.hush();
        rouse
    }

    /// A ready task of another's lane, for the calling worker to run: one that
    /// was ready at the last look. Whoever watches, or could, looks at `now`.
    fn steal(&mut self, now: i64) -> Option<*mut Task> {
        let _mine = races::mine();
        let me = from_ref(worker());
        let watches = self.crew.watcher.is_null() || core::ptr::eq(self.crew.watcher, me);
        let at = Moment::known(now);
        let marks = watches && now.saturating_sub(self.crew.marked) >= NAP;
        let mut from: *mut crate::wake::Lane = null_mut();
        for l in self.board.lanes() {
            if watches {
                self.board.act_on(l);
                let mut records = Records(self.poller.as_ref());
                crate::sched::settle(&mut records, &mut self.board, &at);
                self.board.act_on(null_mut());
            }
            // SAFETY: a lane lasts, and the lock guards it.
            let lane = unsafe { &mut *l };
            if from.is_null() && (lane.has_old() || stress::takes(lane.has_ready())) {
                from = l;
            }
        }
        let got = (!from.is_null()).then(|| {
            self.board.act_on(from);
            let n = self.board.ready_at(0);
            self.board.take(0);
            self.board.act_on(null_mut());
            n
        });
        if got.is_none() && marks {
            for l in self.board.lanes() {
                // SAFETY: as above.
                unsafe { (*l).mark() };
            }
            self.crew.marked = now;
        }
        got.flatten().map(task_of)
    }

    /// Whether a lane has a candidate or a ready task.
    fn has_work(&self) -> bool {
        // SAFETY: as above.
        self.board.lanes().any(|l| unsafe { !(*l).is_empty() })
    }
}

/// The stack that the worker goes to that has nothing to run: a spare one, or
/// a new one.
pub(super) fn idle_stack(w: &mut World) -> *mut Task {
    let t = w.crew.spares;
    if !t.is_null() {
        // SAFETY: a spare's record lasts.
        w.crew.spares = unsafe { (*t).spare };
        return t;
    }
    let t = new_idle_stack(w);
    if t.is_null() {
        out_of_memory();
    }
    t
}

/// A task is about to be made: from the first on there may be other workers.
/// Before it, the first worker gets an idle stack, so that a wait does not fail
/// for want of one once tasks have used up what the host maps. Each other
/// worker brings its own, so there is a spare one from then on whenever a task
/// runs. A program with no task goes without, for it costs 0.2 ms.
#[inline]
pub(super) fn before_a_task(w: &mut World) {
    w.crew.grow();
    if w.crew.spares.is_null() {
        w.crew.spares = new_idle_stack(w);
    }
}

/// A new idle stack, or null if the host has none.
#[cold]
fn new_idle_stack(w: &mut World) -> *mut Task {
    let Some(stack) = w.stacks.take() else {
        return null_mut();
    };
    let t: *mut Task = alloc(size_of::<Task>()).cast();
    // SAFETY: a fresh record, and a stack nothing runs on.
    unsafe {
        t.write(task(null_mut(), null_mut()));
        (*t).stack = stack;
        (*t).fiber = races::Fiber::idle();
        let h = head::lay(stack, w.stacks.len(), 0);
        (*t).sp = arch::init_stack(h.cast(), first_idle, null_mut());
    }
    t
}

/// The first code on an idle stack.
extern "C" fn first_idle(_: *mut u8) -> ! {
    fiber::arrive();
    races::starts();
    // SAFETY: what a switch to it runs first.
    idle(unsafe { arrive() }, true)
}

/// How long the worker has had nothing to run, for one that may watch.
struct Stint {
    since: i64,
    turns: u64,
    nap: i64,
}

impl Stint {
    fn new(w: &World) -> Stint {
        let watches = w.crew.most > 1;
        Stint {
            since: if watches { cap::agl_rt_clock_now() } else { 0 },
            turns: w.crew.turns,
            nap: NAP,
        }
    }
}

/// Runs whatever there is to run, and sleeps while there is nothing. `decided`
/// says that the worker comes from [`super::next`], in the hold that it gives.
fn idle(mut w: Guard, mut decided: bool) -> ! {
    let mut stint = Stint::new(&w);
    loop {
        if !w.crew.ending.is_null() {
            w = sleep(w, None, true);
            decided = false;
            continue;
        }
        // What the jobs given up left goes without the lock. With any, `next`
        // decided nothing.
        while let Some(gone) = w.poller.as_mut().and_then(Poller::given_up) {
            drop(w);
            gone.drop();
            w = lock();
            decided = false;
        }
        // One batch a turn, so that tasks that end meanwhile keep none that is
        // ready waiting.
        if w.stacks.has_spent() {
            let mut some = w.stacks.spent();
            drop(w);
            if !some.empty() {
                not_given_back();
            }
            w = lock();
            w.stacks.emptied(&some);
            decided = false;
        }
        // Else its decision found nothing, and would again.
        let looks = !core::mem::take(&mut decided);
        let mut next = if looks { pick(&mut w, false) } else { None };
        if next.is_none() && w.crew.most > 1 {
            if w.crew.wanted > 0 {
                w.crew.wanted -= 1;
                let mut rouse = Rouse::NOBODY;
                rouse.make = w.crew.make();
                drop(w);
                rouse.send();
                w = lock();
                continue;
            }
            let now = cap::agl_rt_clock_now();
            next = w.steal(now);
            let helps = next.is_none() && par::has_items();
            if next.is_some() || helps {
                w.crew.turned();
                // SAFETY: the calling worker's own.
                unsafe { (*own()).turn.start(Some(now)) };
            }
            if helps {
                w.leave_watch();
                w = par::help(w);
                stint = Stint::new(&w);
                continue;
            }
        }
        if let Some(next) = next {
            w.leave_watch();
            // SAFETY: the calling worker's own, which runs this stack.
            let me = unsafe { (*own()).task };
            // SAFETY: the record of an idle stack lasts.
            unsafe { (*me).spare = w.crew.spares };
            w.crew.spares = me;
            w = switch_to(w, me, next);
            stint = Stint::new(&w);
            decided = true;
            continue;
        }
        if !w.stacks.has_spent() {
            w = lie_down(w, &mut stint);
        }
    }
}

impl World {
    /// The calling worker is about to run something: it watches no more.
    fn leave_watch(&mut self) {
        if self.crew.most == 1 {
            return;
        }
        if core::ptr::eq(self.crew.watcher, worker()) {
            self.crew.watcher = null();
        }
        self.leave_lanes();
    }

    /// The calling worker looks after no lane but its own from here on. If
    /// nobody watches, another is to where a lane is left with a task: also
    /// where one never watched, since whoever let the lock go while it was on
    /// its way counted on it ([`Crew::quiet`]).
    fn leave_lanes(&mut self) {
        if self.crew.watcher.is_null() {
            self.crew.more = self.has_work();
        }
        self.crew.hush();
    }
}

/// The calling worker found nothing to run: sleeps as the program needs it to.
/// With no other awake and nothing to wait for, every task waits for another.
fn lie_down(mut w: Guard, stint: &mut Stint) -> Guard {
    let now = cap::agl_rt_clock_now();
    let until = earlier(w.board.next_due(), w.next_timer());
    let hosts = w.board.host_waits();
    if w.crew.most == 1 {
        pool::waits(&worker().heap);
        if hosts {
            return wait_host(w, now, until);
        }
        let Some(until) = until else { deadlock(&w) };
        drop(w);
        cap::sleep_until(until);
        return lock();
    }
    let work = w.has_work();
    if w.crew.awake == 1 && !hosts && until.is_none() && !work && !par::asks() {
        deadlock(&w);
    }
    if w.crew.turns != stint.turns {
        (stint.turns, stint.since) = (w.crew.turns, now);
    }
    let me = from_ref(worker());
    let crew = &mut w.crew;
    // The keeper gives up its watch to one that need not wait on the poller,
    // so that somebody still watches when it leaves with an event.
    let free = crew.watcher.is_null()
        || core::ptr::eq(crew.watcher, me)
        || core::ptr::eq(crew.watcher, crew.keeper);
    let watches = free && (work || now.saturating_sub(stint.since) < WINDOW);
    let mut wake = None;
    if watches {
        crew.watcher = me;
        crew.more = false;
        wake = Some(now.saturating_add(stress::nap(stint.nap)));
        stint.nap = (2 * stint.nap).min(LONG_NAP);
    } else if core::ptr::eq(crew.watcher, me) {
        crew.watcher = null();
    }
    let promise = until.filter(|t| *t < crew.promised);
    if let Some(t) = promise {
        crew.promised = t;
        wake = earlier(wake, promise);
    }
    let left = || {
        let seen = stay::Crew {
            turn: if stress::takes(true) { 0 } else { crew.turn },
            watcher: crew.watcher,
            awake: crew.awake,
            polled: crew.polled,
            by: crew.by,
        };
        seen.leaves(me, now)
    };
    let mut w = if hosts && crew.keeper.is_null() && !left() {
        crew.keeper = me;
        wait_host(w, now, wake)
    } else {
        sleep(w, wake, !watches)
    };
    if promise == Some(w.crew.promised) {
        w.crew.promised = i64::MAX;
    }
    w
}

/// The calling worker sleeps in `f`, with the lock let go; `f` says whether
/// someone roused it. It is parked when `parks`, for others to find.
fn asleep(mut w: Guard, parks: bool, f: impl FnOnce() -> bool) -> Guard {
    let me = worker();
    let crew = &mut w.crew;
    me.bed.asleep.set(true);
    if parks {
        me.bed.next.set(crew.parked);
        crew.parked = me;
    }
    crew.awake -= 1;
    crew.hush();
    // SAFETY: null or a worker, which lasts.
    let ending = unsafe { crew.ending.as_ref() }.filter(|_| crew.awake == 1);
    drop(w);
    if let Some(x) = ending {
        x.bed.rouse();
    }
    let mut roused = false;
    pool::sleeps(&me.heap, || roused = f());
    let mut w = lock();
    if me.bed.asleep.replace(false) {
        w.crew.awake += 1;
        if parks {
            w.crew.unpark(me);
        }
    } else if !roused {
        // It woke by itself, while whoever set out to wake it did this, and
        // still has it in its list ([`Rouse::beds`]).
        drop(w);
        me.bed.sleep(None);
        w = lock();
    }
    if core::ptr::eq(w.crew.keeper, me) {
        w.crew.keeper = null();
    }
    w.crew.hush();
    w
}

/// [`asleep`] on the worker's bed, until the clock reaches `until`.
fn sleep(w: Guard, until: Option<i64>, parks: bool) -> Guard {
    asleep(w, parks, || worker().bed.sleep(until))
}

/// Waits on the poller from `now` until it reports something or the clock
/// reaches `until` (no bound with `None`), with the lock let go. A failed wait
/// marks the poller broken, which wakes every host waiter.
fn wait_host(mut w: Guard, now: i64, until: Option<i64>) -> Guard {
    (w.since_poll, w.last_poll) = (0, now);
    let left = until.map(|t| t.saturating_sub(now).max(0));
    // The jobs and watches that tasks made, and what frees them.
    let _mine = races::mine();
    let Some(mut look) = w.poller.as_mut().and_then(|p| p.begin(left)) else {
        if core::ptr::eq(w.crew.keeper, worker()) {
            w.crew.keeper = null();
        }
        return w;
    };
    if w.crew.most == 1 {
        drop(w);
        look.wait();
        w = lock();
    } else {
        w = asleep(w, false, || {
            look.wait();
            false
        });
    }
    w.record(look);
    if w.crew.most > 1 {
        w.crew.came(cap::agl_rt_clock_now());
    }
    w
}

impl World {
    /// Records what `look` saw, and what more the host has by now.
    fn record(&mut self, mut look: crate::poll::Look) {
        if let Some(p) = self.poller.as_mut() {
            while p.record(&mut look) {
                look.wait();
            }
            if p.broken {
                self.board.rescan();
            }
        }
    }

    /// Looks at the poller at `now` without waiting, under the lock: a call of
    /// about a microsecond. Not while another waits there.
    pub(super) fn glance(&mut self, now: i64) {
        (self.since_poll, self.last_poll) = (0, now);
        self.crew.came(now);
        if let Some(mut look) = self.poller.as_mut().and_then(|p| p.begin(Some(0))) {
            look.wait();
            self.record(look);
        }
    }
}

/// Makes a worker, which [`Crew::make`] counted: its record, which lasts as
/// long as the process, a stack like a task's, and the thread. If one cannot
/// be made, the program goes on with those there are, and asks for no more.
fn make_worker() {
    if crate::lock::share() {
        crate::bias::offer();
    }
    // SAFETY: a constant the emitted module defines.
    let len = unsafe { agl_stack_mask } as usize + 1;
    let (new, stack) = (room(), stacks::map_stack(len));
    if let (Some(new), Some(stack)) = (new, stack) {
        fiber::never_freed(new.cast());
        let mut thread = 0usize;
        // SAFETY: a fresh block for the worker, a new stack, and libc
        // `pthread_create` with default attributes, whose thread is let go.
        unsafe {
            new.write(Worker::new());
            let h = head::lay(stack, len, 0);
            (*h).worker.store(new, Relaxed);
            if pthread_create(&mut thread, null(), begin, h.cast()) == 0 {
                pthread_detach(thread);
                return;
            }
        }
    }
    if let Some(stack) = stack {
        stacks::unmap_stack(stack, len);
    }
    if let Some(new) = new {
        free_raw(new.cast());
    }
    let w = &mut *lock();
    w.crew.made -= 1;
    w.crew.awake -= 1;
    w.crew.coming -= 1;
    w.crew.wanted = 0;
    w.crew.most = w.crew.made;
    par::no_more(w.crew.made);
    // Letting go of the lock now wakes the keeper for what the worker was to
    // look after.
    w.leave_lanes();
}

/// A worker's thread, whose stack's head is at `h`: goes on on that stack.
extern "C" fn begin(h: *mut u8) -> *mut u8 {
    crate::fault_stack();
    // SAFETY: a constant the emitted module defines.
    let mask = unsafe { agl_stack_mask } as usize;
    let mut never = null_mut();
    // SAFETY: what `make_worker` made for this thread alone.
    unsafe {
        let w = &*(*h.cast::<head::Head>()).worker.load(Relaxed);
        w.begin();
        let stack = h.map_addr(|a| a & !mask);
        let sp = arch::init_stack(h, arrives, stack);
        fiber::leave(stack, mask + 1);
        arch::switch(&raw mut never, sp);
    }
    null_mut()
}

/// The first code of a worker, on `stack`, its first idle stack.
extern "C" fn arrives(stack: *mut u8) -> ! {
    fiber::arrive();
    races::starts();
    let t: *mut Task = alloc(size_of::<Task>()).cast();
    fiber::never_freed(t.cast());
    // SAFETY: a fresh record, for the stack this runs on.
    unsafe {
        t.write(task(null_mut(), null_mut()));
        (*t).stack = stack;
        (*t).fiber = races::Fiber::running();
        (*t).state = State::Running;
        (*own()).task = t;
    }
    let mut w = lock();
    w.board.join(worker().lane.get());
    w.crew.coming -= 1;
    w.crew.hush();
    idle(w, false)
}

/// `main` ended, and with it every task: waits until each other worker sleeps,
/// so that what they counted can be summed. None looks for work again.
pub(crate) fn rest() {
    let mut w = lock();
    let me = worker();
    w.crew.ending = me;
    w.crew.hush();
    while w.crew.awake > 1 {
        drop(w);
        me.bed.sleep(None);
        w = lock();
    }
}

/// With `AGL_RT_STRESS=<seed>`, a debug build moves tasks between workers far
/// more often than the program needs, by a stream of that seed: a ready task
/// may be taken at once, the watcher sleeps for next to nothing, and a worker
/// that let the lock go may give up its core. It is for finding races.
pub(super) mod stress {
    use super::{AtomicU64, Relaxed, SplitMix64, cstr, getenv};

    #[cfg(agl_audit)]
    unsafe extern "C" {
        fn sched_yield() -> i32;
    }

    /// Where the stream is; 0 for none.
    static AT: AtomicU64 = AtomicU64::new(0);

    pub(crate) fn begin() {
        // SAFETY: libc `getenv` with a NUL-terminated name, whose value is
        // NUL-terminated.
        let p = unsafe { getenv(c"AGL_RT_STRESS".as_ptr().cast()) };
        if !p.is_null()
            && let Some(seed) = core::str::from_utf8(cstr(p))
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
        {
            AT.store(SplitMix64::start_of(seed), Relaxed);
        }
    }

    /// One in `n`, under stress.
    fn one_in(n: u64) -> bool {
        if !cfg!(agl_audit) || AT.load(Relaxed) == 0 {
            return false;
        }
        let at = AT.fetch_add(2, Relaxed);
        SplitMix64::new(at).next().is_multiple_of(n)
    }

    /// Whether to take a task that is `ready` now, or to do what depends on the
    /// time against the clock.
    pub(super) fn takes(ready: bool) -> bool {
        ready && one_in(2)
    }

    /// How long to sleep instead of `nap`.
    pub(super) fn nap(nap: i64) -> i64 {
        if one_in(1) { 1_000 } else { nap }
    }

    #[cfg(agl_audit)]
    pub(super) fn dawdle() {
        if one_in(8) {
            // SAFETY: libc `sched_yield`.
            unsafe { sched_yield() };
        }
    }
}
