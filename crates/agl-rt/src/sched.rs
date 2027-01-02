//! The task scheduler of a compiled program (DOC-SPEC 11, "Groups",
//! "Cancellation", "Scheduling"; design 711): green tasks on the one
//! thread `main` runs on (M:1). Simulated, every decision is `agl run`'s
//! (`agl-interp` `World::decide`): one draw of the seeded stream among the
//! ready tasks in id order when two or more are (TK-2), so both write one
//! trace. Under the real `Io` the task ready longest runs, with no draw
//! (BK-111), a call that can complete may keep the turn (BK-112; design
//! 980), and a loop that cannot block gives it up after a time slice
//! (BK-122; design 984), so tasks may run in another order than under
//! `agl run` (BK-110).
//!
//! `agl run` judges every task at each decision; here a decision judges
//! only the *candidates*: the tasks an event, the clock or a cancellation
//! queued since the last ([`crate::wake`]; design 926). Whether a task can
//! go on is still decided at the decision, by the same predicate
//! ([`can_go`]), so the ready set is the same. A debug build checks that
//! it is, at every decision ([`audit`]).
//!
//! A capability value is a pointer to its [`Scope`]; a group's record and
//! a task's begin with theirs, so `g.io` and a task's `Io` are the record.
//! Each task, `main` too, runs on a stack of its own ([`crate::stacks`]),
//! whose lowest 64 KiB are a guard (BK-34) and whose top holds the task's
//! shadow stack, pending flag, trap report and the like ([`crate::head`]).
//!
//! One lock guards what tasks share here (design 997, choice 3): the board,
//! the channels, the wait lists, groups, joins, cancellation, the timers, the
//! poller's records and the jobs of `par_map` ([`lock`]). A task tests what it
//! needs, links itself and parks in one hold, and has the lock again as it
//! resumes, so nothing that ends its wait comes between. No value is released
//! under it, as a release may take it itself: what goes is first taken out,
//! then released after ([`unlocked`]).

use core::cell::Cell;

use crate::bias::{Biased, Held};
use crate::head::head;
use crate::wake::{Board, Node, Order};
use crate::worker::worker;
pub(crate) mod stay;

static SCHED: Biased = Biased::new();

/// The scheduler's lock held, until this is dropped. In [`run`] it gives what
/// the lock guards. The hold is there until it is dropped.
pub(crate) struct Guard(Option<Held<'static>>);

/// Takes the scheduler's lock. A debug build ends the program where the
/// caller has it already.
#[inline]
pub(crate) fn lock() -> Guard {
    unlocked(b"the scheduler's lock was taken twice");
    let held = SCHED.lock(|| &worker().seat);
    #[cfg(any(agl_audit, test))]
    (worker().locked).store(true, core::sync::atomic::Ordering::Relaxed);
    Guard(Some(held))
}

impl Drop for Guard {
    #[inline(always)]
    fn drop(&mut self) {
        #[cfg(not(test))]
        if run::may_wake(self) {
            return run::let_go_and_wake(self);
        }
        self.let_go();
    }
}

impl Guard {
    #[inline(always)]
    fn let_go(&mut self) {
        #[cfg(any(agl_audit, test))]
        (worker().locked).store(false, core::sync::atomic::Ordering::Relaxed);
        self.0.take();
    }
}

/// A debug build ends the program, saying `what`, unless the calling worker
/// is without the scheduler's lock: a release may run any drop function, and
/// that of a `Sender` takes it.
#[inline(always)]
pub(crate) fn unlocked(what: &[u8]) {
    #[cfg(any(agl_audit, test))]
    if worker().locked.load(core::sync::atomic::Ordering::Relaxed) {
        wrong(what);
    }
    #[cfg(not(any(agl_audit, test)))]
    let _ = what;
}

/// A debug build ends the program unless the calling worker has the
/// scheduler's lock: it changes what the lock guards. The unit tests change
/// what is theirs alone.
#[inline(always)]
pub(crate) fn locked() {
    #[cfg(all(agl_audit, not(test)))]
    if !worker().locked.load(core::sync::atomic::Ordering::Relaxed) {
        wrong(b"a wait list was used without the scheduler's lock");
    }
}

#[cfg(all(agl_audit, not(test)))]
fn wrong(what: &[u8]) -> ! {
    run::internal(what)
}

#[cfg(test)]
fn wrong(what: &[u8]) -> ! {
    // What the test drops as it unwinds may ask again.
    (worker().locked).store(false, core::sync::atomic::Ordering::Relaxed);
    panic!("{}", String::from_utf8_lossy(what))
}

/// What each live spawned task is charged against the heap limit: a 4 KiB
/// allowance for its record and a 16 KiB stack floor, `agl run`'s figure
/// (decision TK-13a). `main` is not charged.
const TASK_CHARGE: usize = 20 << 10;

/// Why a task cannot start.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// Its charge, and one more after it, would pass the heap limit.
    Heap,
    /// The host would not map its stack.
    Map,
}

/// SplitMix64 (DOC-SPEC 12), `agl-interp`'s `world::SplitMix64`.
pub(crate) struct SplitMix64(u64);

impl SplitMix64 {
    pub(crate) const fn new(seed: u64) -> Self {
        SplitMix64(seed)
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Where a stream for `seed` starts that goes on in steps of 2, never at 0:
    /// far from that of any other seed.
    pub(crate) fn start_of(seed: u64) -> u64 {
        SplitMix64::new(seed).next() | 1
    }

    /// An index below `n` (`n >= 1`), as `agl run`'s `index(n)` draws
    /// it: an output at or above the largest multiple of `n` below 2^64
    /// is drawn again (decision SM-4).
    pub(crate) fn index(&mut self, n: usize) -> usize {
        let span = (n.max(1)) as u128;
        let zone = (1u128 << 64) - (1u128 << 64) % span;
        loop {
            let x = u128::from(self.next());
            if x < zone {
                return (x % span) as usize;
            }
        }
    }
}

/// What a task is doing, as a decision sees it: `T` names a task and `G`
/// a group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State<T, G> {
    Ready,
    Running,
    /// Until the clock reaches this instant.
    Sleep(i64),
    /// Until the task ends.
    Join(T),
    /// Until every task of the group ends.
    GroupEnd(G),
    /// In `task.each`: until more tasks of the group have ended than
    /// the count it saw. Cancellation does not wake it.
    AnyDone(G, usize),
    /// In `send`, `recv` or `select`, as the task's record says.
    Chan,
    /// In `par_map`, with items left that other workers run. Nothing but
    /// their end wakes it (design 997, choice 7).
    // reason: the unit tests build without the callers.
    #[cfg_attr(test, allow(dead_code))]
    Par,
    Done,
}

impl<T, G> State<T, G> {
    /// Whether the task is parked, so a decision may make it ready.
    fn waits(&self) -> bool {
        !matches!(self, State::Ready | State::Running | State::Done)
    }
}

/// The time of one decision: read from the clock when the first instant is to
/// be compared with it, and the same from then on. So a decision that no
/// timer, sleep, deadline or host wait bears on reads no clock (#1003).
pub(crate) struct Moment {
    at: Cell<Option<i64>>,
    clock: fn() -> i64,
}

impl Moment {
    pub(crate) const fn of(clock: fn() -> i64) -> Moment {
        Moment {
            at: Cell::new(None),
            clock,
        }
    }

    /// The time of a decision whose caller read the clock.
    pub(crate) const fn known(now: i64) -> Moment {
        Moment {
            at: Cell::new(Some(now)),
            clock: || 0,
        }
    }

    #[inline]
    pub(crate) fn get(&self) -> i64 {
        match self.at.get() {
            Some(now) => now,
            None => self.look(),
        }
    }

    #[cold]
    fn look(&self) -> i64 {
        let now = (self.clock)();
        self.at.set(Some(now));
        now
    }

    /// The time, if anything asked for it.
    pub(crate) fn seen(&self) -> Option<i64> {
        self.at.get()
    }
}

/// The tasks as a decision judges them, each by its [`Node`]. Only
/// `set_ready` and `cancel` change anything.
pub(crate) trait Tasks {
    type Task: Copy;
    type Group: Copy;
    fn state(&self, n: *mut Node) -> State<Self::Task, Self::Group>;
    fn set_ready(&mut self, n: *mut Node);
    /// Whether the scope `n` waits in, or an ancestor, is cancelled at
    /// `now`.
    fn cancelled(&self, n: *mut Node, now: &Moment) -> bool;
    fn done(&self, t: Self::Task) -> bool;
    /// Whether task `t`'s own scope was cancelled.
    fn was_cancelled(&self, t: Self::Task) -> bool;
    /// Cancels task `t`'s scope, for a `join` whose waiting scope is
    /// cancelled (BK-48).
    fn cancel(&mut self, t: Self::Task);
    /// Whether every task of group `g` not yet joined has ended.
    fn all_done(&self, g: Self::Group) -> bool;
    /// How many tasks of group `g` have ended.
    fn ended_in(&self, g: Self::Group) -> usize;
    /// Whether `n`, in [`State::Chan`], can go on: a scope it waits
    /// through is cancelled, or an operation it waits for can complete.
    fn chan_ready(&self, n: *mut Node, now: &Moment) -> bool;
    /// Whether the `par_map` that `n`, in [`State::Par`], called is done.
    fn par_over(&self, n: *mut Node) -> bool;
    /// The earliest instant after `now` at which the clock may end `n`'s
    /// wait or stop at it: its sleep's end, or a deadline over a scope it
    /// waits through.
    fn next_wake(&self, n: *mut Node, now: &Moment) -> Option<i64>;
}

/// Writes `v` in decimal.
pub(crate) fn number(v: u64, put: &mut dyn FnMut(&[u8])) {
    let mut buf = [0u8; 24];
    let at = crate::decimal(v, false, &mut buf);
    put(buf.get(at..).unwrap_or_default());
}

/// The text of a deadlock report line's subject (`agl-interp`
/// `deadlock_report`): `main`, or task `id` spawned at `spawned`.
pub(crate) fn write_who(id: u64, spawned: &[u8], put: &mut dyn FnMut(&[u8])) {
    if id == 0 {
        put(b"`main`");
        return;
    }
    put(b"task ");
    number(id, put);
    put(b" (spawned at ");
    put(spawned);
    put(b")");
}

/// What a task in `state` waits for, after ` waits at <loc> `, when the
/// state is no channel wait: `for task N to end` (`joined` is N), `for
/// the tasks of the group opened at <loc>`, `for the clock`.
pub(crate) fn write_state<T, G>(
    state: State<T, G>,
    joined: u64,
    opened: &[u8],
    put: &mut dyn FnMut(&[u8]),
) {
    match state {
        State::Join(_) => {
            put(b"for task ");
            number(joined, put);
            put(b" to end");
        }
        State::GroupEnd(_) | State::AnyDone(..) => {
            put(b"for the tasks of the group opened at ");
            put(opened);
        }
        State::Sleep(_) => put(b"for the clock"),
        State::Ready | State::Running | State::Chan | State::Par | State::Done => {}
    }
}

/// Whether task `n` waits, and can go on at `now` (`World::refresh`): a
/// sleeper whose scope is cancelled or whose wake time came, a joiner
/// whose task ended, a group's end whose tasks all ended.
fn can_go<W: Tasks>(w: &W, n: *mut Node, now: &Moment) -> bool {
    match w.state(n) {
        State::Sleep(until) => now.get() >= until || w.cancelled(n, now),
        State::Join(t) => w.done(t),
        State::GroupEnd(g) => w.all_done(g),
        State::AnyDone(g, seen) => w.ended_in(g) > seen,
        State::Chan => w.chan_ready(n, now),
        State::Par => w.par_over(n),
        State::Ready | State::Running | State::Done => false,
    }
}

/// The task `n` joins, when its cancelled wait has yet to cancel it. The
/// joiner keeps waiting (Groups rule 3, BK-48).
fn to_forward<W: Tasks>(w: &W, n: *mut Node, now: &Moment) -> Option<W::Task> {
    match w.state(n) {
        State::Join(t) if !w.done(t) && !w.was_cancelled(t) && w.cancelled(n, now) => Some(t),
        _ => None,
    }
}

/// Judges at `now` each candidate of `b`, and those the judging adds,
/// until none is left: one that can go on is made ready, one that cannot
/// stays parked, with the clock to queue it at its next instant. The task
/// that gave up its turn is then ready behind them (BK-111).
fn settle<W: Tasks>(w: &mut W, b: &mut Board, now: &Moment) {
    if b.next_due().is_some() {
        b.queue_due(now.get());
    }
    while let Some(n) = b.candidate() {
        if let Some(t) = to_forward(w, n, now) {
            w.cancel(t);
            b.rescan();
        }
        if can_go(w, n, now) {
            w.set_ready(n);
            b.wake(n);
        } else if w.state(n).waits()
            && let Some(at) = w.next_wake(n, now)
        {
            b.wake_at(n, at);
        }
    }
    b.rejoin();
}

/// Looks at every live task as `agl run` does at each decision, after
/// [`settle`] at `now`: what the lists of `b` missed, or `None`.
fn audit<W: Tasks>(w: &W, b: &Board, now: &Moment) -> Option<&'static [u8]> {
    let (mut wake, mut ready): (Option<i64>, usize) = (None, 0);
    let rescans = b.rescans();
    for n in b.live() {
        ready += usize::from(matches!(w.state(n), State::Ready));
        if !w.state(n).waits() {
            continue;
        }
        if Board::is_queued(n) || rescans {
            // Another worker woke it, or cancelled a task: it is yet to be
            // judged in that worker's lane.
            wake = earlier(wake, Board::due(n));
            continue;
        }
        if can_go(w, n, now) {
            return Some(b"a task that can go on was not woken");
        }
        if to_forward(w, n, now).is_some() {
            return Some(b"a cancelled join did not cancel its task");
        }
        wake = earlier(wake, w.next_wake(n, now));
    }
    if ready != b.all_ready_len() {
        return Some(b"the ready set does not hold the ready tasks");
    }
    (wake != b.next_due()).then_some(b"the next instant to wake at is wrong")
}

/// The earlier of two instants that may not come.
fn earlier(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// What a decision chose.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Next {
    /// Run ready task `k` ([`Board::ready_at`]) of `n`: with two or more,
    /// a pick under [`Order::Drawn`] drew (the trace records it).
    Run(usize, usize),
    /// None is ready: wait for the clock to reach the earliest instant a
    /// parked task gave, if one did.
    Idle(Option<i64>),
}

/// One scheduling decision at `now` (`World::decide`), by the board's
/// [`Order`]: one draw of `rng` among the ready tasks when two or more are
/// (TK-2), or the one ready longest (BK-111). `Err` says what a debug
/// build found wrong with the lists.
pub(crate) fn decide<W: Tasks>(
    w: &mut W,
    b: &mut Board,
    now: &Moment,
    rng: &mut SplitMix64,
) -> Result<Next, &'static [u8]> {
    settle(w, b, now);
    if cfg!(any(agl_audit, test))
        && let Some(wrong) = audit(w, b, now)
    {
        return Err(wrong);
    }
    Ok(match b.ready_len() {
        0 => Next::Idle(b.next_due()),
        n if n > 1 && b.order() == Order::Drawn => Next::Run(rng.index(n), n),
        n => Next::Run(0, n),
    })
}

/// While a task waits on the host and others are ready, the poller is
/// looked at once this many decisions or this many nanoseconds have
/// passed since the last look, whichever comes first (AR-82). A turn
/// of kept calls may add [`Turn::GAP`] to that, so a host wait
/// that became ready is seen within 32 decisions or about 2 ms, and
/// what the running task does up to its next call (BK-112).
const POLL_EVERY: u32 = 32;
const POLL_GAP: i64 = 1_000_000;

/// Whether a decision at `now` is to look at the poller, `decisions` after the
/// last look, which was at `last`. `waits` says that a task waits on the host;
/// else no clock is read for it.
pub(crate) fn poll_due(waits: bool, decisions: u32, last: i64, now: &Moment) -> bool {
    waits && (now.get().saturating_sub(last) >= POLL_GAP || decisions >= POLL_EVERY)
}

/// The clock, and the processor's counter as it was read.
#[derive(Clone, Copy)]
pub(crate) struct Reading {
    pub(crate) clock: i64,
    pub(crate) tick: u64,
}

impl Reading {
    /// What the clock showed at `tick`, between this reading and `later`, by
    /// the pace the counter had between the two. Where it did not go on from
    /// one to the next, as when the thread changed processors, the earliest it
    /// can have been. Out of line, so a call that keeps its turn does not save
    /// registers for it.
    #[cold]
    #[inline(never)]
    fn at(self, tick: u64, later: Reading) -> i64 {
        let took = later.clock.saturating_sub(self.clock);
        let (part, all) = (
            tick.checked_sub(self.tick),
            later.tick.checked_sub(self.tick),
        );
        match (part, all, u64::try_from(took)) {
            (Some(part), Some(all), Ok(took)) if part <= all && all > 0 => {
                let part = u128::from(took) * u128::from(part) / u128::from(all);
                self.clock + i64::try_from(part).unwrap_or(0)
            }
            _ => self.clock.min(later.clock),
        }
    }
}

/// How long the running task has held its turn, which bounds the calls
/// that keep it (BK-112) and the loops that do not block (BK-122).
pub(crate) struct Turn {
    /// The calls that went on with no decision since the last one.
    kept: u32,
    /// When that was, by the clock; none until the turn first reads it, where
    /// the decision did not. By the processor's counter it was at `began`.
    since: Option<i64>,
    began: u64,
    /// The last time that the worker read both.
    seen: Reading,
}

impl Turn {
    /// A count and not a time slice, so that a program with no host wait
    /// and no timer runs its tasks in one order each time.
    const CALLS: u32 = 32;
    /// The time slice, in nanoseconds: how long a turn may keep another
    /// task's host wait, sleep, deadline or timer from being looked at, and
    /// a loop that cannot block may keep the worker (BK-122). The thread
    /// sanitizer's runtime has none, so every check there yields.
    const GAP: i64 = if cfg!(agl_sanitize_thread) {
        0
    } else {
        1_000_000
    };
    /// How long a loop may go on asking with no look at the clock, by the
    /// processor's counter: a small part of the slice, so a turn is over
    /// at the first ask after that much more, however long a pass takes.
    pub(crate) const SHARE: u64 = Turn::GAP.unsigned_abs() / 16;

    /// The turn of a task that runs from `r` on.
    pub(crate) const fn new(r: Reading) -> Turn {
        Turn {
            kept: 0,
            since: Some(r.clock),
            began: r.tick,
            seen: r,
        }
    }

    /// A decision, now, picked the task that runs. It read `now` from the
    /// clock, if it did.
    #[inline]
    pub(crate) fn start(&mut self, now: Option<i64>) {
        self.start_at(now, crate::arch::ticks());
    }

    #[inline]
    fn start_at(&mut self, now: Option<i64>, tick: u64) {
        (self.kept, self.since, self.began) = (0, now, tick);
        if let Some(clock) = now {
            self.seen = Reading { clock, tick };
        }
    }

    /// When the turn began, by the clock, which shows `now`. A clock that went
    /// back starts it again.
    fn start_by(&self, now: Reading) -> i64 {
        match self.since {
            Some(since) => since.min(now.clock),
            None => self.seen.at(self.began, now),
        }
    }

    /// How long the turn has gone on at `now`.
    pub(crate) fn length(&self, now: Reading) -> i64 {
        now.clock.saturating_sub(self.start_by(now))
    }

    /// Whether a loop that asks at `tick` goes on with no look at the clock,
    /// which costs more than most passes (#1003): the turn read it less than
    /// `share` ticks ago ([`Turn::SHARE`]). A counter that went back, or far
    /// ahead, says no.
    #[inline]
    pub(crate) fn lets_by(&self, tick: u64, share: u64) -> bool {
        self.since.is_some() && tick.wrapping_sub(self.seen.tick) < share
    }

    /// Whether the turn has had its time slice at `now`.
    pub(crate) fn is_over(&mut self, now: Reading) -> bool {
        (self.since, self.seen) = (Some(self.start_by(now)), now);
        self.length(now) >= Turn::GAP
    }

    /// Whether the task goes on at one more call, which then counts. `now`
    /// is given only once a decision may have a wait or a timer to end
    /// ([`Board::timely`]).
    pub(crate) fn keep(&mut self, now: Option<Reading>) -> bool {
        let goes_on = self.kept < Turn::CALLS && now.is_none_or(|now| !self.is_over(now));
        self.kept += u32::from(goes_on);
        goes_on
    }
}

/// The running task begins a `Locked.with` body or a constant's
/// initializer, which must end before another task runs: the first left its
/// cell empty, the second is computed once. A loop inside one does not yield
/// (BK-122).
pub(crate) fn hold() {
    let held = &head().held;
    held.set(held.get() + 1);
}

/// The last begun ends, or traps.
pub(crate) fn let_go() {
    let held = &head().held;
    held.set(held.get() - 1);
}

/// Whether one is under way.
pub(crate) fn held() -> bool {
    head().held.get() > 0
}

/// Whether a loop that cannot block is to ask for the time (BK-122): while
/// another task on `b` lives, and never under simulation, where a loop
/// yields to no one (DOC-SPEC 11 Scheduling).
pub(crate) fn asks(b: &Board, simulated: bool) -> bool {
    !simulated && b.live_len() > 1
}

/// The instant a sleep of `span` from `now` wakes at (`agl-interp`
/// `natives/time.rs`). `Err(2)` when that is past `Instant`'s range and
/// the scope is not `cancelled`, which the caller traps; a cancelled one
/// gives `Err(Cancelled)` at its first check, so it waits for nothing.
pub(crate) fn wake_at(now: i64, span: i64, cancelled: bool) -> Result<i64, i32> {
    match crate::cap::wake_time(now, span) {
        Some(t) => Ok(t),
        None if cancelled => Ok(i64::MAX),
        None => Err(2),
    }
}

/// One check of a sleep that wakes at `wake`: 1 when its scope is
/// cancelled, checked first (TK-5); 0 once the clock reached `wake`;
/// `None` while it waits.
pub(crate) fn sleep_check(cancelled: bool, now: i64, wake: i64) -> Option<i32> {
    if cancelled {
        Some(1)
    } else if now >= wake {
        Some(0)
    } else {
        None
    }
}

/// Whether a new task may start with `live` tasks alive, counting `main`,
/// under a heap limit of `heap` bytes; else it traps `OutOfMemory` (TK-13a,
/// D-75). Only task charges count against `heap` (BK-24): with `k` spawned
/// tasks counting the new one, it starts only if `(k + 1) × TASK_CHARGE`
/// fits. `k` is `live`: less `main`, plus the new task.
pub(crate) fn admits(live: usize, heap: usize) -> bool {
    live.saturating_add(1).saturating_mul(TASK_CHARGE) <= heap
}

/// The text of the `OutOfMemory` a spawn past a heap limit of `heap`
/// bytes traps with, written into `out`: `agl run`'s, its limit shown in
/// MiB when it is whole ones (`show_bytes`).
pub(crate) fn heap_passed(heap: usize, out: &mut [u8; 64]) -> &[u8] {
    let (n, unit): (usize, &[u8]) = if heap >= 1 << 20 && heap.is_multiple_of(1 << 20) {
        (heap >> 20, b" MiB")
    } else {
        (heap, b" bytes")
    };
    let mut digits = [0u8; 24];
    let at = crate::decimal(n as u64, false, &mut digits);
    let mut len = 0;
    let parts: [&[u8]; 3] = [
        b"the heap passed its limit of ",
        digits.get(at..).unwrap_or_default(),
        unit,
    ];
    for b in parts.into_iter().flatten() {
        if let Some(slot) = out.get_mut(len) {
            *slot = *b;
            len += 1;
        }
    }
    out.get(..len).unwrap_or_default()
}

#[cfg(not(test))]
pub(crate) mod run {
    use super::{Guard, Moment, Next, Reading, SCHED, SplitMix64, Tasks, earlier};
    use crate::chan::{self, Chan, Wait};
    use crate::count::Drop;
    #[cfg(agl_counts)]
    use crate::count::ledger;
    use crate::head::{self, Report, head};
    use crate::poll::{HostWait, Poller};
    use crate::sim::net::NetWait;
    use crate::stacks::Stacks;
    use crate::sys::{alloc, die, err};
    use crate::view::View;
    use crate::wake::{Board, Heap, Lane, Node, Order, Siblings, Waiters};
    use crate::worker::worker;
    use crate::{
        agl_heap_bytes, agl_stack_mask, arch, cap, fiber, free, par, races, table, trap_with,
    };
    use core::cell::UnsafeCell;
    use core::ops::{Deref, DerefMut};
    use core::ptr::null_mut;
    use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU64, Ordering};

    pub(crate) mod idle;
    pub(crate) use idle::{let_go_and_wake, may_wake, rest};

    type State = super::State<*mut Task, *mut Group>;

    /// A cancellation scope (DOC-SPEC 11): cancelled when it or an
    /// ancestor up to a shield is, or when a deadline on that walk passed
    /// (`agl-interp` `world.rs` `Scope`). `within`, `shielded` and
    /// `isolate` keep theirs in the emitted frame: the emitter's
    /// `SCOPE_LTY` has this size and alignment.
    #[repr(C)]
    pub struct Scope {
        parent: *mut Scope,
        /// Set under the lock, and by who finds its deadline passed. Read
        /// without it at switch points; whoever parks reads it again under it.
        cancelled: AtomicBool,
        /// Whether `deadline` holds one.
        has_deadline: bool,
        /// Nothing above reaches it: its deadline is its own.
        shield: bool,
        /// What starts here: a scope alone, or a [`View`].
        narrow: Narrow,
        deadline: i64,
    }

    /// Whether a scope is the first field of a [`View`], and of which kind.
    #[derive(Clone, Copy, PartialEq, Eq)]
    #[repr(u8)]
    pub(crate) enum Narrow {
        No,
        Fs,
        Net,
        Proc,
    }

    // The emitter's `SCOPE_LTY`, `{ ptr, i64, i64 }`.
    const _: () =
        assert!(core::mem::size_of::<Scope>() == 24 && core::mem::align_of::<Scope>() == 8);

    impl Scope {
        pub(crate) const fn child(parent: *mut Scope) -> Scope {
            Scope {
                parent,
                cancelled: AtomicBool::new(false),
                has_deadline: false,
                shield: false,
                narrow: Narrow::No,
                deadline: 0,
            }
        }

        /// The scope of a view of kind `narrow` under `parent`.
        pub(crate) const fn narrow(parent: *mut Scope, narrow: Narrow) -> Scope {
            Scope {
                narrow,
                ..Scope::child(parent)
            }
        }

        pub(crate) const fn narrowed(&self) -> Narrow {
            self.narrow
        }

        /// The scope a view is a child of.
        pub(crate) const fn parent(&self) -> *mut Scope {
            self.parent
        }

        fn is_cancelled(&self) -> bool {
            self.cancelled.load(Ordering::Relaxed)
        }

        fn cancel(&self) {
            self.cancelled.store(true, Ordering::Relaxed);
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Outcome {
        Running,
        Value,
        Failed,
        /// Taken by `join`, or released once nothing could take it.
        Taken,
    }

    /// The emitted function a spawned task runs: calls the closure at
    /// `func` with `env` and the task's `Io`, stores its value at `slot`,
    /// releases the closure; nonzero when it caught a trap.
    type Entry = extern "C" fn(*mut Task, *mut u8, *mut u8, *mut u8) -> i32;

    #[repr(C)]
    pub struct Task {
        /// First: the task's `Io` points here.
        scope: Scope,
        state: State,
        /// The scope whose cancellation a sleep checks; null while it runs,
        /// when a view it waited in may go.
        waits_in: *mut Scope,
        /// The scope it runs in, which a `join` waits through (BK-48): the
        /// innermost `group`, `within`, `shielded` or `isolate` body it is
        /// in; null for its own scope (`agl-interp` `Interp::scope`).
        runs_in: *mut Scope,
        /// The narrowed capabilities it made, newest first (`view`).
        views: *mut View,
        group: *mut Group,
        sp: *mut u8,
        stack: *mut u8,
        /// Of no size but in a thread sanitizer build.
        fiber: races::Fiber,
        /// That of the trap it ended in, until something raises it again:
        /// the stack its head was on is gone by then.
        report: Report,
        entry: Option<Entry>,
        func: *mut u8,
        env: *mut u8,
        /// The task's value once it ends, `size` bytes.
        slot: *mut u8,
        size: usize,
        drop: Drop,
        outcome: Outcome,
        /// Cancelled: the group's end need not cancel it, and nothing can
        /// take its value.
        settled: bool,
        /// How many bindings and environments hold its handle: 1 as it is
        /// spawned, 0 for one spawned with none. A task of `each` keeps
        /// its 1, which stands for the call.
        handles: u32,
        /// Its place in the lists a decision works from, and its id: 0 for
        /// `main`, then in spawn order, never reused.
        node: Node,
        /// The task that joins it.
        joiner: Waiters,
        /// The site it was spawned at, and where it last blocked.
        spawned: i32,
        at: i32,
        /// What it waits for in [`super::State::Chan`].
        wait: Wait,
        /// The next idle stack to spare, of an idle stack ([`idle`]).
        spare: *mut Task,
    }

    #[repr(C)]
    pub struct Group {
        /// First: `g.io` points here.
        scope: Scope,
        /// Its tasks, in the order spawned, but those [`forget`] freed.
        tasks: Siblings,
        /// How many of `tasks` have ended.
        ended: usize,
        /// The task that waits for its tasks: at its end, or in `each`.
        waiter: Waiters,
        /// The first task to end in a trap (TK-7).
        failure: *mut Task,
        /// The site of the `io.group` call.
        opened: i32,
    }

    impl Group {
        /// Its tasks in the order spawned; the one last given may be freed.
        fn records(&self) -> impl Iterator<Item = *mut Task> + use<> {
            self.tasks.iter().map(task_of)
        }
    }

    /// The stack of a task that ended, and its record when [`forget`] is
    /// to free it: both go once another task runs.
    struct Zombie {
        stack: *mut u8,
        fiber: races::Fiber,
        task: *mut Task,
    }

    impl Zombie {
        const NONE: Zombie = Zombie {
            stack: null_mut(),
            fiber: races::Fiber::NONE,
            task: null_mut(),
        };
    }

    /// What a worker has of its own here, and uses without the lock.
    struct Runs {
        /// The task it runs, or the record of its idle stack; null until the
        /// scheduler's state is made.
        task: *mut Task,
        turn: super::Turn,
        zombie: Zombie,
    }

    /// The calling worker's [`Runs`], in its [`crate::worker::Worker`].
    pub(crate) struct Own(UnsafeCell<Runs>);

    // SAFETY: only the worker that has it uses it ([`own`]).
    unsafe impl Sync for Own {}

    impl Own {
        pub(crate) const fn new() -> Own {
            Own(UnsafeCell::new(Runs {
                task: null_mut(),
                turn: super::Turn::new(Reading { clock: 0, tick: 0 }),
                zombie: Zombie::NONE,
            }))
        }
    }

    /// A worker's lane on the board.
    pub(crate) struct OwnLane(UnsafeCell<Lane>);

    // SAFETY: only who has the scheduler's lock uses it.
    unsafe impl Sync for OwnLane {}

    impl OwnLane {
        pub(crate) const fn new() -> OwnLane {
            OwnLane(UnsafeCell::new(Lane::new()))
        }

        #[inline]
        pub(crate) fn get(&self) -> *mut Lane {
            self.0.get()
        }
    }

    /// The calling worker's own. Never kept over a switch.
    #[inline]
    fn own() -> *mut Runs {
        worker().runs.0.get()
    }

    /// The running task.
    #[inline]
    fn me() -> *mut Task {
        // SAFETY: the calling worker's own.
        let t = unsafe { (*own()).task };
        if t.is_null() { first_task() } else { t }
    }

    /// `main`, which runs before the scheduler's state is made.
    #[cold]
    #[inline(never)]
    fn first_task() -> *mut Task {
        // SAFETY: made just now, by the one thread there is.
        unsafe { &raw mut (*world()).main }
    }

    /// What the lock guards, with the records of tasks, groups and channels.
    pub(crate) struct World {
        /// Task 0, whose stack the process's entry made.
        main: Task,
        /// Those of the tasks spawned.
        stacks: Stacks,
        /// The tasks not yet ended, as a decision looks at them.
        board: Board,
        rng: SplitMix64,
        /// The host's events, from the first call that waits for one on.
        poller: Option<Poller>,
        crew: idle::Crew,
        /// The ids the next task and the next channel get.
        next_task: u64,
        next_chan: u64,
        /// The channels with an `after` timer pending.
        timers: Heap<Chan>,
        /// In a debug build, the channels ever given a timer, each held
        /// here until a decision sees the timer gone: what each decision
        /// checks `timers` against.
        #[cfg(agl_audit)]
        timed: crate::grow::Grow<*mut Chan>,
        /// Decisions since the poller was last looked at, and the clock
        /// then (design 844, AR-82).
        since_poll: u32,
        last_poll: i64,
    }

    static WORLD: AtomicPtr<World> = AtomicPtr::new(null_mut());

    /// The scheduler's state, made on first use: while there is one thread, as
    /// `par_map` asks for it before it makes a helper. Only a [`Guard`] gives
    /// it to read or write.
    #[inline]
    fn world() -> *mut World {
        let w = WORLD.load(Ordering::Relaxed);
        if w.is_null() { new_world() } else { w }
    }

    /// Takes the scheduler's lock ([`super::lock`]), and with it the state it
    /// guards.
    #[inline]
    pub(crate) fn lock() -> Guard {
        world();
        super::lock()
    }

    impl Deref for Guard {
        type Target = World;

        #[inline]
        fn deref(&self) -> &World {
            // SAFETY: made by `lock` or `arrive`, after the state was; the lock
            // that this holds keeps every other away.
            unsafe { &*WORLD.load(Ordering::Relaxed) }
        }
    }

    impl DerefMut for Guard {
        #[inline]
        fn deref_mut(&mut self) -> &mut World {
            // SAFETY: as in `deref`.
            unsafe { &mut *WORLD.load(Ordering::Relaxed) }
        }
    }

    impl World {
        /// The poller, made on first use; `None` when it cannot be made.
        pub(crate) fn poller(&mut self) -> Option<&mut Poller> {
            let _mine = races::mine();
            if self.poller.is_none() {
                self.poller = Poller::new();
            }
            self.poller.as_mut()
        }

        /// The poller. One that cannot be made stops the program (INV-11).
        pub(crate) fn host(&mut self) -> &mut Poller {
            match self.poller() {
                Some(p) => p,
                None => internal(b"the host poller could not be made"),
            }
        }

        /// The earliest instant at which an `after` timer fires, asked after
        /// [`fire_timers`], which left only timers after its `now`. `i64::MAX`
        /// is an instant one can fire at.
        fn next_timer(&self) -> Option<i64> {
            self.timers.first().map(|(_, (at, _))| at)
        }

        /// What [`World::next_timer`] gives, found by looking at every channel
        /// given a timer; those whose timer went are let go of.
        #[cfg(agl_audit)]
        fn seen_timer(&mut self) -> Option<i64> {
            let timed = &mut self.timed;
            let (mut kept, mut best) = (0, None);
            for i in 0..timed.len() {
                let Some(&c) = timed.as_slice().get(i) else {
                    break;
                };
                // SAFETY: the list holds the record.
                match unsafe { (*c).seen_timer() } {
                    Some(at) => {
                        best = earlier(best, Some(at));
                        if let Some(slot) = timed.as_mut_slice().get_mut(kept) {
                            *slot = c;
                        }
                        kept += 1;
                    }
                    None => chan::unhold_timed(c),
                }
            }
            timed.truncate(kept);
            best
        }
    }

    /// Makes the scheduler's state, with `main` running.
    #[cold]
    #[inline(never)]
    fn new_world() -> *mut World {
        let w: *mut World = alloc(core::mem::size_of::<World>()).cast();
        // SAFETY: a constant the emitted module defines.
        let mask = unsafe { agl_stack_mask } as usize;
        // SAFETY: a fresh block the size of a `World`.
        unsafe {
            w.write(World {
                main: task(null_mut(), null_mut()),
                stacks: Stacks::new(mask + 1),
                board: Board::new(Order::of_program()),
                rng: SplitMix64::new(crate::seed()),
                poller: None,
                crew: idle::Crew::new(),
                next_task: 1,
                next_chan: 0,
                timers: Heap::new(),
                #[cfg(agl_audit)]
                timed: crate::grow::Grow::new(),
                since_poll: 0,
                last_poll: 0,
            });
            let own = own();
            (*own).task = &raw mut (*w).main;
            SHARE.store(arch::ticks_in(super::Turn::SHARE), Ordering::Relaxed);
            (*own).turn = super::Turn::new(reading());
            (*w).main.state = State::Running;
            (*w).main.stack = core::ptr::with_exposed_provenance_mut(arch::sp() & !mask);
            (*w).main.fiber = races::Fiber::running();
            (*w).board.join(worker().lane.get());
            (*w).board.add(&raw mut (*w).main.node);
        }
        idle::stress::begin();
        WORLD.store(w, Ordering::Relaxed);
        w
    }

    /// A task record in `group`, its scope a child of `parent`.
    fn task(parent: *mut Scope, group: *mut Group) -> Task {
        Task {
            scope: Scope::child(parent),
            state: State::Ready,
            waits_in: null_mut(),
            runs_in: null_mut(),
            views: null_mut(),
            group,
            sp: null_mut(),
            stack: null_mut(),
            fiber: races::Fiber::NONE,
            report: Report::NONE,
            entry: None,
            func: null_mut(),
            env: null_mut(),
            slot: null_mut(),
            size: 0,
            drop: None,
            outcome: Outcome::Running,
            settled: false,
            handles: 1,
            node: Node::new(0),
            joiner: Waiters::new(),
            spawned: -1,
            at: -1,
            wait: Wait::None,
            spare: null_mut(),
        }
    }

    /// A runtime fault that is not a trap: status 4.
    pub(crate) fn internal(what: &[u8]) -> ! {
        err(b"agl: internal error: ");
        err(what);
        err(b"\n");
        die(4)
    }

    /// Whether a blocking call through `s` gives `Err(Cancelled)` now
    /// (`World::blocked`; SM-2): `s` or an ancestor up to and including
    /// the nearest shield is cancelled, or a deadline on that walk is at
    /// or before now. A passed deadline cancels the scope that holds it.
    /// The clock is read only when a scope on the walk has a deadline.
    pub(crate) fn blocked(mut s: *mut Scope) -> bool {
        let mut now = None;
        let mut hit = false;
        // SAFETY: scopes outlive the calls made through them.
        unsafe {
            while !s.is_null() {
                if (*s).has_deadline
                    && (*s).deadline <= *now.get_or_insert_with(|| cap::agl_rt_clock_now())
                {
                    (*s).cancel();
                }
                hit |= (*s).is_cancelled();
                s = if (*s).shield { null_mut() } else { (*s).parent };
            }
        }
        hit
    }

    /// What [`blocked`] gives at `now`, with nothing marked.
    fn blocked_at(mut s: *mut Scope, now: &Moment) -> bool {
        // SAFETY: as in `blocked`.
        unsafe {
            while !s.is_null() {
                if (*s).is_cancelled() || ((*s).has_deadline && (*s).deadline <= now.get()) {
                    return true;
                }
                s = if (*s).shield { null_mut() } else { (*s).parent };
            }
        }
        false
    }

    /// The earliest deadline of `s` and its ancestors, up to and including
    /// the nearest shield (`World::deadline`).
    fn deadline(mut s: *mut Scope) -> Option<i64> {
        let mut best: Option<i64> = None;
        // SAFETY: as in `blocked`.
        unsafe {
            while !s.is_null() {
                if (*s).has_deadline {
                    best = Some(best.map_or((*s).deadline, |b| b.min((*s).deadline)));
                }
                s = if (*s).shield { null_mut() } else { (*s).parent };
            }
        }
        best
    }

    /// Writes into `s` a scope under `parent` whose own deadline is
    /// `own`, or none; a deadline past `Instant`'s range never comes.
    fn open_scope(s: *mut Scope, parent: *mut Scope, own: Option<i64>, shield: bool) {
        let deadline = match (own, shield) {
            (own, true) => own,
            (Some(o), false) => Some(deadline(parent).map_or(o, |d| d.min(o))),
            (None, false) => deadline(parent),
        };
        if s.is_null() {
            internal(b"a scope with no record");
        }
        // SAFETY: `s` is the emitted frame's scope record, uninitialised.
        unsafe {
            s.write(Scope {
                parent,
                cancelled: AtomicBool::new(false),
                has_deadline: deadline.is_some(),
                shield,
                narrow: Narrow::No,
                deadline: deadline.unwrap_or(0),
            });
        }
    }

    /// `now + max(limit, 0)`, or none past `Instant`'s range.
    fn after(limit: i64) -> Option<i64> {
        cap::agl_rt_clock_now().checked_add(limit.max(0))
    }

    /// `within` (and `isolate`, with no limit): writes into `s` a child of
    /// `parent` whose deadline is `limit` from now, or the parent's when
    /// that is earlier (`World::child`).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_scope_child(
        s: *mut Scope,
        parent: *mut Scope,
        limit: i64,
        has_limit: bool,
    ) {
        let own = if has_limit { after(limit) } else { None };
        open_scope(s, parent, own, false);
    }

    /// `shielded`: writes into `s` a shielded child of `parent`, its
    /// deadline `limit` from now and its own (`World::shielded`).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_scope_shielded(s: *mut Scope, parent: *mut Scope, limit: i64) {
        open_scope(s, parent, after(limit), true);
    }

    /// Whether a `within` or `shielded` body that returned gives
    /// `TimedOut` (`natives/sys.rs` `timed`; IMP-18): the deadline walked
    /// up to the shield is at or before now, or the scope's own flag is
    /// set. An ancestor's flag alone does not count.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_scope_timed_out(s: *mut Scope) -> bool {
        let now = cap::agl_rt_clock_now();
        // SAFETY: the emitted frame's scope record, written by an open.
        deadline(s).is_some_and(|d| d <= now)
            || unsafe { s.as_ref() }.is_some_and(Scope::is_cancelled)
    }

    fn done(t: *mut Task) -> bool {
        // SAFETY: a task record lives until [`forget`] frees it, and only
        // a joiner, whose handle keeps it, waits on it.
        unsafe { (*t).state == State::Done }
    }

    /// Whether nothing can take what ended task `t` left (design 926, Part
    /// E): it was cancelled, or no handle names it. Its group's first trap
    /// stays for the group's report (TK-7).
    ///
    /// # Safety
    /// `t` is a live record, ended, and the caller has the lock.
    unsafe fn done_with(t: *mut Task) -> bool {
        // SAFETY: the caller's; a group outlives the tasks in it.
        unsafe {
            ((*t).handles == 0 || (*t).settled)
                && match (*t).outcome {
                    Outcome::Value => true,
                    Outcome::Failed => (*(*t).group).failure != t,
                    Outcome::Running | Outcome::Taken => false,
                }
        }
    }

    /// The value of an ended task, taken from it: whoever has this releases it
    /// ([`Value::release`]), without the lock. The task's record keeps the
    /// bytes meanwhile.
    #[must_use]
    struct Value(*mut Task);

    impl Value {
        fn release(self) {
            super::unlocked(b"a task's value was released under the scheduler's lock");
            // SAFETY: the record outlives this, which was made of it, and its
            // slot holds the value.
            unsafe {
                if let Some(d) = (*self.0).drop {
                    races::take(self.0.cast());
                    d((*self.0).slot);
                }
            }
        }
    }

    /// Takes the value of ended task `t`, if one is left.
    ///
    /// # Safety
    /// `t` is a live record, which nothing frees before the value is released.
    unsafe fn take_value(t: *mut Task) -> Option<Value> {
        // SAFETY: the caller's.
        unsafe {
            ((*t).outcome == Outcome::Value).then(|| {
                (*t).outcome = Outcome::Taken;
                Value(t)
            })
        }
    }

    /// Takes what ended task `t` left, which nothing else can take, and takes
    /// `t` out of its group: only a handle still names its record.
    ///
    /// # Safety
    /// As [`take_value`]; `t` is in its group's list, and the caller has the
    /// lock.
    unsafe fn empty(t: *mut Task) -> Option<Value> {
        // SAFETY: the caller's.
        unsafe {
            let v = take_value(t);
            (*t).outcome = Outcome::Taken;
            leave_group(t);
            v
        }
    }

    /// Takes ended task `t` out of its group before the group ends.
    ///
    /// # Safety
    /// `t` is a live record in its group's list, and the caller has the lock.
    unsafe fn leave_group(t: *mut Task) {
        // SAFETY: the caller's; a group outlives its tasks.
        unsafe {
            let g = (*t).group;
            (*g).tasks.remove(&raw mut (*t).node);
            (*g).ended = (*g).ended.saturating_sub(1);
            (*t).group = null_mut();
        }
    }

    /// Frees ended task `t`'s record, which no list, handle or wait names
    /// and whose stack does not run; its value was taken or released.
    ///
    /// # Safety
    /// `t` is a live record, not used after.
    unsafe fn forget(w: &World, t: *mut Task) {
        let _mine = races::mine();
        // SAFETY: the caller's.
        unsafe {
            if cfg!(agl_audit) && !w.board.forgot(&raw mut (*t).node) {
                internal(b"a task a list still names was freed");
            }
            (*t).report.drop();
            free((*t).slot);
            free(t.cast());
        }
        crate::count::task_gone();
    }

    /// Cancels group `g`'s scope: any task under it may go on.
    fn cancel_group(w: &mut World, g: *mut Group) {
        // SAFETY: a group record lives until its end returns.
        unsafe { (*g).scope.cancel() };
        w.board.rescan();
    }

    /// Cancels task `t`'s scope: `Task.cancel`, the end of its group's
    /// body. A task that ended has no wait to cut short.
    fn cancel_task(w: &mut World, t: *mut Task) {
        // SAFETY: its group, its joiner or its holder cancels it, and each
        // names a live record.
        unsafe { (*t).scope.cancel() };
        if !done(t) {
            w.board.rescan();
        }
    }

    fn all_done(g: *mut Group) -> bool {
        // SAFETY: a group record lives until its end returns.
        unsafe { (*g).ended == (*g).tasks.len() }
    }

    /// The task whose record holds `n`.
    fn task_of(n: *mut Node) -> *mut Task {
        // SAFETY: every node on the board is the `node` of a `Task`.
        unsafe { n.byte_sub(core::mem::offset_of!(Task, node)).cast() }
    }

    /// The task records, as a decision judges them, and the poller if there is
    /// one.
    struct Records<'a>(Option<&'a Poller>);

    // SAFETY, for each method: a node on the board is a live task's, and
    // what a parked task waits for lives while it waits.
    impl Tasks for Records<'_> {
        type Task = *mut Task;
        type Group = *mut Group;

        fn state(&self, n: *mut Node) -> State {
            // SAFETY: as above.
            unsafe { (*task_of(n)).state }
        }

        fn set_ready(&mut self, n: *mut Node) {
            let t = task_of(n);
            // SAFETY: as above.
            unsafe {
                if let State::Chan = (*t).state {
                    chan::grant((*t).wait, n);
                }
                (*t).state = State::Ready;
            }
        }

        fn cancelled(&self, n: *mut Node, now: &Moment) -> bool {
            // SAFETY: as above.
            blocked_at(unsafe { (*task_of(n)).waits_in }, now)
        }

        fn done(&self, t: *mut Task) -> bool {
            done(t)
        }

        fn was_cancelled(&self, t: *mut Task) -> bool {
            // SAFETY: as above.
            unsafe { (*t).scope.is_cancelled() }
        }

        fn cancel(&mut self, t: *mut Task) {
            // SAFETY: as above.
            unsafe { (*t).scope.cancel() };
        }

        fn all_done(&self, g: *mut Group) -> bool {
            all_done(g)
        }

        fn ended_in(&self, g: *mut Group) -> usize {
            // SAFETY: as above.
            unsafe { (*g).ended }
        }

        fn chan_ready(&self, n: *mut Node, now: &Moment) -> bool {
            let t = task_of(n);
            // SAFETY: as above.
            let (wait, scope) = unsafe { ((*t).wait, (*t).waits_in) };
            // SAFETY: a waiter's channels are held by its ends.
            let ch = |c: *mut Chan| unsafe { &*c };
            if blocked_at(scope, now) {
                return true;
            }
            match wait {
                Wait::None => false,
                Wait::Recv(c) => ch(c).turn_came(false, n),
                Wait::Send(c) => ch(c).turn_came(true, n),
                Wait::Select(a, k) => chan::arms(a, k).iter().enumerate().any(|(i, arm)| {
                    blocked_at(chan::arm_scope(arm).cast(), now) || chan::arm_came(arm, i, n)
                }),
                // NS-8: the backlog has no sender, so only a queued
                // connection readies an accept.
                Wait::Net(NetWait::Accept, c) => ch(c).queued() > 0,
                Wait::Net(NetWait::Read | NetWait::Http, c) => ch(c).recv_ready(),
                Wait::Host(h) => self.0.is_some_and(|p| p.host_ready(h)),
                Wait::Cell(c) => chan::Cell::handed_to(c, n),
                Wait::Par(_) => false,
            }
        }

        fn par_over(&self, n: *mut Node) -> bool {
            // SAFETY: as above; what it waits on is in its frame.
            match unsafe { (*task_of(n)).wait } {
                Wait::Par(p) => unsafe { &*p }.over(),
                _ => false,
            }
        }

        /// The deadlines are those `agl-interp`'s `next_timer` finds over
        /// a parked task: of its scope and of a waiting `select` arm's,
        /// up to a shield.
        fn next_wake(&self, n: *mut Node, now: &Moment) -> Option<i64> {
            let t = task_of(n);
            // SAFETY: as above; a waiting select's arms live in its frame.
            let (state, waits_in, wait) = unsafe { ((*t).state, (*t).waits_in, (*t).wait) };
            let after = |t: Option<i64>| t.filter(|t| *t > now.get());
            let mut best = after(deadline(waits_in));
            if let State::Sleep(until) = state {
                best = earlier(best, after(Some(until)));
            }
            if let Wait::Select(a, n) = wait {
                for arm in chan::arms(a, n) {
                    best = earlier(best, after(deadline(chan::arm_scope(arm).cast())));
                }
            }
            best
        }
    }

    /// One scheduling decision (`World::decide`): the next task to run, if one
    /// is ready in the calling worker's lane. While tasks are ready the poller
    /// is looked at without waiting only now and then ([`super::poll_due`]),
    /// since each look is a system call (AR-82). The turn of the task picked starts here. The lock
    /// is never let go: the task that paused may still be on the stack this
    /// runs on, and must not be resumed yet. `ended` says that a turn did.
    fn pick(w: &mut World, ended: bool) -> Option<*mut Task> {
        // It runs in whichever task paused, which hands nothing to those
        // whose timer or host wait it sees end.
        let _mine = races::mine();
        let mut now = Moment::of(self::now);
        // The mean turn decides who waits on the poller. While a task waits on
        // the host the poller needs the time anyway.
        if ended && w.crew.may_spread() && w.board.host_waits() {
            let at = Reading {
                clock: now.get(),
                tick: crate::arch::ticks(),
            };
            // SAFETY: the calling worker's own.
            w.crew.turn_took(unsafe { (*own()).turn.length(at) });
        }
        w.since_poll = w.since_poll.saturating_add(1);
        if super::poll_due(w.board.host_waits(), w.since_poll, w.last_poll, &now) {
            w.glance(now.get());
            now = Moment::known(self::now());
        }
        // It looks its lane up once.
        w.board.act_on(worker().lane.get());
        fire_timers(w, &now);
        let mut records = Records(w.poller.as_ref());
        let next = match super::decide(&mut records, &mut w.board, &now, &mut w.rng) {
            Ok(next) => next,
            Err(wrong) => internal(wrong),
        };
        let Next::Run(k, n) = next else {
            w.board.act_on(null_mut());
            return None;
        };
        let Some(picked) = w.board.ready_at(k) else {
            internal(b"a decision picked no task");
        };
        if n > 1 && crate::simulated() {
            // Two or more were ready, so the pick drew (design 715, "The
            // trace").
            // SAFETY: a ready task is a record.
            let ran = unsafe { (*picked).id };
            crate::trace::task(since_epoch(now.get()), w.board.ready_ids(), ran);
        }
        w.board.take(k);
        w.board.act_on(null_mut());
        w.crew.turned();
        // SAFETY: the calling worker's own.
        unsafe { (*own()).turn.start(now.seen()) };
        Some(task_of(picked))
    }

    /// What the worker goes on with whose task paused or ended: the next task,
    /// or an idle stack, which waits for one. That also has the jobs to drop
    /// that were given up, for which the lock is let go.
    fn next(w: &mut World) -> *mut Task {
        if w.poller.as_ref().is_some_and(Poller::has_given_up) {
            return idle::idle_stack(w);
        }
        match pick(w, true) {
            Some(next) => next,
            None => idle::idle_stack(w),
        }
    }

    /// `now` as nanoseconds since the simulated clock's start.
    pub(crate) fn since_epoch(now: i64) -> u64 {
        now.saturating_sub(cap::EPOCH).max(0).cast_unsigned()
    }

    /// Delivers each `after` timer due at `now` (`World::fire_timers`;
    /// TK-4). One whose last `Receiver` went left the heap then (TK-18).
    fn fire_timers(w: &mut World, now: &Moment) {
        // As in `decide`.
        let _mine = races::mine();
        if w.next_timer().is_some() {
            chan::fire_due(&mut w.timers, now.get());
        }
        #[cfg(agl_audit)]
        if w.seen_timer() != w.next_timer() {
            internal(b"the next timer is wrong");
        }
    }

    /// No task can run and nothing is pending (DOC-SPEC 11 Scheduling;
    /// TK-9, BK-37): the report `agl run` writes, one line per blocked
    /// task in id order, then exit 101 at once, nothing unwound.
    fn deadlock(w: &World) -> ! {
        let mut put = |b: &[u8]| err(b);
        put(crate::sys::loc(w.main.at));
        put(b": deadlock: no task can run\n");
        for t in w.board.live().map(task_of) {
            // SAFETY: live tasks are records; a joined task's and a
            // group's live while waited for.
            unsafe {
                let state = (*t).state;
                if !state.waits() {
                    continue;
                }
                put(b"  ");
                super::write_who((*t).node.id, crate::sys::loc((*t).spawned), &mut put);
                put(b" waits at ");
                put(crate::sys::loc((*t).at));
                put(b" ");
                let joined = match state {
                    State::Join(j) => (*j).node.id,
                    _ => 0,
                };
                let opened = match state {
                    State::GroupEnd(g) | State::AnyDone(g, _) => crate::sys::loc((*g).opened),
                    _ => b"",
                };
                super::write_state(state, joined, opened, &mut put);
                chan::write_wait((*t).wait, &mut put);
                put(b"\n");
            }
        }
        die(101)
    }

    /// The clock a timer is set by.
    pub(crate) fn now() -> i64 {
        cap::agl_rt_clock_now()
    }

    fn reading() -> Reading {
        Reading {
            clock: now(),
            tick: arch::ticks(),
        }
    }

    /// [`super::Turn::SHARE`] in ticks; 0 until the scheduler's state is made.
    static SHARE: AtomicU64 = AtomicU64::new(0);

    /// A fresh channel id.
    pub(crate) fn new_chan_id() -> u64 {
        let mut w = lock();
        let id = w.next_chan;
        w.next_chan += 1;
        id
    }

    /// Gives channel `c` a timer that fires at `at`.
    pub(crate) fn add_timer(c: *mut Chan, at: i64) {
        let w = &mut *lock();
        w.board.clocked();
        chan::start_timer(c, &raw mut w.timers, at);
        #[cfg(agl_audit)]
        {
            chan::hold(c);
            w.timed.push(c);
        }
    }

    /// `main` returned: the timers still pending never fire, and the heap
    /// lets go of their channels.
    pub(crate) fn drop_timers() {
        let w = &mut *lock();
        chan::stop_timers(&mut w.timers);
        #[cfg(agl_audit)]
        {
            // Every timer went, so this lets go of every channel.
            w.seen_timer();
            w.timed.free();
        }
    }

    impl World {
        /// One draw among `n` ready choices (TK-16): none below 2.
        pub(crate) fn draw(&mut self, n: usize) -> usize {
            if n < 2 { 0 } else { self.rng.index(n) }
        }
    }

    /// The running task blocks on what `wait` says through `scope`, at
    /// `site`, until a decision picks it again. The lock it comes with is held
    /// until the task is parked, and again from when it is picked: what it was
    /// woken for is still there (BK-115).
    #[must_use]
    pub(crate) fn block(w: Guard, wait: Wait, scope: *mut Scope, site: i32) -> Guard {
        let me = me();
        // SAFETY: the running task's record.
        unsafe {
            (*me).wait = wait;
            (*me).at = site;
        }
        let w = pause(w, State::Chan, scope);
        // SAFETY: as above.
        unsafe { (*me).wait = Wait::None };
        chan::left(wait);
        w
    }

    /// [`block`] on host I/O that the poller remembers until the running task
    /// takes it, so that what came before the call is not missed.
    pub(crate) fn block_on_host(h: HostWait, scope: *mut Scope, site: i32) {
        drop(block(lock(), Wait::Host(h), scope, site));
    }

    /// The run's poller, under the lock for each use.
    pub(crate) struct LockedHost;

    impl crate::poll::Host for LockedHost {
        fn with<R>(&mut self, f: impl FnOnce(&mut Poller) -> R) -> R {
            let mut w = lock();
            let r = f(w.host());
            // Letting go may wake a worker, and `f`'s caller reads why it failed.
            let e = crate::poll::errno();
            drop(w);
            crate::poll::set_errno(e);
            r
        }
    }

    /// [`Poller::submit`] for the running task, with the lock let go while the
    /// helper thread is made.
    pub(crate) fn submit(run: extern "C" fn(*mut u8), arg: *mut u8) -> Option<u64> {
        let job = lock().host().make(run, arg)?;
        // The poller has it until it is back, so `job` is not read once the
        // thread runs.
        let id = job.id();
        if job.start() {
            return Some(id);
        }
        lock().host().unmake(job);
        None
    }

    /// [`Poller::take`] for the running task.
    pub(crate) fn take_job(j: u64) -> Option<*mut u8> {
        lock().host().take(j)
    }

    /// [`Poller::abandon`] for the running task.
    pub(crate) fn abandon(j: u64, drop: extern "C" fn(*mut u8)) {
        let gone = lock().host().abandon(j, drop);
        if let Some(gone) = gone {
            gone.drop();
        }
    }

    /// Whether a wait on the host failed: what waits on it then stops the run
    /// (design 844).
    pub(crate) fn host_broke() -> bool {
        lock().host().broken
    }

    /// The running task waits for the helpers of its `par_map`, as `wait`
    /// says; no cancellation or deadline ends that.
    #[must_use]
    pub(crate) fn wait_for_job(w: Guard, wait: Wait) -> Guard {
        let me = me();
        // SAFETY: the running task's record.
        unsafe { (*me).wait = wait };
        let w = pause(w, State::Par, null_mut());
        // SAFETY: as above.
        unsafe { (*me).wait = Wait::None };
        w
    }

    /// The running task's node.
    pub(crate) fn running_node() -> *mut Node {
        // SAFETY: the running task's record.
        unsafe { &raw mut (*me()).node }
    }

    /// Gives back the stack of a task that ended, now that it no longer
    /// runs, and frees its record if nothing can reach it.
    fn reap(w: &mut World) {
        let z = {
            let _mine = races::mine();
            // SAFETY: the calling worker's own.
            core::mem::replace(unsafe { &mut (*own()).zombie }, Zombie::NONE)
        };
        if !z.stack.is_null() {
            z.fiber.gone();
            // Alone, a worker keeps nobody waiting.
            let given = if w.crew.may_spread() {
                w.stacks.give_later(z.stack)
            } else {
                w.stacks.give(z.stack)
            };
            if !given {
                not_given_back();
            }
        }
        if !z.task.is_null() {
            // SAFETY: [`finish`] took the record out of its group.
            unsafe { forget(w, z.task) };
        }
    }

    fn not_given_back() -> ! {
        internal(b"a task's stack could not be given back")
    }

    /// The calling worker is about to switch to task `next`, which it runs
    /// from then on.
    ///
    /// # Safety
    /// `next` is a live record with a stack.
    unsafe fn resume(w: &World, next: *mut Task) {
        // SAFETY: the caller's; `lay` wrote the head of its stack.
        unsafe {
            (*own()).task = next;
            (*next).state = State::Running;
            let (stack, len) = ((*next).stack, w.stacks.len());
            (*head::head_at(stack.addr(), len - 1))
                .worker
                .store(core::ptr::from_ref(worker()).cast_mut(), Ordering::Relaxed);
            fiber::leave(stack, len);
        }
    }

    /// Runs `next` in place of `me`, which is ready or blocked; returns
    /// when `me` is picked again. The lock stays held over the switch, and
    /// whoever arrives has it, so no worker resumes a task whose registers are
    /// not saved yet, or sees one ended that is still on its stack.
    fn switch_to(w: Guard, me: *mut Task, next: *mut Task) -> Guard {
        if next == me {
            // SAFETY: `me` is the running task's record.
            unsafe { (*me).state = State::Running };
            return w;
        }
        // SAFETY: `me` and `next` are live records; `next.sp` was saved by
        // `switch` or made by `init_stack`.
        unsafe {
            resume(&w, next);
            core::mem::forget(w);
            (*next).fiber.switch();
            arch::switch(&raw mut (*me).sp, (*next).sp);
        }
        fiber::arrive();
        // SAFETY: just switched to.
        unsafe { arrive() }
    }

    /// The lock that the task left behind had, now the running one's, once
    /// what that task left is given back if it ended.
    ///
    /// # Safety
    /// The calling task was just switched to, by [`switch_to`] or [`finish`].
    unsafe fn arrive() -> Guard {
        // SAFETY: the caller's: the same thread took it, and forgot it.
        let mut w = Guard(Some(unsafe { SCHED.adopt() }));
        reap(&mut w);
        w
    }

    /// The running task, after a decision: waits in `state` (or stays
    /// ready) while the task picked runs.
    #[must_use]
    fn pause(mut w: Guard, state: State, waits_in: *mut Scope) -> Guard {
        if cfg!(agl_audit) && super::held() {
            internal(b"a task switched in a `with` body or a constant's initializer");
        }
        let me = me();
        // SAFETY: the running task's record, whose node is in no list but
        // the live tasks'.
        unsafe {
            (*me).state = state;
            (*me).waits_in = waits_in;
            let _mine = races::mine();
            let n = &raw mut (*me).node;
            if state == State::Ready {
                w.board.step_aside(n);
            } else {
                let host = link(&mut w, n, state, (*me).wait);
                if chan::has_nothing((*me).wait) {
                    // Its call found that, and the scope not cancelled, in this
                    // hold, so there is nothing to judge until a wake.
                    let at = Records(w.poller.as_ref()).next_wake(n, &Moment::known(i64::MIN));
                    if let Some(at) = at {
                        w.board.wake_at(n, at);
                    }
                } else {
                    w.board.park(n, host);
                }
            }
        }
        let next = next(&mut w);
        let w = switch_to(w, me, next);
        // SAFETY: the task's own record, which runs again.
        unsafe { (*me).waits_in = null_mut() };
        w
    }

    /// Links node `n`, of the running task about to park in `state`, to
    /// what will wake it: `wait` says what, in [`State::Chan`]. Whether
    /// that is the host.
    ///
    /// # Safety
    /// `n` is in no wait list, and what the task waits for lives while it
    /// waits.
    unsafe fn link(w: &mut World, n: *mut Node, state: State, wait: Wait) -> bool {
        // SAFETY: the caller's.
        unsafe {
            match state {
                State::Join(t) => Node::wait_on(n, &raw mut (*t).joiner),
                State::GroupEnd(g) | State::AnyDone(g, _) => {
                    Node::wait_on(n, &raw mut (*g).waiter);
                }
                State::Chan => match wait {
                    Wait::Recv(c) | Wait::Net(_, c) => Node::wait_on(n, chan::waiters(c, false)),
                    Wait::Send(c) => Node::wait_on(n, chan::waiters(c, true)),
                    Wait::Select(a, k) => {
                        Node::wait_on_each(n, k, |i| chan::arm_waiters(a.add(i)));
                    }
                    Wait::Host(h) => {
                        if let Some(p) = w.poller.as_mut() {
                            Node::wait_on(n, p.waiters(h));
                        }
                        return true;
                    }
                    Wait::Cell(c) => Node::wait_on(n, chan::Cell::waiters(c)),
                    Wait::None | Wait::Par(_) => {}
                },
                State::Par => {
                    if let Wait::Par(p) = wait {
                        Node::wait_on(n, (*p).waiter());
                    }
                }
                // The clock, or a cancellation, wakes it.
                State::Sleep(_) => w.board.clocked(),
                State::Ready | State::Running | State::Done => {}
            }
        }
        false
    }

    /// A switch point where the running task could go on (TK-3). With no
    /// other task alive the decision is the running task, unseen.
    #[must_use]
    fn yield_now(mut w: Guard) -> Guard {
        if w.board.live_len() > 1 {
            return pause(w, State::Ready, null_mut());
        }
        // The decision `agl run` makes here still fires timers.
        let now = Moment::of(self::now);
        fire_timers(&mut w, &now);
        // SAFETY: the calling worker's own.
        unsafe { (*own()).turn.start(now.seen()) };
        w
    }

    /// The switch point of a channel `send`, `recv` or `select`, or of a
    /// socket read or write (BK-112): simulated, [`yield_now`]; else the running task
    /// may keep its turn ([`super::Turn`]), and the caller parks if its
    /// call then cannot complete. The call goes on in the hold it gives.
    #[must_use]
    pub(crate) fn soft_yield() -> Guard {
        let w = lock();
        // A decision looks at the poller, wakes sleepers and fires timers.
        let timely = w.board.timely();
        // SAFETY: the calling worker's own.
        if !crate::simulated() && unsafe { (*own()).turn.keep(timely.then(reading)) } {
            return w;
        }
        yield_now(w)
    }

    /// The preemption flag (GT-3), which a loop with no switch point loads
    /// once per strip of at most 4096 passes: whether another task is
    /// alive ([`super::asks`]) or an item of a `par_map` may be given up, so
    /// the loop calls [`agl_rt_preempt`].
    // reason: the symbol name emitted code links against.
    #[allow(non_upper_case_globals)]
    #[unsafe(no_mangle)]
    pub static agl_rt_preempt_flag: AtomicU8 = AtomicU8::new(0);

    /// Sets the flag anew, after a task or a `par_map` began or ended.
    pub(crate) fn flag_loops(w: &World) {
        let on = super::asks(&w.board, crate::simulated()) || par::asks();
        agl_rt_preempt_flag.store(u8::from(on), Ordering::Relaxed);
    }

    /// A loop's strip check found the flag set: yields once the turn has
    /// had its time slice (DOC-SPEC 11 Scheduling; BK-122), unless the loop
    /// runs in code that must end first ([`super::hold`]). A loop that asks
    /// often does not read the clock each time ([`super::Turn::lets_by`]). True
    /// when the loop is in an item of a `par_map` that is given up: the caller
    /// raises. A helper's item yields as a task does.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_preempt() -> bool {
        if par::given_up() {
            return true;
        }
        // SAFETY: the calling worker's own, which nothing else has here.
        let turn = unsafe { &mut (*own()).turn };
        if !super::held()
            && !turn.lets_by(arch::ticks(), SHARE.load(Ordering::Relaxed))
            && turn.is_over(reading())
        {
            drop(yield_now(lock()));
        }
        false
    }

    /// `main`'s `Io`: the root scope.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_root() -> *mut Scope {
        // SAFETY: the state lasts, and `main` with it.
        unsafe { &raw mut (*world()).main.scope }
    }

    /// The switch point of a blocking call through `scope` (`Console`,
    /// `checkpoint`): true when the call then gives `Err(Cancelled)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_io_point(scope: *mut Scope) -> bool {
        drop(yield_now(lock()));
        blocked(scope)
    }

    /// `Clock.sleep` through `scope` for `span` nanoseconds
    /// (`agl-interp` `natives/time.rs`): 0 when it slept, 1 when
    /// cancelled, 2 when the wake time is past `Instant`'s range, which the
    /// caller traps.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_sleep(scope: *mut Scope, span: i64) -> i32 {
        let wake = match super::wake_at(cap::agl_rt_clock_now(), span, blocked(scope)) {
            Ok(t) => t,
            Err(code) => return code,
        };
        // Under the real `Io` a sleep that has to wait parks at once
        // (BK-112). One check decides it, so that each sleep is a switch
        // point even when its instant comes meanwhile.
        let w = lock();
        let mut w =
            if crate::simulated() || super::sleep_check(blocked(scope), now(), wake).is_some() {
                yield_now(w)
            } else {
                pause(w, State::Sleep(wake), scope)
            };
        loop {
            if let Some(code) = super::sleep_check(blocked(scope), cap::agl_rt_clock_now(), wake) {
                return code;
            }
            w = pause(w, State::Sleep(wake), scope);
        }
    }

    /// `io.group`: a group whose scope is a child of `parent`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_group_open(parent: *mut Scope, site: i32) -> *mut Group {
        let g: *mut Group = alloc(core::mem::size_of::<Group>()).cast();
        // SAFETY: a fresh block the size of a `Group`.
        unsafe {
            g.write(Group {
                scope: Scope::child(parent),
                tasks: Siblings::new(),
                ended: 0,
                waiter: Waiters::new(),
                failure: null_mut(),
                opened: site,
            });
        }
        g
    }

    /// The end of group `g` (DOC-SPEC 11 rules 4 and 5): after a body that
    /// returned, every task not joined or cancelled is cancelled; after
    /// one that trapped, the group is. Then it waits for every task and
    /// frees the group. The body's bindings, and so every handle, are
    /// gone: the one task that can still be in it is the first to trap.
    /// True when the body returned and a task trapped: that trap's report
    /// is now the running task's, which the caller raises (TK-7).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_group_end(g: *mut Group, trapped: i32) -> bool {
        let trapped = trapped != 0;
        let mut w = lock();
        // SAFETY: `g` is the open group's record, freed only here.
        unsafe {
            if trapped {
                cancel_group(&mut w, g);
            } else {
                for t in (*g).records() {
                    if !(*t).settled {
                        cancel_task(&mut w, t);
                    }
                }
            }
            while !all_done(g) {
                (*me()).at = (*g).opened;
                // It waits in the scope the group was opened through,
                // whose deadline the clock may stop at.
                w = pause(w, State::GroupEnd(g), (*g).scope.parent);
            }
            let failure = (*g).failure;
            let raise = !trapped && !failure.is_null();
            if raise {
                raise_again(failure);
            }
            races::take(g.cast());
            for t in (*g).records() {
                if cfg!(agl_audit) && t != failure {
                    internal(b"a task was left in a group that ended");
                }
                forget(&w, t);
            }
            let _mine = races::mine();
            free(g.cast());
            raise
        }
    }

    /// `g.spawn`: a task in group `g` that runs `entry(task, func, env,
    /// slot)` with a `size`-byte slot for its value, which `drop` releases
    /// if nobody joins it. It is ready and runs at a later switch point;
    /// spawning is not one. Null when it cannot start (TK-13, D-75): the
    /// `OutOfMemory` report at `site` is written and the caller raises.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_spawn(
        g: *mut Group,
        entry: Entry,
        func: *mut u8,
        env: *mut u8,
        size: i64,
        drop: Drop,
        site: i32,
    ) -> *mut Task {
        spawn(g, body(entry, func, env, size, drop), 1, site, |_| {})
    }

    /// [`agl_rt_spawn`] of a `()` body, no handle to the task given out:
    /// a `g.lines` or `g.chunks` reader. The group's end still waits for
    /// it, and its record goes when it ends unless it trapped. The caller
    /// only compares what it gives with null.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_spawn_detached(
        g: *mut Group,
        entry: Entry,
        func: *mut u8,
        env: *mut u8,
        size: i64,
        site: i32,
    ) -> *mut Task {
        spawn(g, body(entry, func, env, size, None), 0, site, |_| {})
    }

    /// `net.serve`'s task for one connection (design 736): as
    /// [`agl_rt_spawn_detached`], its slot holding `conn`, which the
    /// entry reads and hands to the handler. Null as `agl_rt_spawn` gives
    /// it; `conn` is then still the caller's.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_serve_spawn(
        g: *mut Group,
        entry: Entry,
        func: *mut u8,
        env: *mut u8,
        conn: *mut u8,
        site: i32,
    ) -> *mut Task {
        // SAFETY: the 8-byte slot of a task that is not yet there to see.
        let hold = |slot: *mut u8| unsafe { slot.cast::<*mut u8>().write(conn) };
        spawn(g, body(entry, func, env, 8, None), 0, site, hold)
    }

    /// What a new task runs: `entry(task, func, env, slot)` with a `size`-byte
    /// slot, `drop` releasing a value left in it.
    #[derive(Clone, Copy)]
    struct Body {
        entry: Entry,
        func: *mut u8,
        env: *mut u8,
        size: usize,
        drop: Drop,
    }

    fn body(entry: Entry, func: *mut u8, env: *mut u8, size: i64, drop: Drop) -> Body {
        Body {
            entry,
            func,
            env,
            size: usize::try_from(size).unwrap_or(0),
            drop,
        }
    }

    /// [`new_task`] of a body whose environment crosses to it alone (GT-8).
    fn spawn(
        g: *mut Group,
        body: Body,
        handles: u32,
        site: i32,
        fill: impl FnOnce(*mut u8),
    ) -> *mut Task {
        // Before the task is there, which another worker may run at once.
        crate::count::cross_env(body.env);
        new_task(g, body, handles, site, fill)
    }

    /// A stack for the new task `t`, ready to run it from the second pointer
    /// on, under a heap limit of `heap` bytes; else why it cannot start. With
    /// it comes the lock, in the hold that found that `t` may start. It is let
    /// go while the host makes the stack ready, so that other workers go on.
    fn stack_for(t: *mut Task, heap: usize) -> (Guard, Result<(*mut u8, *mut u8), super::Refused>) {
        let mut w = lock();
        idle::before_a_task(&mut w);
        if !super::admits(w.board.live_len(), heap) {
            return (w, Err(super::Refused::Heap));
        }
        let len = w.stacks.len();
        let ready = |stack: *mut u8| {
            // SAFETY: a stack nothing runs on, and a fresh record.
            let sp = unsafe {
                let h = head::lay(stack, len, table::program_seed());
                arch::init_stack(h.cast(), start, t.cast())
            };
            (stack, sp)
        };
        let mut made = None;
        if let Some(found) = w.stacks.find() {
            drop(w);
            let opened = found.open(len).map(ready);
            w = lock();
            match opened {
                Ok(both) => made = Some(both),
                Err(found) => w.stacks.keep_shut(found),
            }
        }
        let Some((stack, sp)) = made.or_else(|| w.stacks.take().map(ready)) else {
            return (w, Err(super::Refused::Map));
        };
        // Others may have started tasks since.
        if !super::admits(w.board.live_len(), heap) {
            if !w.stacks.give_later(stack) {
                not_given_back();
            }
            return (w, Err(super::Refused::Heap));
        }
        (w, Ok((stack, sp)))
    }

    /// A ready task in `g` that runs `body`, named by `handles` handles, its
    /// slot written by `fill`; null, with the `OutOfMemory` report at `site`
    /// written, when it cannot start. The task is whole before another sees
    /// it, but for what the lock guards.
    fn new_task(
        g: *mut Group,
        body: Body,
        handles: u32,
        site: i32,
        fill: impl FnOnce(*mut u8),
    ) -> *mut Task {
        let t: *mut Task = alloc(core::mem::size_of::<Task>()).cast();
        // SAFETY: a fresh record, and a slot of `size` bytes.
        unsafe {
            t.write(task(&raw mut (*g).scope, g));
            (*t).entry = Some(body.entry);
            (*t).func = body.func;
            (*t).env = body.env;
            (*t).slot = alloc(body.size);
            (*t).size = body.size;
            (*t).drop = body.drop;
            (*t).handles = handles;
            (*t).spawned = site;
            fill((*t).slot);
        }
        // SAFETY: a constant the emitted module defines.
        let heap = usize::try_from(unsafe { agl_heap_bytes }).unwrap_or(0);
        let (mut held, made) = stack_for(t, heap);
        let w = &mut *held;
        let (stack, sp) = match made {
            Ok(both) => both,
            Err(why) => {
                drop(held);
                // SAFETY: made above, and named nowhere.
                unsafe {
                    free((*t).slot);
                    free(t.cast());
                }
                let mut text = [0u8; 64];
                let msg: &[u8] = match why {
                    super::Refused::Heap => super::heap_passed(heap, &mut text),
                    super::Refused::Map => b"could not start a task",
                };
                trap_with(b"OutOfMemory", msg, site);
                return null_mut();
            }
        };
        // SAFETY: a fresh record.
        unsafe {
            (*t).stack = stack;
            (*t).fiber = races::Fiber::made();
            (*t).sp = sp;
            (*t).node.id = w.next_task;
            w.next_task += 1;
            (*g).tasks.add(&raw mut (*t).node);
            w.board.add(&raw mut (*t).node);
            // The record, what is in its slot, and the head of its stack.
            races::give(t.cast());
            w.board.go(&raw mut (*t).node);
        }
        crate::count::task_made();
        flag_loops(w);
        t
    }

    /// `task.each(io, items, body, limit:)` (DOC-SPEC 11; `agl-interp`
    /// `natives/task.rs` `each`): a group of its own under `io`, with at
    /// most `limit` bodies in flight, started in input order; starting is
    /// not a switch point. Body `k` runs `entry(task, func, env, slot)` on
    /// a slot holding item `k` of the `n` at `items`, `item` bytes each,
    /// and leaves its `size`-byte result there, which moves to `out` in
    /// input order once every body has ended. With none to start it waits
    /// in [`State::AnyDone`] through `io`, a decision (TK-2). After a trap,
    /// or a body that could not start, it starts no more and waits for
    /// every running body, which cancelling the group reaches; then it
    /// releases the results with `drop`, and
    /// returns 1, the trap's report now the running task's, which the
    /// caller raises. 0 when every body returned. The call holds one owner
    /// of `env`, which it releases.
    // reason: an entry the emitted code calls with one operand a value.
    #[allow(clippy::too_many_arguments)]
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_each(
        io: *mut Scope,
        items: *const u8,
        n: i64,
        item: i64,
        entry: Entry,
        func: *mut u8,
        env: *mut u8,
        size: i64,
        drop: Drop,
        out: *mut u8,
        limit: i64,
        site: i32,
    ) -> i32 {
        let n = usize::try_from(n).unwrap_or(0);
        let item = usize::try_from(item).unwrap_or(0);
        let size = usize::try_from(size).unwrap_or(0);
        let limit = usize::try_from(limit).unwrap_or(0).max(1);
        let g = agl_rt_group_open(io, site);
        // The environment crosses to the bodies, which share the call's
        // owner (GT-8).
        crate::count::cross_env(env);
        let mut next = 0;
        // A task that could not start: its `OutOfMemory` report is the
        // running task's.
        let mut oom = false;
        let body = Body {
            entry,
            func,
            env,
            size: item.max(size),
            drop,
        };
        // SAFETY: `g` is the record opened above, freed at the end; its
        // tasks are records until then, each slot `item.max(size)` bytes;
        // `items` holds `n` items and `out` room for `n` results.
        let failed = unsafe {
            let mut w = lock();
            loop {
                while !oom
                    && (*g).failure.is_null()
                    && (*g).tasks.len().saturating_sub((*g).ended) < limit
                    && next < n
                {
                    core::mem::drop(w);
                    let from = items.add(next * item);
                    let fill = |slot| core::ptr::copy_nonoverlapping(from, slot, item);
                    let t = new_task(g, body, 1, site, fill);
                    w = lock();
                    if t.is_null() {
                        oom = true;
                        cancel_group(&mut w, g);
                        break;
                    }
                    next += 1;
                }
                if oom {
                    // As `agl-interp`'s `each` after a failed start: the
                    // group's end, one wait for every body (BK-42).
                    while !all_done(g) {
                        (*me()).at = (*g).opened;
                        w = pause(w, State::GroupEnd(g), (*g).scope.parent);
                    }
                    break;
                }
                let seen = (*g).ended;
                // Above, `next < n` with no failure stops only at `limit`.
                if (*g).tasks.len() == seen && (oom || !(*g).failure.is_null() || next == n) {
                    break;
                }
                (*me()).at = site;
                w = pause(w, State::AnyDone(g, seen), io);
            }
            let failure = (*g).failure;
            let failed = oom || !failure.is_null();
            // Every body has ended; task `k` ran item `k`: the call holds
            // each task's handle, so none left before, and nothing else can
            // reach them now.
            core::mem::drop(w);
            races::take(g.cast());
            for (k, t) in (*g).records().enumerate() {
                if failed {
                    if let Some(v) = take_value(t) {
                        v.release();
                    }
                } else if (*t).outcome == Outcome::Value {
                    core::ptr::copy_nonoverlapping((*t).slot, out.add(k * size), size);
                }
                if !oom && t == failure {
                    raise_again(t);
                }
            }
            let w = lock();
            for t in (*g).records() {
                forget(&w, t);
            }
            let _mine = races::mine();
            free(g.cast());
            failed
        };
        crate::count::agl_rt_release_env(env);
        i32::from(failed)
    }

    /// The trap that task `t` ended in is the running task's from here.
    ///
    /// # Safety
    /// `t` is a live record, ended.
    unsafe fn raise_again(t: *mut Task) {
        // SAFETY: the caller's.
        unsafe { core::mem::replace(&mut (*t).report, Report::NONE) }.raise_again();
    }

    /// The first code a spawned task runs, on its own stack.
    extern "C" fn start(arg: *mut u8) -> ! {
        fiber::arrive();
        races::starts();
        races::take(arg);
        // SAFETY: a task's first code is what a switch to it runs.
        drop(unsafe { arrive() });
        let t: *mut Task = arg.cast();
        // SAFETY: the record `agl_rt_spawn` made.
        let trapped = unsafe {
            match (*t).entry {
                Some(f) => f(t, (*t).func, (*t).env, (*t).slot) != 0,
                None => internal(b"a task with no entry"),
            }
        };
        if !trapped {
            // The result crosses to its joiner, moved (GT-8).
            // SAFETY: the record `agl_rt_spawn` made, its slot written.
            unsafe { crate::count::cross_value((*t).slot, (*t).drop) };
        }
        finish(t, trapped)
    }

    /// Task `t` has ended, in a trap when `trapped`, its value or report
    /// kept for `join` and the group's end (`Interp::finish`), or, when
    /// neither can want it ([`done_with`]), released here, before anyone sees
    /// the task ended: what the value held is gone once its group ends. A trap
    /// cancels the group at once and is its failure if the first.
    fn finish(t: *mut Task, trapped: bool) -> ! {
        // Those a trap left. A body that returned has freed its own, or the
        // check below finds them.
        if trapped {
            crate::view::agl_rt_views_free(0);
        }
        #[cfg(agl_counts)]
        check_ledger(t, trapped);
        races::give(t.cast());
        // SAFETY: the running task's record and its group's.
        unsafe {
            races::give((*t).group.cast());
            (*t).report = head().end();
        }
        let mut w = lock();
        // SAFETY: as above.
        unsafe {
            let g = (*t).group;
            if trapped {
                (*t).outcome = Outcome::Failed;
                if (*g).failure.is_null() {
                    (*g).failure = t;
                }
                cancel_group(&mut w, g);
            } else {
                (*t).outcome = Outcome::Value;
            }
            let mut emptied = false;
            if (*t).outcome == Outcome::Value && done_with(t) {
                // Those that wait for the task are judged before those that
                // the release wakes (BK-111). It has not ended yet, so what
                // judges them meanwhile lets them wait on.
                (*t).joiner.wake();
                (*g).waiter.wake();
                let v = take_value(t);
                drop(w);
                if let Some(v) = v {
                    v.release();
                }
                w = lock();
                emptied = true;
            }
            (*t).state = State::Done;
            (*g).ended += 1;
            (*t).joiner.wake();
            (*g).waiter.wake();
            {
                let _mine = races::mine();
                w.board.end(&raw mut (*t).node);
            }
            flag_loops(&w);
            let zombie = &raw mut (*own()).zombie;
            zombie.write(Zombie {
                stack: (*t).stack,
                fiber: (*t).fiber,
                task: null_mut(),
            });
            (*t).stack = null_mut();
            // A handle may have gone since, or a cancellation come: neither
            // finds a value left to take.
            if emptied || done_with(t) {
                if empty(t).is_some() {
                    internal(b"an ended task left a value that nothing can take");
                }
                if (*t).handles == 0 {
                    (*zombie).task = t;
                }
            }
        }
        // An idle stack empties those of ended tasks, without the lock, once
        // there are enough. Each of them comes this way.
        let next = if w.stacks.many_spent() {
            idle::idle_stack(&mut w)
        } else {
            next(&mut w)
        };
        let mut gone = null_mut();
        // SAFETY: `next` is a live record whose `sp` was saved or made. The
        // lock stays held over the switch, as in `switch_to`.
        unsafe {
            resume(&w, next);
            core::mem::forget(w);
            races::ends();
            (*next).fiber.switch();
            arch::switch(&raw mut gone, (*next).sp);
        }
        internal(b"an ended task ran again")
    }

    /// `task.join()` (DOC-SPEC 11 rule 3): a switch point, then a wait for
    /// the task. 0 when its value is moved to `out`; 1 when it trapped,
    /// whose report is now the running task's and which the caller raises
    /// (TK-6). The task's group forgets it; its record waits for the
    /// handle's [`agl_rt_task_release`].
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_join(t: *mut Task, out: *mut u8, site: i32) -> i32 {
        let mut w = yield_now(lock());
        // SAFETY: the caller's handle keeps the record; `out` holds the
        // task's `size`-byte value.
        unsafe {
            while !done(t) {
                (*me()).at = site;
                // It waits in the scope it runs in, whose deadline the
                // clock may stop at and whose cancellation it forwards
                // (BK-48): a `within` literal may capture the task.
                w = pause(w, State::Join(t), running_scope());
            }
            races::take(t.cast());
            let code = match (*t).outcome {
                Outcome::Value => {
                    core::ptr::copy_nonoverlapping((*t).slot, out, (*t).size);
                    0
                }
                Outcome::Failed => {
                    raise_again(t);
                    1
                }
                Outcome::Running | Outcome::Taken => internal(b"a task joined twice"),
            };
            let g = (*t).group;
            // The trap goes on from here, so the group's end does not
            // raise it again.
            if (*g).failure == t {
                (*g).failure = null_mut();
            }
            (*t).outcome = Outcome::Taken;
            leave_group(t);
            code
        }
    }

    /// Ended task `t`, still running, released every value of its own, or
    /// the program ends here (DOC-SPEC 15, requirement 4), once the report of
    /// the trap that `t` ended in is written, if it did.
    #[cfg(agl_counts)]
    fn check_ledger(t: *mut Task, trapped: bool) {
        let report = || {
            if trapped {
                crate::write_report();
            }
        };
        // SAFETY: the caller's live record.
        let t = unsafe { &*t };
        head().ledger.check(report, || {
            super::write_who(t.node.id, crate::sys::loc(t.spawned), &mut err);
        });
    }

    /// `main` ended, with the globals and whatever else held values gone,
    /// and its trap's report written: nothing may be left of its own, nor
    /// of the program's.
    #[cfg(agl_counts)]
    pub(crate) fn check_ledgers() {
        check_ledger(me(), false);
        ledger::PROGRAM.check(|| {}, || err(b"the program"));
    }

    /// Where the running task's views start.
    pub(crate) fn views() -> *mut *mut View {
        // SAFETY: the running task's record.
        unsafe { &raw mut (*me()).views }
    }

    /// The scope the running task runs in (TK-3, BK-48): its innermost
    /// `group`, `within`, `shielded` or `isolate` body's, else its own.
    pub(crate) fn running_scope() -> *mut Scope {
        let me = me();
        // SAFETY: the running task's record.
        unsafe {
            if (*me).runs_in.is_null() {
                &raw mut (*me).scope
            } else {
                (*me).runs_in
            }
        }
    }

    /// Makes `s` the scope the running task runs in, for a `group`,
    /// `within`, `shielded` or `isolate` body; gives the one it replaces,
    /// for [`agl_rt_leave`] after the body, or at the catch point a trap
    /// out of it reaches.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_enter(s: *mut Scope) -> *mut Scope {
        // SAFETY: the running task's record.
        unsafe { core::mem::replace(&mut (*me()).runs_in, s) }
    }

    /// Restores the scope [`agl_rt_enter`] gave.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_leave(s: *mut Scope) {
        // SAFETY: the running task's record.
        unsafe { (*me()).runs_in = s };
    }

    /// `task.cancel()`: cancels the task's scope; the group's end still
    /// waits for it. Nothing can take its value any more, so that goes as
    /// the task ends, now if it has; the record waits for the handle's
    /// [`agl_rt_task_release`].
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_cancel(t: *mut Task) {
        let mut w = lock();
        cancel_task(&mut w, t);
        // SAFETY: the handle names a live record, and keeps it.
        let left = unsafe {
            (*t).settled = true;
            if done(t) && done_with(t) {
                empty(t)
            } else {
                None
            }
        };
        drop(w);
        if let Some(v) = left {
            v.release();
        }
    }

    /// One more binding or environment holds task `t`'s handle; null, a
    /// binding whose handle moved, is skipped.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_task_retain(t: *mut Task) {
        if !t.is_null() {
            let _held = lock();
            // SAFETY: the handle names a live record.
            unsafe { (*t).handles += 1 };
        }
    }

    /// A holder of task `t`'s handle is gone; null is skipped. With the
    /// last, a record its group let go of (joined, or its value released)
    /// is freed, and a value nobody took goes with it. A task still
    /// running is not cancelled: it goes as it ends. One that trapped
    /// stays to its group's end (TK-7).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_task_release(t: *mut Task) {
        if t.is_null() {
            return;
        }
        let mut w = lock();
        // SAFETY: the handle names a live record. A task that ended is not
        // the zombie: a switch since reaped its stack. One that no handle
        // names and no group lists is this call's alone, to release and free.
        unsafe {
            (*t).handles = match (*t).handles.checked_sub(1) {
                Some(n) => n,
                None => crate::sys::count_error(),
            };
            if (*t).handles > 0 {
                return;
            }
            if done(t) && done_with(t) {
                let left = empty(t);
                drop(w);
                if let Some(v) = left {
                    v.release();
                }
                w = lock();
            }
            if (*t).group.is_null() {
                forget(&w, t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stream_is_splitmix64_seeded_zero() {
        let mut r = SplitMix64::new(0);
        assert_eq!(r.next(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(r.next(), 0x6E78_9E6A_A1B9_65F4);
    }

    #[test]
    fn each_seed_starts_a_stream_of_its_own() {
        let mut starts: Vec<u64> = (0..2000).map(SplitMix64::start_of).collect();
        assert!(starts.iter().all(|s| s % 2 == 1), "never at 0");
        starts.sort_unstable();
        // Further apart than the draws of a run.
        assert!(starts.windows(2).all(|s| s[1] - s[0] > 1 << 32));
    }

    #[test]
    fn index_draws_again_above_the_last_whole_multiple() {
        // A power of two never draws again.
        let mut a = SplitMix64::new(0);
        let mut b = SplitMix64::new(0);
        assert_eq!(a.index(4), (b.next() % 4) as usize);
        // Below 2^63 + 1 the zone ends at 2^63 + 1: seed 0's first output
        // is past it, so the second is taken.
        let mut c = SplitMix64::new(0);
        assert_eq!(c.index((1 << 63) + 1), 0x6E78_9E6A_A1B9_65F4);
    }

    /// Task states by id, the scope each sleeps in cancelled or not, its
    /// deadline, and the group each is in; `Join` and `GroupEnd` name ids.
    struct Fake {
        states: Vec<State<usize, usize>>,
        cancelled: Vec<bool>,
        deadlines: Vec<Option<i64>>,
        groups: Vec<usize>,
        /// Whose helpers have all left its `par_map`.
        helped: Vec<bool>,
    }

    impl Fake {
        fn new(states: &[State<usize, usize>]) -> Fake {
            Fake {
                states: states.to_vec(),
                cancelled: vec![false; states.len()],
                deadlines: vec![None; states.len()],
                groups: vec![0; states.len()],
                helped: vec![false; states.len()],
            }
        }

        /// A board of the tasks as they stand, each parked one a
        /// candidate, and their nodes by id.
        fn board(&self) -> (Box<Board>, Vec<*mut Node>) {
            self.ordered(Order::Drawn)
        }

        fn ordered(&self, order: Order) -> (Box<Board>, Vec<*mut Node>) {
            let mut b = Box::new(Board::new(order));
            let nodes = (self.states.iter().zip(0..))
                .map(|(s, id)| {
                    let n = Box::into_raw(Box::new(Node::new(id)));
                    if *s != State::Done {
                        b.add(n);
                    }
                    if *s == State::Ready {
                        b.go(n);
                    } else if s.waits() {
                        b.park(n, false);
                    }
                    n
                })
                .collect();
            (b, nodes)
        }
    }

    fn at(n: *mut Node) -> usize {
        // SAFETY: the tests never free a node.
        usize::try_from(unsafe { (*n).id }).unwrap()
    }

    impl Tasks for Fake {
        type Task = usize;
        type Group = usize;

        fn state(&self, n: *mut Node) -> State<usize, usize> {
            self.states[at(n)]
        }

        fn set_ready(&mut self, n: *mut Node) {
            self.states[at(n)] = State::Ready;
        }

        fn cancelled(&self, n: *mut Node, now: &Moment) -> bool {
            self.cancelled[at(n)] || self.deadlines[at(n)].is_some_and(|d| d <= now.get())
        }

        fn done(&self, t: usize) -> bool {
            self.states[t] == State::Done
        }

        /// A task's own scope is the one it waits in.
        fn was_cancelled(&self, t: usize) -> bool {
            self.cancelled[t]
        }

        fn cancel(&mut self, t: usize) {
            self.cancelled[t] = true;
        }

        /// A channel waiter here goes on when its scope is cancelled.
        fn chan_ready(&self, n: *mut Node, now: &Moment) -> bool {
            self.cancelled(n, now)
        }

        fn par_over(&self, n: *mut Node) -> bool {
            self.helped[at(n)]
        }

        fn ended_in(&self, g: usize) -> usize {
            (0..self.states.len())
                .filter(|i| self.groups[*i] == g && self.states[*i] == State::Done)
                .count()
        }

        /// The tasks of group `g` are those in it, less the one ending it.
        fn all_done(&self, g: usize) -> bool {
            (0..self.states.len())
                .filter(|i| self.groups[*i] == g && self.states[*i] != State::GroupEnd(g))
                .all(|i| self.states[i] == State::Done)
        }

        fn next_wake(&self, n: *mut Node, now: &Moment) -> Option<i64> {
            let sleep = match self.states[at(n)] {
                State::Sleep(until) => Some(until),
                _ => None,
            };
            earlier(
                sleep.filter(|t| *t > now.get()),
                self.deadlines[at(n)].filter(|t| *t > now.get()),
            )
        }
    }

    use super::Next as Choice;

    /// A [`Choice`] with the task to run named by id.
    #[derive(PartialEq, Eq, Debug)]
    enum Next {
        Run(usize, usize),
        Wait(i64),
        Stuck,
    }

    /// [`super::decide`] at `now`.
    fn decide_at(
        w: &mut Fake,
        b: &mut Board,
        now: i64,
        rng: &mut SplitMix64,
    ) -> Result<Choice, &'static [u8]> {
        super::decide(w, b, &Moment::known(now), rng)
    }

    /// One decision over the tasks as they stand.
    fn decide(w: &mut Fake, now: i64, rng: &mut SplitMix64) -> Next {
        let (mut b, _) = w.board();
        match decide_at(w, &mut b, now, rng) {
            Ok(Choice::Run(k, n)) => Next::Run(at(b.ready_at(k).unwrap()), n),
            Ok(Choice::Idle(Some(t))) => Next::Wait(t),
            Ok(Choice::Idle(None)) => Next::Stuck,
            Err(wrong) => panic!("{}", String::from_utf8_lossy(wrong)),
        }
    }

    #[test]
    fn a_deadline_over_a_wait_it_does_not_end_is_waited_for_once() {
        // Task 0 ends group 1 and task 2 joins task 1, both under a
        // deadline at 10; task 1 sleeps to 30.
        let mut w = Fake::new(&[GroupEnd(1), Sleep(30), Join(1)]);
        w.groups = vec![0, 1, 0];
        w.deadlines = vec![Some(10), None, Some(20)];
        let (mut b, _) = w.board();
        let mut rng = SplitMix64::new(0);
        let mut go = |w: &mut Fake, now| decide_at(w, &mut b, now, &mut rng);
        assert_eq!(go(&mut w, 0), Ok(Choice::Idle(Some(10))));
        assert_eq!(go(&mut w, 10), Ok(Choice::Idle(Some(20))));
        // The join's deadline cancels task 1, whose sleep ends at once.
        assert_eq!(go(&mut w, 20), Ok(Choice::Run(0, 1)));
        assert_eq!(w.states, [GroupEnd(1), Ready, Join(1)]);
    }

    #[test]
    fn a_decision_reads_the_clock_only_where_an_instant_bears_on_it() {
        // Tasks 1 and 2 wait on a channel and for task 0.
        let plain = [Ready, State::Chan, Join(0)];
        let decided = |w: &mut Fake| {
            let (mut b, n) = w.board();
            let now = Moment::of(|| 7);
            let mut rng = SplitMix64::new(0);
            assert_eq!(
                super::decide(w, &mut b, &now, &mut rng),
                Ok(Choice::Run(0, 1))
            );
            assert_eq!(b.next_due(), w.next_wake(n[1], &Moment::known(7)));
            now.seen()
        };
        assert_eq!(decided(&mut Fake::new(&plain)), None);
        assert_eq!(decided(&mut Fake::new(&[Ready, Sleep(30)])), Some(7));
        let mut w = Fake::new(&plain);
        w.deadlines = vec![None, Some(20), None];
        assert_eq!(decided(&mut w), Some(7), "a deadline over a wait");
        // The clock is to end a wait judged at an earlier decision.
        let mut w = Fake::new(&[Ready, Sleep(9)]);
        let (mut b, _) = w.ordered(Order::Oldest);
        let mut rng = SplitMix64::new(0);
        assert_eq!(
            decide_at(&mut w, &mut b, 0, &mut rng),
            Ok(Choice::Run(0, 1))
        );
        let now = Moment::of(|| 9);
        assert_eq!(
            super::decide(&mut w, &mut b, &now, &mut rng),
            Ok(Choice::Run(0, 2))
        );
    }

    #[test]
    fn the_poller_is_due_by_time_or_decisions_while_a_task_waits_on_it() {
        let due = |waits, decisions, now| {
            let m = Moment::of(now);
            (super::poll_due(waits, decisions, 5, &m), m.seen())
        };
        assert_eq!(due(false, 32, || 9_000_000), (false, None));
        // The slice of the task picked then starts at this instant.
        assert_eq!(due(true, 31, || 1_000_004), (false, Some(1_000_004)));
        assert_eq!(due(true, 1, || 1_000_005), (true, Some(1_000_005)));
        assert_eq!(due(true, 32, || 6), (true, Some(6)));
    }

    #[test]
    fn an_audit_leaves_to_another_worker_what_it_has_yet_to_judge() {
        let mut w = Fake::new(&[Sleep(9), Join(2), Ready]);
        let (mut b, n) = w.ordered(Order::Oldest);
        let theirs = Box::into_raw(Box::new(crate::wake::Lane::new()));
        b.join(theirs);
        let mut rng = SplitMix64::new(0);
        let run = Ok(Choice::Run(0, 1));
        assert_eq!(decide_at(&mut w, &mut b, 0, &mut rng), run);
        // Another worker wakes the joiner, and has not looked at it yet.
        w.states[2] = Done;
        b.act_on(theirs);
        b.park(n[1], false);
        b.act_on(core::ptr::null_mut());
        b.take(0);
        let idle = Ok(Choice::Idle(Some(9)));
        assert_eq!(decide_at(&mut w, &mut b, 0, &mut rng), idle);
        b.act_on(theirs);
        assert_eq!(decide_at(&mut w, &mut b, 0, &mut rng), run);
        assert_eq!(b.ready_at(0), Some(n[1]));
    }

    /// Its worker let the lock go before its next decision.
    #[test]
    fn an_audit_counts_a_task_that_stepped_aside_on_another_worker() {
        let mut w = Fake::new(&[Ready, Ready]);
        let (mut b, n) = w.ordered(Order::Oldest);
        let theirs = Box::into_raw(Box::new(crate::wake::Lane::new()));
        b.join(theirs);
        b.take(0);
        b.act_on(theirs);
        b.step_aside(n[0]);
        b.act_on(core::ptr::null_mut());
        let mut rng = SplitMix64::new(0);
        let run = Ok(Choice::Run(0, 1));
        assert_eq!(decide_at(&mut w, &mut b, 0, &mut rng), run);
        b.take(0);
        w.states[1] = Running;
        b.act_on(theirs);
        assert_eq!(decide_at(&mut w, &mut b, 0, &mut rng), run);
        assert_eq!(b.ready_at(0), Some(n[0]));
    }

    #[test]
    fn an_audit_leaves_to_another_worker_those_it_cancelled() {
        let mut w = Fake::new(&[Sleep(9), Ready]);
        let (mut b, n) = w.ordered(Order::Oldest);
        let theirs = Box::into_raw(Box::new(crate::wake::Lane::new()));
        b.join(theirs);
        let mut rng = SplitMix64::new(0);
        let run = Ok(Choice::Run(0, 1));
        assert_eq!(decide_at(&mut w, &mut b, 0, &mut rng), run);
        b.take(0);
        w.states[1] = Running;
        w.cancelled[0] = true;
        b.act_on(theirs);
        b.rescan();
        b.act_on(core::ptr::null_mut());
        let idle = Ok(Choice::Idle(Some(9)));
        assert_eq!(decide_at(&mut w, &mut b, 0, &mut rng), idle);
        b.act_on(theirs);
        assert_eq!(decide_at(&mut w, &mut b, 0, &mut rng), run);
        assert_eq!(b.ready_at(0), Some(n[0]));
    }

    #[test]
    fn an_audit_finds_what_no_event_told_the_lists() {
        let mut rng = SplitMix64::new(0);
        let after = |change: &dyn Fn(&mut Fake), rng: &mut SplitMix64| {
            let mut w = Fake::new(&[Join(1), Sleep(9), Sleep(20), Sleep(30)]);
            let (mut b, _) = w.board();
            assert_eq!(decide_at(&mut w, &mut b, 0, rng), Ok(Choice::Idle(Some(9))));
            change(&mut w);
            let r = decide_at(&mut w, &mut b, 0, rng);
            r.map_err(|e| String::from_utf8(e.to_vec()).unwrap())
        };
        assert_eq!(after(&|_| {}, &mut rng), Ok(Choice::Idle(Some(9))));
        let mut wrong = |change: &dyn Fn(&mut Fake)| after(change, &mut rng).unwrap_err();
        assert_eq!(
            wrong(&|w| w.cancelled[2] = true),
            "a task that can go on was not woken"
        );
        assert_eq!(
            wrong(&|w| w.cancelled[0] = true),
            "a cancelled join did not cancel its task"
        );
        assert_eq!(
            wrong(&|w| w.states[2] = Ready),
            "the ready set does not hold the ready tasks"
        );
        assert_eq!(
            wrong(&|w| w.states[1] = Sleep(5)),
            "the next instant to wake at is wrong"
        );
    }

    use State::{AnyDone, Done, GroupEnd, Join, Ready, Running, Sleep};

    #[test]
    fn deadlock_lines_name_the_task_and_what_it_waits_for() {
        let line = |id: u64, state: State<usize, usize>| {
            let mut out = Vec::new();
            let mut put = |b: &[u8]| out.extend_from_slice(b);
            write_who(id, b"src/main.agl:4:5", &mut put);
            put(b" waits at src/main.agl:9:1 ");
            write_state(state, 7, b"src/main.agl:2:3", &mut put);
            String::from_utf8(out).unwrap()
        };
        assert_eq!(
            line(3, State::GroupEnd(0)),
            "task 3 (spawned at src/main.agl:4:5) waits at src/main.agl:9:1 \
             for the tasks of the group opened at src/main.agl:2:3"
        );
        assert_eq!(
            line(0, State::Join(1)),
            "`main` waits at src/main.agl:9:1 for task 7 to end"
        );
        // A channel wait's text comes from the task's record.
        assert_eq!(line(0, State::Chan), "`main` waits at src/main.agl:9:1 ");
    }

    #[test]
    fn a_channel_waiter_wakes_when_its_channel_or_scope_lets_it() {
        let mut w = Fake::new(&[State::Ready, State::Chan]);
        let mut rng = SplitMix64::new(0);
        assert_eq!(decide(&mut w, 0, &mut rng), Next::Run(0, 1));
        w.states[0] = State::Chan;
        assert_eq!(decide(&mut w, 0, &mut rng), Next::Stuck);
        w.cancelled[1] = true;
        assert_eq!(decide(&mut w, 0, &mut rng), Next::Run(1, 1));
    }

    #[test]
    fn a_par_map_waits_for_its_helpers_and_for_no_cancellation() {
        let mut w = Fake::new(&[State::Par, Ready]);
        w.cancelled[0] = true;
        let mut rng = SplitMix64::new(1);
        assert_eq!(decide(&mut w, 0, &mut rng), Next::Run(1, 1));
        assert_eq!(w.states[0], State::Par);
        w.states[1] = State::Done;
        w.helped[0] = true;
        assert_eq!(decide(&mut w, 0, &mut rng), Next::Run(0, 1));
    }

    #[test]
    fn a_cancelled_join_cancels_its_task_in_the_same_step_and_keeps_waiting() {
        // Task 0 joins task 2 through a cancelled scope; task 2 sleeps
        // long after now, and task 1 joins it through a live one.
        let mut w = Fake::new(&[Join(2), Join(2), Sleep(1_000)]);
        w.cancelled[0] = true;
        let mut rng = SplitMix64::new(1);
        assert_eq!(decide(&mut w, 0, &mut rng), Next::Run(2, 1));
        assert_eq!(w.states, vec![Join(2), Join(2), Ready]);
        assert_eq!(rng.next(), SplitMix64::new(1).next(), "no draw");
    }

    #[test]
    fn one_ready_task_runs_with_no_draw() {
        let mut w = Fake::new(&[Sleep(100), Ready, Done, Running]);
        let mut rng = SplitMix64::new(0);
        assert_eq!(decide(&mut w, 0, &mut rng), Next::Run(1, 1));
        assert_eq!(rng.next(), SplitMix64::new(0).next());
    }

    #[test]
    fn two_or_more_ready_draw_once_among_them_in_id_order() {
        let mut w = Fake::new(&[Ready, Sleep(50), Ready, Join(1), Ready]);
        let mut rng = SplitMix64::new(0);
        let mut want = SplitMix64::new(0);
        let at = want.index(3);
        assert_eq!(decide(&mut w, 0, &mut rng), Next::Run([0, 2, 4][at], 3));
        assert_eq!(rng.next(), want.next());
    }

    #[test]
    fn the_oldest_ready_runs_first_with_no_draw() {
        // Tasks 3 and 1 sleep to one instant and task 2 past it.
        let mut w = Fake::new(&[Ready, Sleep(10), Sleep(20), Sleep(10), Ready]);
        let (mut b, _) = w.ordered(Order::Oldest);
        let mut rng = SplitMix64::new(0);
        let mut ran = Vec::new();
        for now in [0, 10, 10, 10, 20] {
            let Ok(Choice::Run(0, _)) = decide_at(&mut w, &mut b, now, &mut rng) else {
                panic!("the first is picked");
            };
            let n = b.ready_at(0).unwrap();
            b.take(0);
            // It parks for good.
            w.states[at(n)] = Join(at(n));
            b.park(n, false);
            ran.push(at(n));
        }
        assert_eq!(ran, [0, 4, 1, 3, 2]);
        assert_eq!(rng.next(), SplitMix64::new(0).next(), "no draw");
    }

    #[test]
    fn a_task_that_gives_up_its_turn_goes_behind_those_it_woke() {
        // Task 0 runs, and its event lets task 1, a sleeper, go on.
        let mut w = Fake::new(&[Running, Sleep(10)]);
        let (mut b, n) = w.ordered(Order::Oldest);
        let mut rng = SplitMix64::new(0);
        for (now, first) in [(0, 0), (10, 1)] {
            w.states[0] = Ready;
            b.step_aside(n[0]);
            let ready = if first == 0 { 1 } else { 2 };
            assert_eq!(
                decide_at(&mut w, &mut b, now, &mut rng),
                Ok(Choice::Run(0, ready))
            );
            assert_eq!(b.ready_at(0).map(at), Some(first));
            b.take(0);
        }
        assert_eq!(b.ready_ids().collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn tasks_a_cancellation_wakes_go_by_id_behind_those_already_woken() {
        let mut w = Fake::new(&[Running, State::Chan, State::Chan, Sleep(10), State::Chan]);
        let (mut b, _) = w.ordered(Order::Oldest);
        let mut rng = SplitMix64::new(0);
        assert_eq!(
            decide_at(&mut w, &mut b, 0, &mut rng),
            Ok(Choice::Idle(Some(10)))
        );
        // Their scope is cancelled as task 3's instant comes.
        for t in [4, 1, 2] {
            w.cancelled[t] = true;
        }
        b.rescan();
        assert_eq!(
            decide_at(&mut w, &mut b, 10, &mut rng),
            Ok(Choice::Run(0, 4))
        );
        assert_eq!(b.ready_ids().collect::<Vec<_>>(), [3, 1, 2, 4]);
    }

    /// A counter of 24 ticks each microsecond, as this Mac's.
    fn read(clock: i64) -> Reading {
        Reading {
            clock,
            tick: 1_000_000 + clock.unsigned_abs() * 24 / 1000,
        }
    }

    const SHARE: u64 = Turn::SHARE * 24 / 1000;

    #[test]
    fn a_turn_keeps_32_calls_until_a_decision_starts_the_next() {
        let mut t = Turn::new(read(0));
        for start in [Some(5), Some(9), None] {
            t.start(start);
            assert_eq!((0..40).filter(|_| t.keep(None)).count(), 32);
            assert!(!t.keep(None));
        }
    }

    #[test]
    fn a_turn_ends_after_1_ms_once_something_waits() {
        let mut t = Turn::new(read(7));
        assert!(t.keep(Some(read(7 + 999_999))));
        assert!(!t.keep(Some(read(7 + 1_000_000))));
        assert!(t.keep(None), "nothing for a decision to end");
        assert!(t.is_over(read(7 + 1_000_000)));
        t.start_at(Some(7 + 1_000_000), read(7 + 1_000_000).tick);
        assert!(t.keep(Some(read(7 + 1_000_000))));
        assert!(!t.is_over(read(7 + 1_999_999)));
    }

    /// Has a loop ask in `t`, with `passes` nanoseconds from one ask to the
    /// next, until the turn is over: how many asks read the clock, when the last
    /// did, and how long the pass before it took.
    fn loop_in(t: &mut Turn, at: i64, passes: impl Iterator<Item = i64>) -> (u32, i64, i64) {
        let (mut reads, mut at) = (0, at);
        for pass in passes {
            at += pass;
            if !t.lets_by(read(at).tick, SHARE) {
                reads += 1;
                if t.is_over(read(at)) {
                    return (reads, at, pass);
                }
            }
        }
        panic!("the turn never ended");
    }

    #[test]
    fn a_fast_loop_reads_the_clock_16_times_a_slice() {
        for pass in [50, 100, 3_000] {
            let mut t = Turn::new(read(0));
            let (reads, over, _) = loop_in(&mut t, 0, core::iter::repeat(pass));
            assert!((15..=17).contains(&reads), "{pass}: {reads}");
            assert!(over < 1_062_500 + 2 * pass, "{pass}: {over}");
        }
    }

    #[test]
    fn a_loop_of_slow_passes_reads_the_clock_at_each_ask() {
        for pass in [63_000, 200_000, 5_000_000] {
            let mut t = Turn::new(read(0));
            let (reads, over, _) = loop_in(&mut t, 0, core::iter::repeat(pass));
            assert_eq!(i64::from(reads), over / pass);
            assert!(over < 1_000_000 + pass, "{over}");
        }
    }

    #[test]
    fn a_loop_that_turns_slow_ends_its_turn_at_the_first_ask_after() {
        for fast in [0, 1, 7, 100, 1_000, 9_999] {
            let mut t = Turn::new(read(0));
            let passes = core::iter::repeat_n(100, fast).chain(core::iter::repeat(23_000_000));
            let (_, over, last) = loop_in(&mut t, 0, passes);
            assert_eq!(last, 23_000_000, "{fast}");
            assert!(over < 1_062_500 + last, "{fast}: {over}");
        }
    }

    #[test]
    fn a_counter_that_jumps_has_the_clock_read() {
        let mut t = Turn::new(read(0));
        assert!(!t.is_over(read(500_000)));
        let seen = read(500_000).tick;
        assert!(t.lets_by(seen, SHARE) && t.lets_by(seen + SHARE - 1, SHARE));
        for tick in [seen + SHARE, seen + (1 << 60), seen - 1, 0] {
            assert!(!t.lets_by(tick, SHARE), "{tick}");
        }
        assert!(
            !t.lets_by(seen, 0),
            "with no slice, as the sanitizer has it"
        );
    }

    #[test]
    fn a_turn_whose_decision_read_no_clock_began_at_that_decision() {
        let mut t = Turn::new(read(3_000));
        // Two decisions that read none; the second is what counts.
        for at in [2_000_000, 7_000_000] {
            t.start_at(None, read(at).tick);
        }
        assert!((1_999_000..=2_001_000).contains(&t.length(read(9_000_000))));
        assert!(!t.lets_by(read(7_000_010).tick, SHARE));
        assert!(!t.is_over(read(7_999_000)));
        assert!(t.lets_by(read(7_999_010).tick, SHARE));
        assert!(t.is_over(read(8_000_100)));
        // The first ask reads the clock, however lately the turn before did.
        t.start_at(None, read(8_000_200).tick);
        assert!(!t.lets_by(read(8_000_300).tick, SHARE));
        // A strip that takes longer than the slice ends at its first ask.
        t.start_at(None, read(9_000_000).tick);
        assert!(t.is_over(read(32_000_000)));
        // So does a call that may keep its turn.
        t.start_at(None, read(40_000_000).tick);
        assert!(!t.keep(Some(read(41_000_100))));
    }

    #[test]
    fn a_turn_began_at_its_earliest_where_the_counter_does_not_say() {
        let mut t = Turn::new(read(1_000_000));
        let seen = t.seen.tick;
        for (began, tick) in [(seen - 1, seen + 9), (seen + 9, seen + 8), (seen, seen)] {
            t = Turn::new(read(1_000_000));
            t.start_at(None, began);
            let clock = 1_900_000;
            assert!(!t.is_over(Reading { clock, tick }));
            assert_eq!(t.length(Reading { clock, tick }), 900_000);
        }
    }

    #[test]
    fn a_clock_that_stands_still_or_goes_back_starts_the_slice_again() {
        let mut t = Turn::new(read(5_000_000));
        assert!(!t.is_over(read(5_000_000)));
        assert!(!t.is_over(read(1_000_000)));
        assert!(!t.is_over(read(1_999_999)));
        assert!(t.is_over(read(2_000_000)));
    }

    #[test]
    fn loops_ask_for_the_time_while_another_task_lives() {
        let mut b = Board::new(Order::Oldest);
        let mut nodes: Vec<_> = (0..3).map(|id| Box::new(Node::new(id))).collect();
        let nodes: Vec<*mut Node> = nodes.iter_mut().map(|n| &raw mut **n).collect();
        b.add(nodes[0]);
        assert!(!asks(&b, false), "one task");
        b.add(nodes[1]);
        b.add(nodes[2]);
        assert!(asks(&b, false));
        assert!(!asks(&b, true), "simulated");
        b.end(nodes[1]);
        assert!(asks(&b, false));
        b.end(nodes[2]);
        assert!(!asks(&b, false), "one is left");
    }

    #[test]
    fn a_with_body_and_a_constant_hold_a_yield_off_until_both_end() {
        let _g = crate::count::serial();
        let v = 5i64;
        let c = crate::chan::agl_rt_locked((&raw const v).cast(), 8, None);
        let mut out = 0i64;
        let out = (&raw mut out).cast::<u8>();
        crate::chan::take(c, false, out);
        assert!(!held(), "a cancelled `with` opens nothing");
        crate::chan::take(c, true, out);
        let seed = crate::table::seed_const();
        assert!(held());
        crate::table::seed_back(seed);
        assert!(held(), "the `with` goes on");
        crate::chan::agl_rt_with_put(c, out);
        assert!(!held());
        crate::count::agl_rt_release(c.cast(), Some(crate::chan::agl_rt_cell_drop));
    }

    #[test]
    fn a_sleeper_becomes_ready_at_its_time() {
        let mut w = Fake::new(&[Sleep(10), Sleep(20)]);
        let mut rng = SplitMix64::new(0);
        assert_eq!(decide(&mut w, 9, &mut rng), Next::Wait(10));
        assert_eq!(w.states, [Sleep(10), Sleep(20)]);
        assert_eq!(decide(&mut w, 10, &mut rng), Next::Run(0, 1));
        assert_eq!(w.states, [Ready, Sleep(20)]);
    }

    #[test]
    fn a_sleeper_in_a_cancelled_scope_is_ready_before_its_time() {
        let mut w = Fake::new(&[Sleep(100), Sleep(50)]);
        w.cancelled[0] = true;
        assert_eq!(decide(&mut w, 0, &mut SplitMix64::new(0)), Next::Run(0, 1));
        assert_eq!(w.states[1], Sleep(50));
    }

    #[test]
    fn a_joiner_and_a_group_end_wait_for_their_tasks() {
        // Task 0 ends group 1, whose tasks are 1 and 2; 1 joins 2.
        let mut w = Fake::new(&[GroupEnd(1), Join(2), Sleep(5)]);
        w.groups = vec![0, 1, 1];
        let mut rng = SplitMix64::new(0);
        assert_eq!(decide(&mut w, 0, &mut rng), Next::Wait(5));
        assert_eq!(decide(&mut w, 5, &mut rng), Next::Run(2, 1));
        w.states[2] = Done;
        assert_eq!(decide(&mut w, 5, &mut rng), Next::Run(1, 1));
        assert_eq!(w.states[0], GroupEnd(1));
        w.states[1] = Done;
        assert_eq!(decide(&mut w, 5, &mut rng), Next::Run(0, 1));
    }

    #[test]
    fn an_each_wait_goes_on_once_another_of_its_tasks_ends() {
        // Task 0 waits in `each` over group 1, tasks 1 to 3, one ended.
        let mut w = Fake::new(&[AnyDone(1, 1), Done, Sleep(5), Running]);
        w.groups = vec![0, 1, 1, 1];
        w.cancelled[0] = true;
        let mut rng = SplitMix64::new(0);
        assert_eq!(
            decide(&mut w, 0, &mut rng),
            Next::Wait(5),
            "cancellation does not wake it"
        );
        w.states[3] = Done;
        assert_eq!(decide(&mut w, 0, &mut rng), Next::Run(0, 1));
    }

    #[test]
    fn with_none_ready_or_sleeping_every_task_waits_for_another() {
        let mut w = Fake::new(&[Join(1), Join(0), Sleep(3)]);
        assert_eq!(decide(&mut w, 3, &mut SplitMix64::new(0)), Next::Run(2, 1));
        w.states[2] = Done;
        assert_eq!(decide(&mut w, 3, &mut SplitMix64::new(0)), Next::Stuck);
    }

    #[test]
    fn a_sleep_past_instant_s_range_traps_unless_cancelled() {
        assert_eq!(wake_at(5, 10, false), Ok(15));
        assert_eq!(wake_at(5, -3, false), Ok(5));
        assert_eq!(wake_at(i64::MAX - 1, 10, false), Err(2));
        // Cancelled, it waits for nothing: its first check gives
        // `Err(Cancelled)`.
        let wake = wake_at(i64::MAX - 1, 10, true);
        assert_eq!(wake, Ok(i64::MAX));
        assert_eq!(sleep_check(true, 0, i64::MAX), Some(1));
    }

    #[test]
    fn a_woken_sleep_checks_cancellation_before_the_clock() {
        assert_eq!(sleep_check(true, 10, 5), Some(1));
        assert_eq!(sleep_check(false, 5, 5), Some(0));
        assert_eq!(sleep_check(false, 4, 5), None);
    }

    #[test]
    fn a_heap_limit_reads_as_agl_run_shows_it() {
        let mut out = [0u8; 64];
        assert_eq!(
            heap_passed(512 << 20, &mut out),
            b"the heap passed its limit of 512 MiB"
        );
        assert_eq!(
            heap_passed(20_480, &mut out),
            b"the heap passed its limit of 20480 bytes"
        );
    }

    #[test]
    fn a_task_starts_while_its_charge_and_one_more_fit() {
        // 4 MiB holds 204 charges: 203 tasks start, each leaving one free.
        assert!(admits(203, 4 << 20));
        assert!(!admits(204, 4 << 20));
    }
}
