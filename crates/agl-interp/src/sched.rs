//! The seeded scheduler of the simulated world (DOC-SPEC 11, "Scheduling";
//! 12; design note 045).
//!
//! A task is a host thread with a stack of its own, because the evaluator
//! recurses on the host stack. Exactly one thread runs at a time: the one
//! holding the baton, which carries the world. Every scheduling decision
//! is made by that thread with the world in hand, so the schedule is a
//! function of the program and the seed alone.
//!
//! The tasks, groups, channels and cells live in the world
//! ([`Sched`]), as plain data. A task gives up the baton only in
//! [`Interp::switch`], at a switch point, and a task is never dropped while
//! suspended: to end one, the holder hands it the baton with
//! [`Woke::Killed`], and its stack unwinds through ordinary code.

use crate::eval::{ConstState, Eval, Failure, Flow, Interp, Report, Stop, fail, internal, quiet};
use crate::limits::{Budget, Meter};
use crate::natives::Native;
use crate::slots::Slots;
use crate::value::{Cap, CapKind, Value};
use crate::world::{Draw as _, SplitMix64, World, WorldRef};
use agl_ir::{Loc, Program};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};

/// The host stack of a spawned task. The test's own task runs on the
/// caller's thread.
pub(crate) const TASK_STACK: usize = 256 << 20;

/// The host stack a spawned task holds before it is charged by depth: the
/// floor its fixed charge covers (decision TK-13a).
pub(crate) const STACK_FLOOR: usize = 16 << 10;

/// What each live spawned task is charged against the heap limit: a 4 KiB
/// allowance for its record and its stack floor (decision TK-13a).
pub(crate) const TASK_CHARGE: usize = (4 << 10) + STACK_FLOOR;

/// One side of a channel. A handle value holds an `Arc` of it, so the
/// number of live handles is its strong count (IMP-20).
#[derive(Debug)]
pub(crate) struct End {
    pub(crate) chan: u32,
}

/// The handle of a `task.Locked` cell, by its id: a value holds an `Arc`
/// of it, as of an [`End`].
#[derive(Debug)]
pub(crate) struct CellId(pub(crate) u32);

/// The handle of a task, by its id: a value holds an `Arc` of it, as of
/// an [`End`].
#[derive(Debug)]
pub(crate) struct TaskId(pub(crate) u32);

/// The fewest records [`World::make_room`] sweeps at.
const ROOM: usize = 64;

/// How many [`End`]s, [`CellId`]s and [`TaskId`]s have been dropped in the
/// process: a hint, so [`World::sweep`] looks for what no handle reaches
/// only after one may have died. Runs elsewhere only make it look in vain.
pub(crate) static HANDLE_DROPS: AtomicUsize = AtomicUsize::new(0);

impl Drop for End {
    fn drop(&mut self) {
        HANDLE_DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for CellId {
    fn drop(&mut self) {
        HANDLE_DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for TaskId {
    fn drop(&mut self) {
        HANDLE_DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

/// What a blocked task waits for.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Wait {
    /// The clock to reach this instant.
    Sleep(i128),
    /// The task to end.
    Join(u32),
    /// Every task of the group to end.
    GroupEnd(u32),
    /// More of the group's tasks to have ended than this count (`each`).
    AnyDone(u32, usize),
    Recv(u32),
    Send(u32),
    /// Any of the operations in [`TaskRec::select`] to be able to go on.
    Select,
    /// A network operation on an internal channel (design 048).
    Net(u32, NetWait),
    /// Host I/O under the real `Io` (design 844).
    Host(HostWait),
}

/// What a [`Wait::Host`] waits for: a descriptor's readiness, or a job on
/// a helper thread to finish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HostWait {
    Fd(crate::host::poll::Watch),
    Job(crate::host::poll::JobId),
    /// A socket's level watch, in one direction (design 848).
    Sock(crate::host::poll::Watch, crate::host::poll::Dir),
}

/// What a [`Wait::Net`] waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NetWait {
    /// A connection or a request in a listener's backlog.
    Accept,
    /// Bytes, the end, or the writer gone, on a pipe.
    Read,
    /// An `http.serve` handler's response, or its loss.
    Reply,
}

/// One live arm of a `select` a task waits in: its channel, whether it
/// sends, and the scope of its capability.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SelWait {
    pub(crate) chan: u32,
    pub(crate) send: bool,
    pub(crate) scope: u32,
}

#[derive(Debug)]
pub(crate) enum TState {
    Ready,
    Running,
    Blocked(Wait),
    Done(Ended),
}

/// How a task's function ended.
#[derive(Debug)]
pub(crate) enum Ended {
    Value(Value),
    Failed(Failure),
    /// Its value or failure was taken by `join` or `each`.
    Taken,
}

#[derive(Debug)]
pub(crate) struct TaskRec {
    pub(crate) scope: u32,
    /// The scope whose cancellation the call it is blocked in checks.
    pub(crate) waits_in: u32,
    pub(crate) group: Option<u32>,
    pub(crate) state: TState,
    /// Where it is blocked, or where it was spawned.
    pub(crate) at: Loc,
    pub(crate) spawned: Option<Loc>,
    /// The task that killed it, which gets the baton back when it ends.
    pub(crate) return_to: Option<u32>,
    /// Cancelled, after which nothing can take its value: the group's end
    /// need not cancel it (rule 4).
    pub(crate) settled: bool,
    /// No handle names it: started with none (a reader of `Group.lines` or
    /// `chunks`, what a serve loop starts), or its last one went. False
    /// for a task of `each`, which the call holds.
    pub(crate) detached: bool,
    /// The handle `Group.spawn` gave, while a value holds it.
    pub(crate) handle: Option<Weak<TaskId>>,
    /// The arms of the `select` it waits in, in written order.
    pub(crate) select: Vec<SelWait>,
}

#[derive(Debug)]
pub(crate) struct GroupRec {
    pub(crate) scope: u32,
    /// Its tasks, in id order, but those [`World::forget_task`] let go of.
    pub(crate) tasks: Vec<u32>,
    /// The first failure of a task (DOC-SPEC 9; decision TK-7).
    pub(crate) failure: Option<Failure>,
    pub(crate) opened: Loc,
    /// What counts its tasks' steps: the meter it was opened under, which
    /// it does not outlive.
    pub(crate) meter: Arc<Meter>,
}

#[derive(Debug)]
pub(crate) struct Chan {
    pub(crate) cap: usize,
    pub(crate) buf: VecDeque<Value>,
    /// A pipe's running count of the bytes its chunks in `buf` hold, kept
    /// by [`Chan::push_bytes`] and [`Chan::pop_bytes`] so a write need not
    /// sum them (NS-3, #223). Other channels leave it 0.
    pub(crate) bytes: usize,
    pub(crate) closed: bool,
    pub(crate) senders: Weak<End>,
    pub(crate) receivers: Weak<End>,
    /// `Clock.after`'s pending timer: it counts as a live sender until it
    /// fires (decision TK-11).
    pub(crate) timer: Option<i128>,
}

impl Chan {
    /// Queues a chunk of a pipe.
    pub(crate) fn push_bytes(&mut self, chunk: Vec<u8>) {
        self.bytes = self.bytes.saturating_add(chunk.len());
        self.buf
            .push_back(Value::Bytes(crate::value::Text::new(chunk)));
    }

    /// Takes the next chunk of a pipe.
    pub(crate) fn pop_bytes(&mut self) -> Option<Value> {
        let m = self.buf.pop_front()?;
        if let Value::Bytes(b) = &m {
            self.bytes = self.bytes.saturating_sub(b.bytes().len());
        }
        Some(m)
    }

    pub(crate) fn no_sender(&self) -> bool {
        self.senders.strong_count() == 0 && self.timer.is_none()
    }

    /// Whether a `recv` can complete now.
    pub(crate) fn recv_ready(&self) -> bool {
        !self.buf.is_empty() || self.closed || self.no_sender()
    }

    /// Whether a `send` can complete now.
    pub(crate) fn send_ready(&self) -> bool {
        self.buf.len() < self.cap || self.closed || self.receivers.strong_count() == 0
    }

    /// Whether a `send` (`send`) or a `recv` can complete now.
    pub(crate) fn ready(&self, send: bool) -> bool {
        if send {
            self.send_ready()
        } else {
            self.recv_ready()
        }
    }

    /// Whether a `send` gives `Err(Closed)`.
    pub(crate) fn send_closed(&self) -> bool {
        self.closed || self.receivers.strong_count() == 0
    }
}

#[derive(Debug)]
pub(crate) struct CellRec {
    pub(crate) handle: Weak<CellId>,
    pub(crate) value: Value,
}

/// The scheduler's part of the world.
#[derive(Debug)]
pub(crate) struct Sched {
    pub(crate) tasks: Slots<TaskRec>,
    pub(crate) groups: Slots<GroupRec>,
    /// Those a handle, or a side of a connection, reaches, and the ones
    /// [`World::sweep`] has yet to let go of.
    pub(crate) chans: Slots<Chan>,
    pub(crate) cells: Slots<CellRec>,
    /// [`HANDLE_DROPS`] when the sweep last looked.
    drops_seen: usize,
    /// How many channels, cells and resources there are before a new one
    /// first sweeps ([`World::make_room`]).
    room: usize,
    /// The tasks not yet ended, in id order: what a decision scans.
    pub(crate) live: Vec<u32>,
    /// The channels with an `after` timer pending, in the order made.
    pub(crate) timers: Vec<u32>,
    /// The ready tasks of the last decision, kept to reuse the buffer.
    ready: Vec<u32>,
    /// The host stack each live spawned task has touched past the floor,
    /// summed (TK-13, TK-13a).
    pub(crate) stacks: usize,
    /// Evaluation steps the test's far runs have taken, out of the share of
    /// its budget they have together (design 1091, GI-8).
    pub(crate) far_steps: u64,
    /// Seeded like `Rand`, a stream of its own (decision TK-2).
    rng: SplitMix64,
    /// One JSON record per draw of `rng` under a simulated `main`, in
    /// order (design 715, "The trace").
    pub(crate) trace: Vec<String>,
}

impl Sched {
    pub(crate) fn new(seed: u64) -> Self {
        Sched {
            tasks: Slots::new(),
            groups: Slots::new(),
            chans: Slots::new(),
            cells: Slots::new(),
            drops_seen: 0,
            room: ROOM,
            live: Vec::new(),
            timers: Vec::new(),
            ready: Vec::new(),
            stacks: 0,
            far_steps: 0,
            rng: SplitMix64::new(seed),
            trace: Vec::new(),
        }
    }

    /// Whether a channel's or a cell's handle may have been dropped since
    /// the last call that said so.
    pub(crate) fn handle_dropped(&mut self) -> bool {
        let now = HANDLE_DROPS.load(Ordering::Relaxed);
        std::mem::replace(&mut self.drops_seen, now) != now
    }

    /// Frees each channel and cell no handle reaches, with what it holds,
    /// and what is queued in a channel with no `Receiver` left (MS-12), as
    /// a built program does at the last handle's drop. Whether there was
    /// any: what it held may have reached another.
    pub(crate) fn free_unheld(&mut self) -> bool {
        let mut untaken = VecDeque::new();
        for c in self.chans.values_mut() {
            if c.receivers.strong_count() == 0 {
                untaken.append(&mut c.buf);
                c.bytes = 0;
            }
        }
        let chans = self
            .chans
            .take_where(|c| c.senders.strong_count() + c.receivers.strong_count() == 0);
        let cells = self.cells.take_where(|c| c.handle.strong_count() == 0);
        !untaken.is_empty() || !chans.is_empty() || !cells.is_empty()
    }

    pub(crate) fn task(&mut self, id: u32) -> Eval<&mut TaskRec> {
        match self.tasks.get_mut(id as usize) {
            Some(t) => Ok(t),
            None => internal("an unknown task"),
        }
    }

    pub(crate) fn group(&mut self, id: u32) -> Eval<&mut GroupRec> {
        match self.groups.get_mut(id as usize) {
            Some(g) => Ok(g),
            None => internal("an unknown group"),
        }
    }

    pub(crate) fn chan(&mut self, id: u32) -> Eval<&mut Chan> {
        match self.chans.get_mut(id as usize) {
            Some(c) => Ok(c),
            None => internal("an unknown channel"),
        }
    }

    /// What the live spawned tasks hold against the heap limit: each one's
    /// fixed charge and its stack past the floor (decision TK-13a). The
    /// test's own task, id 0, is not charged.
    pub(crate) fn charged(&self) -> usize {
        let main = usize::from(self.live.first() == Some(&0));
        let spawned = self.live.len().saturating_sub(main);
        spawned
            .saturating_mul(TASK_CHARGE)
            .saturating_add(self.stacks)
    }

    /// Records how task `id` ended; it leaves the live set.
    pub(crate) fn end(&mut self, id: u32, ended: Ended) -> Eval<()> {
        self.task(id)?.state = TState::Done(ended);
        if let Ok(at) = self.live.binary_search(&id) {
            self.live.remove(at);
        }
        Ok(())
    }

    /// One draw of the scheduler's stream among `n` choices (decisions
    /// TK-2 and TK-16): none when `n` is below 2.
    pub(crate) fn draw(&mut self, n: usize) -> Eval<usize> {
        if n < 2 {
            return Ok(0);
        }
        match self.rng.index(n) {
            Some(i) => Ok(i),
            None => internal("the scheduler's generator gave no draw"),
        }
    }

    /// The trace file of `records` (design 715, "The trace"): `[]` and a
    /// newline when there are none, else one record a line between `[`
    /// and `]`, joined by commas.
    pub(crate) fn trace_file(records: &[String]) -> String {
        if records.is_empty() {
            return "[]\n".into();
        }
        format!("[\n{}\n]\n", records.join(",\n"))
    }

    /// Whether task `id` ended; one whose record went did.
    pub(crate) fn done(&self, id: u32) -> bool {
        self.tasks
            .get(id as usize)
            .is_none_or(|t| matches!(t.state, TState::Done(_)))
    }

    /// Whether ended task `id`'s record can go before its group ends
    /// (design 926, Part E): it was cancelled or no handle names it, so
    /// nothing can take what it left. The group keeps its own copy of the
    /// first failure (TK-7).
    fn done_with(&self, id: u32) -> bool {
        self.tasks
            .get(id as usize)
            .is_some_and(|t| (t.detached || t.settled) && matches!(t.state, TState::Done(_)))
    }

    fn ended_in(&self, group: u32) -> usize {
        self.groups
            .get(group as usize)
            .map_or(0, |g| g.tasks.iter().filter(|t| self.done(**t)).count())
    }

    fn all_ended(&self, group: u32) -> bool {
        self.groups
            .get(group as usize)
            .is_none_or(|g| g.tasks.iter().all(|t| self.done(*t)))
    }
}

/// How a task got the baton back.
#[derive(Debug)]
pub(crate) enum Woke {
    Go,
    Killed,
    Deadlock(Vec<String>),
    /// A spawned task stopped for a reason other than a trap: the test
    /// ends with it (decision TK-8).
    Stop(Failure),
}

/// What passes between tasks with the baton.
pub(crate) struct Shared {
    world: World,
    reports: Vec<Report>,
    consts: Vec<ConstState>,
}

struct Hand {
    running: u32,
    shared: Option<Shared>,
    woke: Option<Woke>,
}

/// Task 0 waits for its turn on [`Baton::turn`]; each spawned task waits
/// on a condition variable of its own in [`Turns`].
pub(crate) struct Baton {
    hand: Mutex<Hand>,
    turn: Condvar,
}

type Held<'b> = std::sync::MutexGuard<'b, Hand>;

/// The spawned tasks' side of the baton, made at a test's first spawn so
/// a test that spawns nothing holds no more heap.
pub(crate) struct Turns {
    /// The last spawned task whose thread came to wait for its first
    /// turn, written under the baton's lock. Its spawner waits for it, so
    /// the allocations a thread makes as it starts are all made before
    /// the spawner checks the heap again: how many tasks start depends
    /// only on the program and the limit (decision TK-13a).
    parked: AtomicU32,
    /// The condition variable each spawned task waits on, by id: a
    /// hand-off wakes only its receiver, so thousands of waiting threads
    /// do not all wake at every switch. Locked only under the baton's
    /// lock, or alone.
    by_id: Mutex<BTreeMap<u32, Arc<Condvar>>>,
}

impl Turns {
    /// The condition variable task `id` waits on.
    fn of(&self, id: u32) -> Eval<Option<Arc<Condvar>>> {
        match self.by_id.lock() {
            Ok(v) => Ok(v.get(&id).cloned()),
            Err(_) => internal("the scheduler's baton broke"),
        }
    }

    /// Frees task `id`'s condition variable: it ended, and never waits
    /// again.
    fn forget(&self, id: u32) -> Eval<()> {
        let Ok(mut v) = self.by_id.lock() else {
            return internal("the scheduler's baton broke");
        };
        v.remove(&id);
        Ok(())
    }

    /// Gives task `id`, about to start, a condition variable of its own.
    fn enrol(&self, id: u32) -> Eval<()> {
        let Ok(mut v) = self.by_id.lock() else {
            return internal("the scheduler's baton broke");
        };
        v.insert(id, Arc::new(Condvar::new()));
        Ok(())
    }
}

impl Baton {
    pub(crate) fn new() -> Self {
        Baton {
            hand: Mutex::new(Hand {
                running: 0,
                shared: None,
                woke: None,
            }),
            turn: Condvar::new(),
        }
    }

    fn lock(&self) -> Eval<Held<'_>> {
        match self.hand.lock() {
            Ok(h) => Ok(h),
            Err(_) => internal("the scheduler's baton broke"),
        }
    }

    /// Wakes task `id`, holding the baton's lock.
    fn wake(&self, turns: Option<&Turns>, id: u32) -> Eval<()> {
        match turns {
            Some(t) if id != 0 => {
                if let Some(c) = t.of(id)? {
                    c.notify_one();
                }
            }
            _ => self.turn.notify_all(),
        }
        Ok(())
    }

    /// Waits, as task `id`, until `done` holds of the hand.
    fn wait_until<'b>(
        &'b self,
        turns: Option<&Turns>,
        id: u32,
        mut h: Held<'b>,
        done: impl Fn(&Hand) -> bool,
    ) -> Eval<Held<'b>> {
        let own = match turns {
            Some(t) if id != 0 => t.of(id)?,
            _ => None,
        };
        let turn = match &own {
            Some(c) => c.as_ref(),
            None if id == 0 => &self.turn,
            None => return internal("a task with no turn"),
        };
        while !done(&h) {
            h = match turn.wait(h) {
                Ok(h) => h,
                Err(_) => return internal("the scheduler's baton broke"),
            };
        }
        Ok(h)
    }
}

/// What starts a task's host thread: the thread scope of the running test
/// (#211). A trait object, so that [`Interp`] keeps one lifetime: the
/// scope's second lifetime is hidden behind it.
pub(crate) trait SpawnIn<'s>: Sync {
    /// Starts `start` on a thread of its own; whether the host started it.
    fn spawn_task(&'s self, prog: &'s Program, start: TaskStart<'s>) -> bool;
}

impl<'s, 'e> SpawnIn<'s> for std::thread::Scope<'s, 'e> {
    fn spawn_task(&'s self, prog: &'s Program, start: TaskStart<'s>) -> bool {
        std::thread::Builder::new()
            .stack_size(TASK_STACK)
            .spawn_scoped(self, move || task_main(prog, start))
            .is_ok()
    }
}

/// What a running task carries: its id, the baton, and the thread scope
/// that starts more tasks.
#[derive(Clone)]
pub(crate) struct TaskCtx<'s> {
    pub(crate) id: u32,
    pub(crate) baton: Arc<Baton>,
    pub(crate) threads: &'s dyn SpawnIn<'s>,
    /// The spawned tasks' turns, from the test's first spawn on.
    pub(crate) turns: Option<Arc<Turns>>,
}

/// Everything a new task's thread needs to begin.
pub(crate) struct TaskStart<'s> {
    pub(crate) ctx: TaskCtx<'s>,
    pub(crate) scope: u32,
    pub(crate) body: Value,
    /// The arguments after its `Io`: the item, for `each`.
    pub(crate) args: Vec<Value>,
    pub(crate) loc: Loc,
    pub(crate) budget: Budget,
    pub(crate) meter: Arc<Meter>,
    pub(crate) natives: Arc<[Option<Native>]>,
}

/// The next step of a scheduling decision.
enum Decision {
    Run(u32),
    Deadlock,
}

impl World {
    /// One scheduling decision (DOC-SPEC 11, "Scheduling"; IMP-16): wakes
    /// what can go on, moves the clock to the earliest timer while no task
    /// is ready, then picks among the ready tasks, with one draw when there
    /// are two or more (decision TK-2). Under the real `Io` the clock
    /// follows the host's, and moving it to a timer takes that long.
    /// While a task waits on the host, each round first looks at the
    /// poller, and the idle step waits on it, bounded by the next timer,
    /// instead of sleeping or reporting a deadlock (design 844).
    fn decide(&mut self) -> Decision {
        loop {
            self.sync();
            if self.host_waits() {
                self.wait_host(Some(self.now));
            }
            self.sweep();
            self.fire_timers();
            self.refresh();
            let mut ready = std::mem::take(&mut self.sched.ready);
            ready.clear();
            ready.extend(self.sched.live.iter().copied().filter(|i| {
                self.sched
                    .tasks
                    .get(*i as usize)
                    .is_some_and(|t| matches!(t.state, TState::Ready))
            }));
            let pick = match ready.len() {
                0 => None,
                1 => ready.first().copied(),
                n => {
                    let at = self.sched.rng.index(n).unwrap_or(0);
                    let ran = ready.get(at).copied();
                    if let (true, Some(ran)) = (self.tracing(), ran) {
                        let ids: Vec<String> = ready.iter().map(u32::to_string).collect();
                        let at = self.now - crate::world::EPOCH;
                        self.sched.trace.push(format!(
                            "{{\"kind\":\"task\",\"at\":{at},\"ready\":[{}],\"ran\":{ran}}}",
                            ids.join(",")
                        ));
                    }
                    ran
                }
            };
            self.sched.ready = ready;
            if let Some(t) = pick {
                return Decision::Run(t);
            }
            // Looked at again: what ran since the round began may have
            // left no host waiter, and then this is a deadlock.
            if self.host_waits() {
                let until = self.next_timer();
                self.wait_host(until);
                continue;
            }
            match self.next_timer() {
                Some(t) => self.wait_until(t),
                None => return Decision::Deadlock,
            }
        }
    }

    /// Delivers each `after` timer that is due, in the order they were
    /// made (decision TK-4). A timer whose `Receiver` is gone can never be
    /// seen, so it is dropped (TK-18).
    fn fire_timers(&mut self) {
        let now = self.now;
        let chans = &mut self.sched.chans;
        self.sched.timers.retain(|id| {
            let Some(c) = chans.get_mut(*id as usize) else {
                return false;
            };
            if c.receivers.strong_count() == 0 {
                c.timer = None;
                return false;
            }
            match c.timer {
                Some(t) if t <= now => {
                    c.buf.push_back(Value::Instant(t));
                    c.timer = None;
                    false
                }
                Some(_) => true,
                None => false,
            }
        });
    }

    /// Makes ready each blocked task that can go on, until nothing more
    /// changes. A waiter whose scope is cancelled wakes, except one in
    /// `join` or at a group's end, which keeps waiting (DOC-SPEC 11).
    fn refresh(&mut self) {
        loop {
            let mut changed = false;
            for at in 0..self.sched.live.len() {
                let Some(i) = self.sched.live.get(at).map(|i| *i as usize) else {
                    break;
                };
                let Some(t) = self.sched.tasks.get(i) else {
                    continue;
                };
                let TState::Blocked(wait) = t.state else {
                    continue;
                };
                let scope = t.waits_in;
                let ready = match wait {
                    Wait::Sleep(until) => self.now >= until || self.blocked(scope),
                    Wait::Recv(c) => {
                        self.blocked(scope)
                            || self
                                .sched
                                .chans
                                .get(c as usize)
                                .is_none_or(Chan::recv_ready)
                    }
                    Wait::Send(c) => {
                        self.blocked(scope)
                            || self
                                .sched
                                .chans
                                .get(c as usize)
                                .is_none_or(Chan::send_ready)
                    }
                    Wait::Net(c, kind) => {
                        self.blocked(scope)
                            || self
                                .sched
                                .chans
                                .get(c as usize)
                                .is_none_or(|ch| match kind {
                                    NetWait::Accept => !ch.buf.is_empty(),
                                    NetWait::Read | NetWait::Reply => ch.recv_ready(),
                                })
                    }
                    Wait::Join(other) => {
                        // A cancelled wait cancels the task and keeps
                        // waiting, in this step (Groups rule 3, BK-48).
                        if !self.sched.done(other) && self.blocked(scope) && self.cancel_task(other)
                        {
                            changed = true;
                        }
                        self.sched.done(other)
                    }
                    Wait::Host(h) => self.blocked(scope) || self.host_ready(h),
                    Wait::GroupEnd(g) => self.sched.all_ended(g),
                    Wait::AnyDone(g, seen) => self.sched.ended_in(g) > seen,
                    Wait::Select => {
                        // Taken out while scanned: `blocked` needs the
                        // world.
                        let arms = self
                            .sched
                            .tasks
                            .get_mut(i)
                            .map(|t| std::mem::take(&mut t.select))
                            .unwrap_or_default();
                        let ready = arms
                            .iter()
                            .any(|a| self.blocked(a.scope) || self.chan_ready(a.chan, a.send));
                        if let Some(t) = self.sched.tasks.get_mut(i) {
                            t.select = arms;
                        }
                        ready
                    }
                };
                if ready && let Some(t) = self.sched.tasks.get_mut(i) {
                    t.state = TState::Ready;
                    changed = true;
                }
            }
            if !changed {
                return;
            }
        }
    }

    /// Whether the operation on channel `c` can complete now; a channel
    /// that is gone never holds a task.
    pub(crate) fn chan_ready(&self, c: u32, send: bool) -> bool {
        self.sched
            .chans
            .get(c as usize)
            .is_none_or(|ch| ch.ready(send))
    }

    /// Before a new channel, cell or std resource: sweeps when there are
    /// twice as many as the last such sweep left, so a run of them with no
    /// decision between does not grow without bound.
    pub(crate) fn make_room(&mut self) {
        let held = |w: &World| w.sched.chans.held() + w.sched.cells.held() + w.res.held();
        if held(self) >= self.sched.room {
            self.sweep();
            let Sched { chans, timers, .. } = &mut self.sched;
            timers.retain(|t| chans.get(*t as usize).is_some());
            self.sched.room = ROOM.max(2 * held(self));
        }
    }

    /// The id of the channel to be pushed next.
    pub(crate) fn new_chan(&mut self) -> Eval<u32> {
        self.make_room();
        match self.sched.chans.next_id() {
            Some(id) => Ok(id),
            None => internal("too many channels"),
        }
    }

    /// Lets go of ended task `id`, its scope and what it left: it was
    /// joined, or [`Sched::done_with`] says so. Its group no longer counts
    /// it.
    pub(crate) fn forget_task(&mut self, id: u32) {
        let Some(t) = self.sched.tasks.remove(id) else {
            return;
        };
        self.scopes.remove(t.scope);
        if let Some(g) = t.group.and_then(|g| self.sched.groups.get_mut(g as usize))
            && let Ok(at) = g.tasks.binary_search(&id)
        {
            g.tasks.remove(at);
        }
    }

    /// [`World::forget_task`], if task `id` ended and nothing can want its
    /// record.
    pub(crate) fn forget_done(&mut self, id: u32) {
        if self.sched.done_with(id) {
            self.forget_task(id);
        }
    }

    /// Lets go of each task whose last handle went: it still runs to its
    /// end, and its record goes then, or now if it ended (design 926, Part
    /// E). Whether there was one: what it left may have held a handle.
    pub(crate) fn free_unheld_tasks(&mut self) -> bool {
        let gone: Vec<u32> = self
            .sched
            .tasks
            .iter()
            .filter(|(_, t)| t.handle.as_ref().is_some_and(|h| h.strong_count() == 0))
            .map(|(id, _)| id)
            .collect();
        for id in &gone {
            if let Some(t) = self.sched.tasks.get_mut(*id as usize) {
                t.handle = None;
                t.detached = true;
            }
            self.forget_done(*id);
        }
        !gone.is_empty()
    }

    /// Lets go of group `g`, every task of which ended, with their
    /// records.
    pub(crate) fn close_group(&mut self, g: u32) {
        let Some(rec) = self.sched.groups.remove(g) else {
            return;
        };
        for t in rec.tasks {
            self.forget_task(t);
        }
        self.scopes.remove(rec.scope);
    }

    /// Cancels task `id`'s scope: `Task.cancel`, a cancelled `join`, the
    /// end of its group's body, and a `join` whose waiting scope is
    /// cancelled (DOC-SPEC 11, Groups rule 3; decision BK-48). Whether the
    /// scope was not cancelled before, so waiters must be looked at again.
    pub(crate) fn cancel_task(&mut self, id: u32) -> bool {
        self.sched
            .tasks
            .get(id as usize)
            .map(|t| t.scope)
            .is_some_and(|s| self.cancel(s))
    }

    /// The earliest instant after now at which something pending happens:
    /// a sleeper's wake, an `after` timer, or a deadline over a blocked
    /// task (up to a shield). Instants past `Instant`'s range never come.
    fn next_timer(&self) -> Option<i128> {
        let now = self.now;
        let last = i128::from(i64::MAX);
        let mut best: Option<i128> = None;
        let mut offer = |t: i128| {
            if t > now && t <= last {
                best = Some(best.map_or(t, |b: i128| b.min(t)));
            }
        };
        for c in &self.sched.timers {
            let live = self
                .sched
                .chans
                .get(*c as usize)
                .filter(|c| c.receivers.strong_count() > 0);
            if let Some(t) = live.and_then(|c| c.timer) {
                offer(t);
            }
        }
        for t in self
            .sched
            .live
            .iter()
            .filter_map(|i| self.sched.tasks.get(*i as usize))
        {
            let TState::Blocked(wait) = t.state else {
                continue;
            };
            if let Wait::Sleep(until) = wait {
                offer(until);
            }
            if let Some(d) = self.deadline(t.waits_in) {
                offer(d);
            }
            if let Wait::Select = wait {
                for a in &t.select {
                    if let Some(d) = self.deadline(a.scope) {
                        offer(d);
                    }
                }
            }
        }
        best
    }
}

impl<'p> Interp<'p> {
    fn ctx(&self) -> Eval<&TaskCtx<'p>> {
        match &self.task {
            Some(c) => Ok(c),
            None => internal("a switch point outside a task"),
        }
    }

    /// The running task's id; 0, the test, outside a scheduler.
    pub(crate) fn me(&self) -> u32 {
        self.task.as_ref().map_or(0, |c| c.id)
    }

    fn pack(&mut self) -> Shared {
        Shared {
            world: std::mem::replace(&mut self.world, World::empty()),
            reports: std::mem::take(&mut self.reports),
            consts: std::mem::take(&mut self.consts),
        }
    }

    fn unpack(&mut self, s: Shared) {
        self.world = s.world;
        self.reports = s.reports;
        self.consts = s.consts;
    }

    /// Gives the baton, and the world with it, to task `to`.
    fn hand(&mut self, to: u32, woke: Woke) -> Eval<()> {
        self.world.sched.task(to)?.state = TState::Running;
        let shared = self.pack();
        let ctx = self.ctx()?;
        let mut h = ctx.baton.lock()?;
        h.running = to;
        h.shared = Some(shared);
        h.woke = Some(woke);
        ctx.baton.wake(ctx.turns.as_deref(), to)
    }

    /// Waits until this task holds the baton, and takes the world.
    pub(crate) fn await_turn(&mut self) -> Eval<Woke> {
        self.wait_turn(false)
    }

    /// [`Self::await_turn`] for a new task's first turn: it first tells
    /// its spawner, which holds the baton, that its thread has started.
    fn wait_turn(&mut self, first: bool) -> Eval<Woke> {
        let me = self.me();
        let ctx = self.ctx()?;
        let turns = ctx.turns.as_deref();
        let h = ctx.baton.lock()?;
        if first && let Some(t) = turns {
            t.parked.store(me, Ordering::Relaxed);
            ctx.baton.wake(turns, h.running)?;
        }
        let mut h = ctx
            .baton
            .wait_until(turns, me, h, |h| h.running == me && h.shared.is_some())?;
        let shared = h.shared.take();
        let woke = h.woke.take().unwrap_or(Woke::Go);
        drop(h);
        if let Some(s) = shared {
            self.unpack(s);
            // Tasks may have ended while this one waited (TK-13a).
            self.budget.stacks = self.world.sched.charged();
        }
        Ok(woke)
    }

    /// A switch point (DOC-SPEC 11, "Scheduling") where the running task
    /// could go on: it stays ready while the next task picked runs, and
    /// returns when it is picked again.
    pub(crate) fn yield_point(&mut self, scope: u32, loc: Loc) -> Eval<()> {
        self.pause(None, scope, loc)
    }

    /// A switch point where the running task blocks on `wait` while the
    /// next task picked runs. It returns when this task is picked again;
    /// the caller then checks its operation from the top (decision TK-5).
    pub(crate) fn switch(&mut self, wait: Wait, scope: u32, loc: Loc) -> Eval<()> {
        self.pause(Some(wait), scope, loc)
    }

    /// [`Interp::yield_point`] with no wait, [`Interp::switch`] with one.
    /// Only a real wait is ever stored as [`TState::Blocked`].
    fn pause(&mut self, wait: Option<Wait>, scope: u32, loc: Loc) -> Eval<()> {
        // The baton always carries the test's world in place: a second
        // world's state goes back to its side first, and returns after
        // (decision TS-R1).
        let was = self.world.switch(WorldRef::default());
        let r = self.pause_in(wait, scope, loc);
        self.world.switch(was);
        r
    }

    fn pause_in(&mut self, wait: Option<Wait>, scope: u32, loc: Loc) -> Eval<()> {
        if self.task.is_none() {
            return match wait {
                None => Ok(()),
                Some(_) => internal("a blocking call outside a task"),
            };
        }
        let me = self.me();
        let t = self.world.sched.task(me)?;
        t.state = match wait {
            None => TState::Ready,
            Some(w) => TState::Blocked(w),
        };
        t.at = loc;
        t.waits_in = scope;
        match self.world.decide() {
            Decision::Run(next) if next == me => {
                self.world.sched.task(me)?.state = TState::Running;
                Ok(())
            }
            Decision::Run(next) => {
                self.hand(next, Woke::Go)?;
                let w = self.await_turn()?;
                self.woken(w, loc)
            }
            Decision::Deadlock => {
                let lines = self.deadlock_report();
                if me == 0 {
                    self.world.sched.task(me)?.state = TState::Running;
                    return fail(Stop::Deadlock(lines), loc);
                }
                self.hand(0, Woke::Deadlock(lines))?;
                let w = self.await_turn()?;
                self.woken(w, loc)
            }
        }
    }

    fn woken(&self, w: Woke, loc: Loc) -> Eval<()> {
        match w {
            Woke::Go => Ok(()),
            Woke::Killed => Err(quiet(Stop::Killed)),
            Woke::Deadlock(lines) => fail(Stop::Deadlock(lines), loc),
            Woke::Stop(f) => Err(Flow::Fail(f)),
        }
    }

    /// A blocking call's switch point: after it, whether `scope` is
    /// cancelled, which gives the call `Err(Cancelled)`. Under the real
    /// `Io` a deadline is checked against the host's clock (IMP-18).
    pub(crate) fn io_point(&mut self, scope: u32, loc: Loc) -> Eval<bool> {
        self.yield_point(scope, loc)?;
        self.world.sync();
        Ok(self.world.blocked(scope))
    }

    /// Ends task `id` at once: hands it the baton with [`Woke::Killed`]
    /// and takes it back when its stack has unwound. Not a scheduling
    /// decision, so nothing is drawn.
    pub(crate) fn kill(&mut self, id: u32) -> Eval<()> {
        if self.world.sched.done(id) || self.task.is_none() {
            return Ok(());
        }
        let me = self.me();
        self.world.sched.task(id)?.return_to = Some(me);
        self.world.sched.task(me)?.state = TState::Blocked(Wait::Join(id));
        self.hand(id, Woke::Killed)?;
        self.await_turn()?;
        self.world.sched.task(me)?.state = TState::Running;
        Ok(())
    }

    /// Kills every task of group `g` that has not ended.
    pub(crate) fn kill_group(&mut self, g: u32) -> Eval<()> {
        let tasks = self.world.sched.group(g)?.tasks.clone();
        for t in tasks {
            self.kill(t)?;
        }
        Ok(())
    }

    /// The safety net at a test's end: every task still alive is killed,
    /// so each host thread ends before the test's scope joins them.
    pub(crate) fn kill_all(&mut self) {
        for id in self.world.sched.live.clone() {
            if id != 0 && self.kill(id).is_err() {
                break;
            }
        }
    }

    /// Starts a task in group `g` running `body(io, args…)`; it is ready
    /// and runs at a later switch point. Spawning is not a switch point.
    pub(crate) fn start_task(
        &mut self,
        g: u32,
        body: Value,
        args: Vec<Value>,
        loc: Loc,
    ) -> Eval<u32> {
        // The new task's charge, and one more free after it (TK-13a).
        self.budget.stacks = self.world.sched.charged();
        self.reserve(2, TASK_CHARGE, loc)?;
        let Some(task) = self.task.as_mut() else {
            return internal("a spawn outside a test's tasks");
        };
        let turns = Arc::clone(task.turns.get_or_insert_with(|| {
            Arc::new(Turns {
                parked: AtomicU32::new(0),
                by_id: Mutex::new(BTreeMap::new()),
            })
        }));
        let ctx = task.clone();
        let group = self.world.sched.group(g)?;
        let (group_scope, meter) = (group.scope, Arc::clone(&group.meter));
        let Some(id) = self.world.sched.tasks.next_id() else {
            return internal("too many tasks");
        };
        let scope = self.world.child(group_scope, None);
        self.world.sched.tasks.push(TaskRec {
            scope,
            waits_in: scope,
            group: Some(g),
            state: TState::Ready,
            at: loc,
            spawned: Some(loc),
            return_to: None,
            settled: false,
            detached: false,
            handle: None,
            select: Vec::new(),
        });
        self.world.sched.group(g)?.tasks.push(id);
        self.world.sched.live.push(id);
        let start = TaskStart {
            ctx: TaskCtx { id, ..ctx.clone() },
            scope,
            body,
            args,
            loc,
            budget: self.budget,
            meter,
            natives: Arc::clone(&self.natives),
        };
        turns.enrol(id)?;
        if ctx.threads.spawn_task(self.program(), start) {
            // Its thread's own allocations are made before the heap is
            // checked again.
            let h = ctx.baton.lock()?;
            let parked = |_: &Hand| turns.parked.load(Ordering::Relaxed) == id;
            drop(ctx.baton.wait_until(Some(&turns), ctx.id, h, parked)?);
            self.budget.stacks = self.world.sched.charged();
            return Ok(id);
        }
        // The host refused a thread: the one allocation the heap limit
        // does not see.
        turns.forget(id)?;
        self.world.sched.end(id, Ended::Taken)?;
        self.budget.stacks = self.world.sched.charged();
        crate::eval::trap("OutOfMemory", "could not start a task", loc)
    }

    /// Records how the running task ended and passes the baton on: back to
    /// the task that killed it, or to the next one picked.
    fn finish(&mut self, outcome: Eval<Value>) -> Eval<()> {
        let me = self.me();
        // Every path below hands the baton on and waits no more.
        if let Some(t) = self.ctx()?.turns.as_deref() {
            t.forget(me)?;
        }
        let ended = match outcome {
            Ok(v) | Err(Flow::Return(v) | Flow::Leave(v)) => Ended::Value(v),
            Err(Flow::Fail(f)) => Ended::Failed(f),
            Err(Flow::Break(_) | Flow::Continue(_)) => Ended::Failed(Failure {
                stop: Stop::Unsupported("internal error: `break` outside a loop".into()),
                loc: None,
                stack: None,
                raised: None,
            }),
        };
        self.frames.clear();
        self.release_stack();
        // A stop that is not a trap ends the test at once (TK-8).
        if let Ended::Failed(f) = &ended
            && !matches!(f.stop, Stop::Killed | Stop::Trap(..))
            && self.world.sched.task(me)?.return_to.is_none()
        {
            let f = f.clone();
            self.world.sched.end(me, Ended::Taken)?;
            return self.hand(0, Woke::Stop(f));
        }
        // A trap cancels the task's group, and the first one is passed to
        // the opener at the group's end (DOC-SPEC 9; TK-7).
        if let Ended::Failed(f) = &ended
            && matches!(f.stop, Stop::Trap(..))
            && let Some(g) = self.world.sched.task(me)?.group
        {
            let rec = self.world.sched.group(g)?;
            let scope = rec.scope;
            if rec.failure.is_none() {
                rec.failure = Some(f.clone());
            }
            self.world.cancel(scope);
        }
        self.world.sched.end(me, ended)?;
        if let Some(back) = self.world.sched.task(me)?.return_to.take() {
            return self.hand(back, Woke::Go);
        }
        self.world.forget_done(me);
        match self.world.decide() {
            Decision::Run(next) => self.hand(next, Woke::Go),
            Decision::Deadlock => {
                let lines = self.deadlock_report();
                self.hand(0, Woke::Deadlock(lines))
            }
        }
    }

    /// As the running task's thread ends, gives back its stack past the
    /// floor; the floor is in the task's fixed charge, which `live` drops
    /// (TK-13a).
    fn release_stack(&mut self) {
        let past = self.stack_peak.saturating_sub(STACK_FLOOR);
        self.world.sched.stacks = self.world.sched.stacks.saturating_sub(past);
        self.stack_peak = self.stack_peak.min(STACK_FLOOR);
    }

    /// DOC-SPEC 11's deadlock report: one line per task still alive, in id
    /// order, saying what it waits for and where (decision TK-9).
    fn deadlock_report(&self) -> Vec<String> {
        let prog = self.program();
        let place = |l: Loc| crate::position_text(prog, l);
        let mut lines = Vec::new();
        for i in &self.world.sched.live {
            let Some(t) = self.world.sched.tasks.get(*i as usize) else {
                continue;
            };
            let TState::Blocked(wait) = t.state else {
                continue;
            };
            let who = match t.spawned {
                Some(at) => format!("task {i} (spawned at {})", place(at)),
                // Running `main`, the first task is `main` (designs 586
                // and 715).
                None if self.world.main => "`main`".to_string(),
                None => "the test".to_string(),
            };
            let what = match wait {
                Wait::Sleep(_) => "for the clock".to_string(),
                Wait::Join(other) => format!("for task {other} to end"),
                Wait::GroupEnd(g) | Wait::AnyDone(g, _) => {
                    let opened = self
                        .world
                        .sched
                        .groups
                        .get(g as usize)
                        .map_or_else(String::new, |g| place(g.opened));
                    format!("for the tasks of the group opened at {opened}")
                }
                Wait::Recv(c) => format!("to receive on channel {c}"),
                Wait::Net(_, NetWait::Accept) => "to accept a connection".to_string(),
                Wait::Net(_, NetWait::Read) => "to read from a connection".to_string(),
                Wait::Net(_, NetWait::Reply) => "for an HTTP response".to_string(),
                Wait::Host(_) => "for host I/O".to_string(),
                Wait::Send(c) => format!("to send on channel {c}"),
                Wait::Select => {
                    let ops: Vec<String> = t
                        .select
                        .iter()
                        .map(|a| {
                            let op = if a.send { "send on" } else { "receive on" };
                            format!("{op} channel {}", a.chan)
                        })
                        .collect();
                    format!("to select: {}", ops.join(", "))
                }
            };
            lines.push(format!("{who} waits at {} {what}", place(t.at)));
        }
        lines
    }
}

/// The body of a spawned task's thread: waits for its first turn, runs its
/// function, records how it ended and passes the baton on.
pub(crate) fn task_main<'s>(prog: &'s Program, start: TaskStart<'s>) {
    let mut i = Interp::for_task(prog, &start);
    let TaskStart {
        scope,
        body,
        args,
        loc,
        ..
    } = start;
    let outcome = match i.wait_turn(true) {
        Ok(Woke::Go) => {
            i.scope = scope;
            let mut all = vec![Cap::of(CapKind::Io, scope)];
            all.extend(args);
            i.call_value(&body, all, loc)
        }
        Ok(Woke::Killed | Woke::Deadlock(_) | Woke::Stop(_)) => {
            drop(args);
            Err(quiet(Stop::Killed))
        }
        // The baton broke: no task can go on.
        Err(_) => return,
    };
    // Its captures are released before the next decision sees the
    // channels (IMP-20), on every path.
    drop(body);
    let _ = i.finish(outcome);
}

/// Runs `body` on the calling thread as the test's task (task 0), inside
/// a thread scope through which every task it spawns starts its thread.
/// Every task's thread has ended when it returns. The test's interpreter
/// moves into the scope and back out, since its task context borrows the
/// scope.
pub(crate) fn run_as_test<'p, R>(
    i: &mut Interp<'p>,
    body: impl for<'s> FnOnce(&mut Interp<'s>) -> R,
) -> R {
    let prog = i.program();
    let outer = std::mem::replace(i, Interp::blank(prog, Arc::clone(&i.natives)));
    let (r, back) = std::thread::scope(|s| {
        let mut t = outer.rebind(prog);
        t.world.sched.tasks.push(TaskRec {
            scope: 0,
            waits_in: 0,
            group: None,
            state: TState::Running,
            at: agl_ir::Loc::default(),
            spawned: None,
            return_to: None,
            settled: false,
            detached: false,
            handle: None,
            select: Vec::new(),
        });
        t.world.sched.live.push(0);
        t.meter = Arc::default();
        t.task = Some(TaskCtx {
            id: 0,
            baton: Arc::new(Baton::new()),
            threads: s,
            turns: None,
        });
        let r = body(&mut t);
        t.kill_all();
        (r, t.rebind(prog))
    });
    *i = back;
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocked(world: &mut World, wait: Wait) -> u32 {
        let id = world.sched.tasks.next_id().unwrap_or(u32::MAX);
        world.sched.tasks.push(TaskRec {
            scope: 0,
            waits_in: 0,
            group: None,
            state: TState::Blocked(wait),
            at: Loc::default(),
            spawned: None,
            return_to: None,
            settled: false,
            detached: false,
            handle: None,
            select: Vec::new(),
        });
        world.sched.live.push(id);
        id
    }

    // Each live spawned task holds its fixed charge and its stack past the
    // floor until it ends; the test's own task, id 0, holds none (TK-13a).
    #[test]
    fn live_spawned_tasks_hold_their_charge_until_they_end() {
        let mut w = World::new(1);
        blocked(&mut w, Wait::Sleep(5));
        assert_eq!(w.sched.charged(), 0, "the test's own task");
        let a = blocked(&mut w, Wait::Sleep(5));
        blocked(&mut w, Wait::Sleep(5));
        w.sched.stacks = 100;
        assert_eq!(w.sched.charged(), 2 * TASK_CHARGE + 100);
        assert!(w.sched.end(a, Ended::Taken).is_ok());
        assert_eq!(w.sched.charged(), TASK_CHARGE + 100);
    }

    // Step 4: with no task ready the clock jumps to the earliest sleeper,
    // and only that one wakes.
    #[test]
    fn the_clock_jumps_to_the_earliest_wake() {
        let mut w = World::new(1);
        let t0 = w.now;
        blocked(&mut w, Wait::Sleep(t0 + 5));
        let early = blocked(&mut w, Wait::Sleep(t0 + 3));
        assert!(matches!(w.decide(), Decision::Run(t) if t == early));
        assert_eq!(w.now, t0 + 3);
    }

    // An `after` timer due at the same instant as a sleeper fires first,
    // so the receiver it wakes is ready with the sleeper (TK-4); one
    // draw picks between them.
    #[test]
    fn a_timer_fires_before_the_wakes_at_its_instant() {
        let mut w = World::new(1);
        let t0 = w.now;
        w.sched.chans.push(Chan {
            cap: 1,
            buf: VecDeque::new(),
            bytes: 0,
            closed: false,
            senders: Weak::new(),
            receivers: Weak::new(),
            timer: Some(t0 + 4),
        });
        // A live receiver: a timer nobody can receive is dropped (TK-18).
        let rx = Arc::new(End { chan: 0 });
        if let Some(c) = w.sched.chans.get_mut(0) {
            c.receivers = Arc::downgrade(&rx);
        }
        w.sched.timers.push(0);
        let waiter = blocked(&mut w, Wait::Recv(0));
        let sleeper = blocked(&mut w, Wait::Sleep(t0 + 4));
        let Decision::Run(first) = w.decide() else {
            panic!("a deadlock with a timer pending");
        };
        assert!(first == waiter || first == sleeper);
        assert_eq!(w.now, t0 + 4);
        assert!(w.sched.timers.is_empty());
        assert!(matches!(
            w.sched.tasks.get(waiter as usize).map(|t| &t.state),
            Some(TState::Ready | TState::Running)
        ));
        drop(rx);
    }

    fn chan(w: &mut World, timer: Option<i128>) -> u32 {
        let id = w.sched.chans.next_id().unwrap_or(u32::MAX);
        w.sched.chans.push(Chan {
            cap: 1,
            buf: VecDeque::new(),
            bytes: 0,
            closed: false,
            senders: Weak::new(),
            receivers: Weak::new(),
            timer,
        });
        id
    }

    // A select waiter wakes when any one of its channels can go on
    // (design 046).
    #[test]
    fn a_select_wakes_on_any_channel() {
        let mut w = World::new(1);
        let (tx, rx) = (Arc::new(End { chan: 0 }), Arc::new(End { chan: 0 }));
        let a = chan(&mut w, None);
        let b = chan(&mut w, None);
        for c in [a, b] {
            if let Some(c) = w.sched.chans.get_mut(c as usize) {
                c.senders = Arc::downgrade(&tx);
                c.receivers = Arc::downgrade(&rx);
            }
        }
        let t = blocked(&mut w, Wait::Select);
        if let Some(rec) = w.sched.tasks.get_mut(t as usize) {
            rec.select = vec![
                SelWait {
                    chan: a,
                    send: false,
                    scope: 0,
                },
                SelWait {
                    chan: b,
                    send: false,
                    scope: 0,
                },
            ];
        }
        assert!(matches!(w.decide(), Decision::Deadlock));
        if let Some(c) = w.sched.chans.get_mut(b as usize) {
            c.buf.push_back(Value::Unit);
        }
        assert!(matches!(w.decide(), Decision::Run(x) if x == t));
        drop((tx, rx));
    }

    // A select's `send` arm wakes when its full channel drains, and any
    // arm wakes when its scope is cancelled.
    #[test]
    fn a_select_wakes_on_room_and_on_cancellation() {
        let mut w = World::new(1);
        let rx = Arc::new(End { chan: 0 });
        let c = chan(&mut w, None);
        if let Some(ch) = w.sched.chans.get_mut(c as usize) {
            ch.receivers = Arc::downgrade(&rx);
            ch.buf.push_back(Value::Unit);
        }
        let scope = w.child(0, None);
        let t = blocked(&mut w, Wait::Select);
        if let Some(rec) = w.sched.tasks.get_mut(t as usize) {
            rec.select = vec![SelWait {
                chan: c,
                send: true,
                scope,
            }];
        }
        assert!(matches!(w.decide(), Decision::Deadlock));
        if let Some(ch) = w.sched.chans.get_mut(c as usize) {
            ch.buf.clear();
        }
        assert!(matches!(w.decide(), Decision::Run(x) if x == t));
        if let Some(ch) = w.sched.chans.get_mut(c as usize) {
            ch.buf.push_back(Value::Unit);
        }
        if let Some(rec) = w.sched.tasks.get_mut(t as usize) {
            rec.state = TState::Blocked(Wait::Select);
        }
        assert!(matches!(w.decide(), Decision::Deadlock));
        w.cancel(scope);
        assert!(matches!(w.decide(), Decision::Run(x) if x == t));
        drop(rx);
    }

    // A timer whose receiver is gone neither fires nor moves the clock
    // (TK-18): with nothing else pending it is a deadlock.
    #[test]
    fn a_dead_timer_does_not_move_the_clock() {
        let mut w = World::new(1);
        let t0 = w.now;
        let c = chan(&mut w, Some(t0 + 9));
        w.sched.timers.push(c);
        let tx = Arc::new(End { chan: 0 });
        let other = chan(&mut w, None);
        if let Some(ch) = w.sched.chans.get_mut(other as usize) {
            ch.senders = Arc::downgrade(&tx);
        }
        blocked(&mut w, Wait::Recv(other));
        assert!(matches!(w.decide(), Decision::Deadlock));
        assert_eq!(w.now, t0);
        assert!(w.sched.timers.is_empty());
        drop(tx);
    }

    // Nothing ready and nothing pending: a deadlock.
    #[test]
    fn nothing_pending_is_a_deadlock() {
        let mut w = World::new(1);
        blocked(&mut w, Wait::Recv(0));
        w.sched.chans.push(Chan {
            cap: 1,
            buf: VecDeque::new(),
            bytes: 0,
            closed: false,
            senders: Weak::new(),
            receivers: Weak::new(),
            timer: None,
        });
        // A channel with no sender left is closed to its receiver, so the
        // waiter wakes; give it a sender to keep it waiting.
        let tx = Arc::new(End { chan: 0 });
        if let Some(c) = w.sched.chans.get_mut(0) {
            c.senders = Arc::downgrade(&tx);
        }
        assert!(matches!(w.decide(), Decision::Deadlock));
        drop(tx);
    }

    // A task parked on the host is no deadlock: the idle step waits on
    // the poller until the pipe is readable (design 844).
    #[test]
    fn a_host_waiter_wakes_when_its_pipe_is_readable() {
        use std::io::Write;
        use std::os::fd::AsRawFd;
        let mut w = World::real();
        let (r, mut tx) = std::io::pipe().unwrap();
        let host = w.host().unwrap();
        let at = host
            .poller
            .watch(r.as_raw_fd(), mio::Interest::READABLE)
            .unwrap();
        let t = blocked(&mut w, Wait::Host(HostWait::Fd(at)));
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(10));
            tx.write_all(b"x").unwrap();
            tx
        });
        assert!(matches!(w.decide(), Decision::Run(x) if x == t));
        drop(writer.join().unwrap());
    }

    #[test]
    fn a_host_waiter_wakes_when_its_job_finishes() {
        let mut w = World::real();
        let j = w
            .host()
            .unwrap()
            .poller
            .submit(|| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                Box::new(())
            })
            .unwrap();
        let t = blocked(&mut w, Wait::Host(HostWait::Job(j)));
        assert!(matches!(w.decide(), Decision::Run(x) if x == t));
        assert!(w.host_ready(HostWait::Job(j)));
    }

    // A failed poller wait wakes every host waiter, whose call then
    // stops the run (design 844).
    #[test]
    fn a_broken_host_readies_every_host_wait() {
        use std::os::fd::AsRawFd;
        let mut w = World::real();
        let (r, _tx) = std::io::pipe().unwrap();
        let at = w
            .host()
            .unwrap()
            .poller
            .watch(r.as_raw_fd(), mio::Interest::READABLE)
            .unwrap();
        assert!(!w.host_ready(HostWait::Fd(at)));
        w.host().unwrap().broken = Some("waiting on the host failed".to_string());
        assert!(w.host_ready(HostWait::Fd(at)));
    }

    // The deadline over a parked task bounds the wait, and cancels it
    // (IMP-18).
    #[test]
    fn a_host_waiter_wakes_at_its_deadline() {
        use std::os::fd::AsRawFd;
        let mut w = World::real();
        let (r, _tx) = std::io::pipe().unwrap();
        let at = w
            .host()
            .unwrap()
            .poller
            .watch(r.as_raw_fd(), mio::Interest::READABLE)
            .unwrap();
        let scope = w.child(0, Some(20_000_000));
        let t = blocked(&mut w, Wait::Host(HostWait::Fd(at)));
        w.sched.tasks.get_mut(t as usize).unwrap().waits_in = scope;
        let start = std::time::Instant::now();
        assert!(matches!(w.decide(), Decision::Run(x) if x == t));
        assert!(start.elapsed() >= std::time::Duration::from_millis(15));
        assert!(w.blocked(scope));
        assert!(!w.host_ready(HostWait::Fd(at)));
    }

    /// `agl-rt` `sched.rs` `trace_file_has_the_interpreter_s_form` holds
    /// the same three texts (design 715).
    #[test]
    fn the_trace_file_has_one_record_a_line() {
        let rec = |s: &str| s.to_string();
        assert_eq!(Sched::trace_file(&[]), "[]\n");
        assert_eq!(Sched::trace_file(&[rec("{\"a\":1}")]), "[\n{\"a\":1}\n]\n");
        assert_eq!(
            Sched::trace_file(&[rec("{\"a\":1}"), rec("{\"b\":2}")]),
            "[\n{\"a\":1},\n{\"b\":2}\n]\n"
        );
    }

    #[test]
    fn only_a_simulated_main_records_draws() {
        let mut w = World::new(3);
        for _ in 0..2 {
            blocked(&mut w, Wait::Sleep(0));
        }
        w.main = true;
        assert!(matches!(w.decide(), Decision::Run(_)));
        assert_eq!(w.sched.trace.len(), 1, "{:?}", w.sched.trace);
        let mut t = World::new(3);
        for _ in 0..2 {
            blocked(&mut t, Wait::Sleep(0));
        }
        assert!(matches!(t.decide(), Decision::Run(_)));
        assert!(t.sched.trace.is_empty(), "a test's world records nothing");
    }

    /// A host that refuses every thread.
    struct Refuses;

    impl<'s> SpawnIn<'s> for Refuses {
        fn spawn_task(&'s self, _: &'s Program, _: TaskStart<'s>) -> bool {
            false
        }
    }

    static REFUSES: Refuses = Refuses;

    /// An interpreter running as a test's task 0, with `spawned` live
    /// spawned tasks and one open group, whose host refuses every thread.
    fn refusing(prog: &Program, spawned: usize) -> (Interp<'_>, u32) {
        let mut i = Interp::new(prog, crate::Limits::DEFAULT);
        let mut w = World::new(1);
        for _ in 0..=spawned {
            blocked(&mut w, Wait::Sleep(5));
        }
        let scope = w.child(0, None);
        w.sched.groups.push(GroupRec {
            scope,
            tasks: Vec::new(),
            failure: None,
            opened: Loc::default(),
            meter: Arc::default(),
        });
        i.world = w;
        i.task = Some(TaskCtx {
            id: 0,
            baton: Arc::new(Baton::new()),
            threads: &REFUSES,
            turns: None,
        });
        (i, 0)
    }

    fn spawn_trap(i: &mut Interp<'_>, g: u32) -> String {
        match i.start_task(g, Value::Unit, Vec::new(), Loc::default()) {
            Ok(id) => format!("started {id}"),
            Err(Flow::Fail(Failure {
                stop: Stop::Trap("OutOfMemory", what),
                ..
            })) => what,
            Err(_) => "another failure".into(),
        }
    }

    // The admission rule (TK-13a): with `k` live spawned tasks counting
    // the new one, a spawn starts only if `(k + 1) × TASK_CHARGE` more
    // fits. Over 4 MiB free that is the 203rd task, and the 204th traps,
    // as in a built program (agl-rt's `admit`).
    #[test]
    fn a_spawn_starts_only_with_one_more_charge_free_after_it() {
        assert_eq!(TASK_CHARGE, 20 << 10);
        let _heap = crate::limits::tests::heap_lock();
        let prog = Program::default();
        for (live, want) in [
            (202, "could not start a task"),
            (203, "the heap passed its limit"),
        ] {
            let (mut i, g) = refusing(&prog, live);
            let used = i.budget.limits.heap.saturating_sub(i.budget.left());
            i.budget.limits.heap = used.saturating_add(4 << 20);
            let got = spawn_trap(&mut i, g);
            assert!(got.starts_with(want), "{live} live: {got}");
        }
    }

    /// `w` with one group of `n` ended tasks, each of which gave `v`.
    fn ended_group(n: usize, v: &Value) -> World {
        let mut w = World::new(1);
        let scope = w.child(0, None);
        for _ in 0..n {
            let id = blocked(&mut w, Wait::Sleep(5));
            assert!(w.sched.end(id, Ended::Value(v.clone())).is_ok());
            if let Some(t) = w.sched.tasks.get_mut(id as usize) {
                t.group = Some(0);
            }
        }
        w.sched.groups.push(GroupRec {
            scope,
            tasks: w.sched.tasks.iter().map(|(id, _)| id).collect(),
            failure: None,
            opened: Loc::default(),
            meter: Arc::default(),
        });
        w
    }

    fn members(w: &World) -> &[u32] {
        w.sched.groups.get(0).map_or(&[], |g| &g.tasks)
    }

    // A task's record goes once it ended and nothing can take its value;
    // the group's end lets go of the rest (design 926, Parts D and E).
    #[test]
    fn an_ended_task_goes_once_nothing_can_want_it() {
        let mut w = ended_group(3, &Value::string("x"));
        w.forget_done(1);
        assert_eq!(members(&w), [0, 1, 2], "its handle may be joined");
        for id in [1, 2] {
            if let Some(t) = w.sched.tasks.get_mut(id) {
                t.detached = id == 1;
                t.settled = id == 2;
            }
        }
        for id in [1, 2] {
            w.forget_done(id);
        }
        assert_eq!(members(&w), [0]);
        assert!(w.sched.done(1), "a task whose record went has ended");
        w.close_group(0);
        assert_eq!((w.sched.tasks.held(), w.sched.groups.held()), (0, 0));
    }

    // The sweep after a task's last handle went: an ended one goes, and
    // with it the channel its value held the last end of; a running one
    // stays, uncancelled, to go as it ends.
    #[test]
    fn the_sweep_lets_go_of_a_task_no_handle_names() {
        let mut w = World::new(1);
        let c = chan(&mut w, None);
        let end = Arc::new(End { chan: c });
        if let Some(ch) = w.sched.chans.get_mut(c as usize) {
            ch.senders = Arc::downgrade(&end);
        }
        let scope = w.child(0, None);
        let ended = blocked(&mut w, Wait::Sleep(5));
        let running = blocked(&mut w, Wait::Sleep(5));
        assert!(w.sched.end(ended, Ended::Value(Value::Sender(end))).is_ok());
        w.sched.groups.push(GroupRec {
            scope,
            tasks: vec![ended, running],
            failure: None,
            opened: Loc::default(),
            meter: Arc::default(),
        });
        let mut handles = Vec::new();
        for id in [ended, running] {
            let h = Arc::new(TaskId(id));
            if let Some(t) = w.sched.tasks.get_mut(id as usize) {
                t.group = Some(0);
                t.handle = Some(Arc::downgrade(&h));
            }
            handles.push(h);
        }
        w.sweep();
        assert_eq!((members(&w).len(), w.sched.chans.held()), (2, 1));
        drop(handles);
        w.sweep();
        assert_eq!((members(&w), w.sched.chans.held()), (&[running][..], 0));
        assert!(!w.sched.done(running));
        assert!(w.sched.end(running, Ended::Value(Value::Unit)).is_ok());
        w.forget_done(running);
        assert!(members(&w).is_empty());
    }

    // The sweep frees a channel at its last end's drop, and what its
    // buffer held with it.
    #[test]
    fn the_sweep_frees_a_channel_no_end_reaches() {
        let mut w = World::new(1);
        let mut ends = Vec::new();
        for _ in 0..2 {
            let id = chan(&mut w, None);
            let (tx, rx) = (Arc::new(End { chan: id }), Arc::new(End { chan: id }));
            if let Some(c) = w.sched.chans.get_mut(id as usize) {
                c.senders = Arc::downgrade(&tx);
                c.receivers = Arc::downgrade(&rx);
            }
            ends.push((tx, rx));
        }
        let inner = ends.pop().map(|(tx, _)| Value::Sender(tx));
        if let Some(c) = w.sched.chans.get_mut(0) {
            c.buf.extend(inner);
        }
        w.sweep();
        assert_eq!(w.sched.chans.held(), 2);
        // The queue goes with the `Receiver`, though a `Sender` is left,
        // and one look is enough: a second finds nothing to do.
        let (tx, rx) = ends.pop().unwrap();
        drop(rx);
        w.sweep();
        let left: Vec<u32> = w.sched.chans.iter().map(|(id, _)| id).collect();
        assert_eq!(left, [0]);
        assert!(!w.sched.free_unheld());
        drop(tx);
        w.sweep();
        assert_eq!(w.sched.chans.held(), 0);
    }

    // With no decision between them, a run of short-lived cells is swept
    // as it grows.
    #[test]
    fn making_cells_with_no_decision_between_stays_bounded() {
        let mut w = World::new(1);
        for _ in 0..1_000 {
            w.make_room();
            let handle = Arc::new(CellId(w.sched.cells.next_id().unwrap_or(0)));
            w.sched.cells.push(CellRec {
                handle: Arc::downgrade(&handle),
                value: Value::Unit,
            });
        }
        assert!(w.sched.cells.peak() <= ROOM, "{}", w.sched.cells.peak());
        // An `after` channel dropped unread takes its timer with it.
        for _ in 0..1_000 {
            w.make_room();
            let c = chan(&mut w, Some(i128::MAX));
            w.sched.timers.push(c);
            drop(End { chan: c });
        }
        assert!(w.sched.timers.len() <= ROOM, "{}", w.sched.timers.len());
    }

    // A spawn whose thread the host refuses traps, and its record leaves
    // the live set, so its charge is given back (TK-13a).
    #[test]
    fn a_refused_thread_gives_its_charge_back() {
        let prog = Program::default();
        let (mut i, g) = refusing(&prog, 0);
        assert_eq!(spawn_trap(&mut i, g), "could not start a task");
        assert_eq!(i.world.sched.live, [0]);
        assert_eq!(i.world.sched.charged(), 0);
        assert_eq!(i.budget.stacks, 0);
    }

    // A task's end gives back only its stack past the floor, once: the
    // floor is in its fixed charge (TK-13a).
    #[test]
    fn an_ending_task_gives_back_its_stack_past_the_floor() {
        let prog = Program::default();
        let mut i = Interp::new(&prog, crate::Limits::DEFAULT);
        i.stack_peak = STACK_FLOOR + 1000;
        i.world.sched.stacks = 1000 + 300;
        i.release_stack();
        assert_eq!(i.world.sched.stacks, 300);
        i.release_stack();
        assert_eq!(i.world.sched.stacks, 300, "given back once");
    }
}
