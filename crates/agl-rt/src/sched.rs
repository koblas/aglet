//! The task scheduler of a compiled program (DOC-SPEC 11, "Groups",
//! "Cancellation", "Scheduling"; design 711): green tasks on the one
//! thread `main` runs on (M:1). Every decision is `agl run`'s
//! (`agl-interp` `World::decide`): the ready tasks in id order, and one
//! draw of a SplitMix64 stream seeded 0 when two or more are ready (TK-2),
//! so a build prints what `agl run` prints (BK-4, AR-11).
//!
//! A capability value is a pointer to its [`Scope`]; a group's record and
//! a task's begin with theirs, so `g.io` and a task's `Io` are the record.
//! Each spawned task runs on its own `mmap`ed stack of `agl_stack_bytes`
//! whose lowest 64 KiB are a guard (BK-34). The running task's shadow
//! stack, pending flag and trap report are `lib.rs`'s statics, swapped
//! with the task's record ([`crate::Regs`]) at each switch.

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
    Done,
}

/// The tasks not yet ended, in the order spawned (id order): what a
/// decision scans.
pub(crate) trait Tasks {
    type Task: Copy;
    type Group: Copy;
    fn len(&self) -> usize;
    fn state(&self, i: usize) -> Option<State<Self::Task, Self::Group>>;
    fn set_ready(&mut self, i: usize);
    /// Whether the scope task `i` sleeps in, or an ancestor, is cancelled.
    fn cancelled(&self, i: usize) -> bool;
    fn done(&self, t: Self::Task) -> bool;
    /// Cancels task `t`'s scope, for a `join` whose waiting scope is
    /// cancelled (BK-48); whether it was not cancelled before.
    fn forward(&mut self, t: Self::Task) -> bool;
    /// Whether every task of group `g` not yet joined has ended.
    fn all_done(&self, g: Self::Group) -> bool;
    /// How many tasks of group `g` have ended.
    fn ended_in(&self, g: Self::Group) -> usize;
    /// Whether task `i`, in [`State::Chan`], can go on: a scope it waits
    /// through is cancelled, or an operation it waits for can complete.
    fn chan_ready(&self, i: usize) -> bool;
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
        State::Ready | State::Running | State::Chan | State::Done => {}
    }
}

/// Makes ready each blocked task that can go on, until nothing more
/// changes (`World::refresh`): a sleeper whose scope is cancelled or
/// whose wake time came, a joiner whose task ended, a group's end whose
/// tasks all ended.
pub(crate) fn refresh<W: Tasks>(w: &mut W, now: i64) {
    loop {
        let mut changed = false;
        for i in 0..w.len() {
            let ready = match w.state(i) {
                Some(State::Sleep(until)) => w.cancelled(i) || now >= until,
                Some(State::Join(t)) => {
                    // A cancelled wait cancels the task and keeps
                    // waiting, in this step (Groups rule 3, BK-48).
                    if !w.done(t) && w.cancelled(i) && w.forward(t) {
                        changed = true;
                    }
                    w.done(t)
                }
                Some(State::GroupEnd(g)) => w.all_done(g),
                Some(State::AnyDone(g, seen)) => w.ended_in(g) > seen,
                Some(State::Chan) => w.chan_ready(i),
                _ => continue,
            };
            if ready {
                w.set_ready(i);
                changed = true;
            }
        }
        if !changed {
            return;
        }
    }
}

/// Whether a group's end can go on, given the states of its tasks not
/// yet joined: every one has ended. A group whose tasks were all joined
/// has none.
pub(crate) fn group_done<T, G>(mut tasks: impl Iterator<Item = State<T, G>>) -> bool {
    tasks.all(|s| matches!(s, State::Done))
}

/// What a decision chose.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Next {
    /// Run task `i`, picked among `n` ready tasks: with two or more, the
    /// pick drew (the trace records it).
    Run(usize, usize),
    /// None is ready: wait for the clock to reach the earliest wake.
    Wait(i64),
    /// None is ready or sleeping: every task waits for another.
    Stuck,
}

/// One scheduling decision at `now` (`World::decide`): the ready tasks
/// in id order, and one draw of `rng` when two or more are (TK-2).
pub(crate) fn decide<W: Tasks>(w: &mut W, now: i64, rng: &mut SplitMix64) -> Next {
    refresh(w, now);
    let ready = |w: &W, i: &usize| matches!(w.state(*i), Some(State::Ready));
    let n = (0..w.len()).filter(|i| ready(w, i)).count();
    let at = match n {
        0 => None,
        1 => Some(0),
        n => Some(rng.index(n)),
    };
    if let Some(i) = at.and_then(|at| (0..w.len()).filter(|i| ready(w, i)).nth(at)) {
        return Next::Run(i, n);
    }
    let wake = (0..w.len())
        .filter_map(|i| match w.state(i) {
            Some(State::Sleep(until)) if until > now => Some(until),
            _ => None,
        })
        .min();
    wake.map_or(Next::Stuck, Next::Wait)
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

unsafe extern "C" {
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn munmap(addr: *mut u8, len: usize) -> i32;
    fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
}

const PROT_RW: i32 = 3;
const PROT_NONE: i32 = 0;
#[cfg(target_os = "macos")]
const MAP_FLAGS: i32 = 0x0002 | 0x1000 | 0x0040;
#[cfg(not(target_os = "macos"))]
const MAP_FLAGS: i32 = 0x0002 | 0x0020 | 0x4000;
/// The guard at the bottom of a task's stack: a multiple of every page
/// size the hosts use.
const GUARD: usize = 64 << 10;

/// A reservation of `len` bytes for a task's stack, a guard at its
/// bottom; `MAP_NORESERVE`, so an untouched page costs nothing. `None`
/// when the host refuses it.
pub(crate) fn map_stack(len: usize) -> Option<*mut u8> {
    // SAFETY: an anonymous private mapping, then a guard inside it.
    unsafe {
        let p = mmap(core::ptr::null_mut(), len, PROT_RW, MAP_FLAGS, -1, 0);
        if p.is_null() || p as isize == -1 {
            return None;
        }
        if len < GUARD || mprotect(p, GUARD, PROT_NONE) != 0 {
            munmap(p, len);
            return None;
        }
        Some(p)
    }
}

/// Unmaps a stack [`map_stack`] made of `len` bytes, which nothing runs
/// on; false when the host refuses.
pub(crate) fn unmap_stack(p: *mut u8, len: usize) -> bool {
    // SAFETY: a mapping `map_stack` made, unmapped once.
    unsafe { munmap(p, len) == 0 }
}

/// The stack of `len` bytes a new task runs on, with `live` tasks alive
/// counting `main`, under a heap limit of `heap` bytes; else why it cannot
/// start, which traps `OutOfMemory` (TK-13a, D-75). Only task charges
/// count against `heap` (BK-24): with `k` spawned tasks counting the new
/// one, it starts only if `(k + 1) × TASK_CHARGE` fits. `k` is `live`:
/// less `main`, plus the new task.
pub(crate) fn admit(live: usize, len: usize, heap: usize) -> Result<*mut u8, Refused> {
    if live.saturating_add(1).saturating_mul(TASK_CHARGE) > heap {
        return Err(Refused::Heap);
    }
    map_stack(len).ok_or(Refused::Map)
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
    use super::{Next, SplitMix64, Tasks};
    use crate::chan::{self, Chan, Wait};
    use crate::count::Drop;
    use crate::sim::net::NetWait;
    use crate::sys::{alloc, die, err};
    use crate::{
        Regs, agl_heap_bytes, agl_stack_bytes, arch, cap, free, realloc, stack_size, trap_with,
    };
    use core::ptr::null_mut;
    use core::sync::atomic::{AtomicPtr, AtomicU8, Ordering};

    type State = super::State<*mut Task, *mut Group>;

    /// A cancellation scope (DOC-SPEC 11): cancelled when it or an
    /// ancestor up to a shield is, or when a deadline on that walk passed
    /// (`agl-interp` `world.rs` `Scope`). `within`, `shielded` and
    /// `isolate` keep theirs in the emitted frame: the emitter's
    /// `SCOPE_LTY` has this size and alignment.
    #[repr(C)]
    pub struct Scope {
        parent: *mut Scope,
        cancelled: bool,
        /// Whether `deadline` holds one.
        has_deadline: bool,
        /// Nothing above reaches it: its deadline is its own.
        shield: bool,
        deadline: i64,
    }

    // The emitter's `SCOPE_LTY`, `{ ptr, i64, i64 }`.
    const _: () =
        assert!(core::mem::size_of::<Scope>() == 24 && core::mem::align_of::<Scope>() == 8);

    impl Scope {
        /// The scope this one is a child of, null for the root.
        pub(crate) const fn parent(&self) -> *mut Scope {
            self.parent
        }

        pub(crate) const fn child(parent: *mut Scope) -> Scope {
            Scope {
                parent,
                cancelled: false,
                has_deadline: false,
                shield: false,
                deadline: 0,
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Outcome {
        Running,
        Value,
        Failed,
        /// Taken by `join`, or released at the group's end.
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
        /// The scope whose cancellation a sleep checks.
        waits_in: *mut Scope,
        /// The scope it runs in, which a `join` waits through (BK-48): the
        /// innermost `group`, `within`, `shielded` or `isolate` body it is
        /// in; null for its own scope (`agl-interp` `Interp::scope`).
        runs_in: *mut Scope,
        group: *mut Group,
        sp: *mut u8,
        stack: *mut u8,
        stack_len: usize,
        regs: Regs,
        entry: Option<Entry>,
        func: *mut u8,
        env: *mut u8,
        /// The task's value once it ends, `size` bytes.
        slot: *mut u8,
        size: usize,
        drop: Drop,
        outcome: Outcome,
        /// Cancelled: the group's end need not cancel it.
        settled: bool,
        /// 0 for `main`, then in spawn order, never reused.
        id: u64,
        /// The site it was spawned at, and where it last blocked.
        spawned: i32,
        at: i32,
        /// What it waits for in [`super::State::Chan`].
        wait: Wait,
    }

    #[repr(C)]
    pub struct Group {
        /// First: `g.io` points here.
        scope: Scope,
        /// The tasks not yet joined, in the order spawned; `join` frees
        /// a task's record and takes it out.
        tasks: List<*mut Task>,
        /// How many of `tasks` have ended.
        ended: usize,
        /// The first task to end in a trap (TK-7).
        failure: *mut Task,
        /// The site of the `io.group` call.
        opened: i32,
    }

    /// A growable array of raw `malloc` memory.
    struct List<T: Copy> {
        ptr: *mut T,
        len: usize,
        cap: usize,
    }

    impl<T: Copy> List<T> {
        const fn new() -> Self {
            List {
                ptr: null_mut(),
                len: 0,
                cap: 0,
            }
        }

        fn get(&self, i: usize) -> Option<T> {
            // SAFETY: entries below `len` are written.
            (i < self.len).then(|| unsafe { *self.ptr.add(i) })
        }

        fn push(&mut self, v: T) {
            if self.len == self.cap {
                let cap = self.cap.saturating_mul(2).max(8);
                let bytes = cap.saturating_mul(core::mem::size_of::<T>());
                // SAFETY: `ptr` is null or a block `realloc` returned.
                let p = unsafe { realloc(self.ptr.cast(), bytes) };
                if p.is_null() {
                    crate::sys::out_of_memory();
                }
                self.ptr = p.cast();
                self.cap = cap;
            }
            // SAFETY: `len < cap`.
            unsafe { self.ptr.add(self.len).write(v) };
            self.len += 1;
        }

        fn remove(&mut self, i: usize) {
            if i >= self.len {
                return;
            }
            // SAFETY: entries `i + 1 .. len` move down one, inside the block.
            unsafe { core::ptr::copy(self.ptr.add(i + 1), self.ptr.add(i), self.len - i - 1) };
            self.len -= 1;
        }

        /// Keeps the entries `keep` says to, in order, in one pass.
        fn retain(&mut self, mut keep: impl FnMut(T) -> bool) {
            let mut kept = 0;
            for i in 0..self.len {
                // SAFETY: `kept <= i < len`, both inside the block.
                unsafe {
                    let v = *self.ptr.add(i);
                    if keep(v) {
                        self.ptr.add(kept).write(v);
                        kept += 1;
                    }
                }
            }
            self.len = kept;
        }

        fn free(&mut self) {
            // SAFETY: null or a block `realloc` returned, freed once.
            unsafe { free(self.ptr.cast()) };
            *self = List::new();
        }
    }

    struct World {
        /// Task 0, which runs on the thread's own stack.
        main: Task,
        /// The tasks not yet ended, in the order spawned: what a decision
        /// scans.
        live: List<*mut Task>,
        running: *mut Task,
        rng: SplitMix64,
        /// The stack of a task that ended, unmapped once another runs.
        zombie: (*mut u8, usize),
        /// The ids the next task and the next channel get.
        next_task: u64,
        next_chan: u64,
        /// The channels with an `after` timer pending, in the order made;
        /// each entry holds a reference to its record.
        timers: List<*mut Chan>,
        /// No listed timer fires before this; `i64::MAX` with none.
        timer_due: i64,
        /// A listed timer's last `Receiver` went since the last walk.
        timer_gone: bool,
        /// Decisions since the poller was last looked at, and the clock
        /// then (design 844, AR-82).
        since_poll: u32,
        last_poll: i64,
    }

    static WORLD: AtomicPtr<World> = AtomicPtr::new(null_mut());

    /// The scheduler's state, made on first use. One thread uses it, and
    /// no reference is held across a switch.
    fn world<'a>() -> &'a mut World {
        let mut w = WORLD.load(Ordering::Relaxed);
        if w.is_null() {
            w = alloc(core::mem::size_of::<World>()).cast();
            // SAFETY: a fresh block the size of a `World`.
            unsafe {
                w.write(World {
                    main: task(null_mut(), null_mut()),
                    live: List::new(),
                    running: null_mut(),
                    rng: SplitMix64::new(crate::seed()),
                    zombie: (null_mut(), 0),
                    next_task: 1,
                    next_chan: 0,
                    timers: List::new(),
                    timer_due: i64::MAX,
                    timer_gone: false,
                    since_poll: 0,
                    last_poll: 0,
                });
                (*w).running = &raw mut (*w).main;
                (*w).main.state = State::Running;
                (*w).live.push((*w).running);
            }
            WORLD.store(w, Ordering::Relaxed);
        }
        // SAFETY: see above.
        unsafe { &mut *w }
    }

    /// A task record in `group`, its scope a child of `parent`.
    fn task(parent: *mut Scope, group: *mut Group) -> Task {
        Task {
            scope: Scope::child(parent),
            state: State::Ready,
            waits_in: null_mut(),
            runs_in: null_mut(),
            group,
            sp: null_mut(),
            stack: null_mut(),
            stack_len: 0,
            regs: Regs::EMPTY,
            entry: None,
            func: null_mut(),
            env: null_mut(),
            slot: null_mut(),
            size: 0,
            drop: None,
            outcome: Outcome::Running,
            settled: false,
            id: 0,
            spawned: -1,
            at: -1,
            wait: Wait::None,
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
    pub(crate) fn blocked(mut s: *mut Scope) -> bool {
        let now = cap::agl_rt_clock_now();
        let mut hit = false;
        // SAFETY: scopes outlive the calls made through them.
        unsafe {
            while !s.is_null() {
                if (*s).has_deadline && (*s).deadline <= now {
                    (*s).cancelled = true;
                }
                hit |= (*s).cancelled;
                s = if (*s).shield { null_mut() } else { (*s).parent };
            }
        }
        hit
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
                cancelled: false,
                has_deadline: deadline.is_some(),
                shield,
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
        deadline(s).is_some_and(|d| d <= now) || unsafe { s.as_ref() }.is_some_and(|s| s.cancelled)
    }

    fn done(t: *mut Task) -> bool {
        // SAFETY: a task record lives until it is joined or its group
        // ends, and only its group's end or its joiner waits on it.
        unsafe { (*t).state == State::Done }
    }

    /// Cancels task `t`'s scope: `Task.cancel`, the end of its group's
    /// body, a `join` whose waiting scope is cancelled (BK-48). Whether it
    /// was not cancelled before.
    fn cancel_task(t: *mut Task) -> bool {
        // SAFETY: a task record lives until its group ends, and only its
        // group, its joiner or its holder cancels it.
        unsafe { !core::mem::replace(&mut (*t).scope.cancelled, true) }
    }

    fn all_done(g: *mut Group) -> bool {
        // SAFETY: a group record lives until its end returns.
        let tasks = unsafe { &(*g).tasks };
        // SAFETY: a group's tasks are records.
        super::group_done(
            (0..tasks.len)
                .filter_map(|i| tasks.get(i))
                .map(|t| unsafe { (*t).state }),
        )
    }

    fn ended_in(g: *mut Group) -> usize {
        // SAFETY: as in `all_done`.
        unsafe { (*g).ended }
    }

    /// The live tasks, as a decision scans them.
    impl Tasks for List<*mut Task> {
        type Task = *mut Task;
        type Group = *mut Group;

        fn len(&self) -> usize {
            self.len
        }

        fn state(&self, i: usize) -> Option<State> {
            // SAFETY: live tasks are records.
            self.get(i).map(|t| unsafe { (*t).state })
        }

        fn set_ready(&mut self, i: usize) {
            if let Some(t) = self.get(i) {
                // SAFETY: as above.
                unsafe { (*t).state = State::Ready };
            }
        }

        fn cancelled(&self, i: usize) -> bool {
            // SAFETY: as above.
            self.get(i)
                .is_some_and(|t| blocked(unsafe { (*t).waits_in }))
        }

        fn done(&self, t: *mut Task) -> bool {
            done(t)
        }

        fn forward(&mut self, t: *mut Task) -> bool {
            cancel_task(t)
        }

        fn all_done(&self, g: *mut Group) -> bool {
            all_done(g)
        }

        fn ended_in(&self, g: *mut Group) -> usize {
            ended_in(g)
        }

        fn chan_ready(&self, i: usize) -> bool {
            // SAFETY: as above.
            let Some((wait, scope)) = self.get(i).map(|t| unsafe { ((*t).wait, (*t).waits_in) })
            else {
                return false;
            };
            // SAFETY: a waiter's channels are held by its ends.
            let ch = |c: *mut Chan| unsafe { &*c };
            match wait {
                Wait::None => false,
                Wait::Recv(c) => blocked(scope) || ch(c).recv_ready(),
                Wait::Send(c) => blocked(scope) || ch(c).send_ready(),
                Wait::Select(a, n) => chan::arms(a, n)
                    .iter()
                    .any(|arm| chan::arm_ready(arm, |s| blocked(s.cast()))),
                // NS-8: the backlog has no sender, so only a queued
                // connection readies an accept.
                Wait::Net(NetWait::Accept, c) => blocked(scope) || ch(c).queued() > 0,
                Wait::Net(NetWait::Read | NetWait::Http, c) => blocked(scope) || ch(c).recv_ready(),
                Wait::Host(h) => {
                    blocked(scope) || crate::poll::existing().is_some_and(|p| p.host_ready(h))
                }
            }
        }
    }

    /// Whether a live task waits on the host: only then does a decision
    /// look at the poller (design 844). False at once while none was made.
    fn host_waits() -> bool {
        if crate::poll::existing().is_none() {
            return false;
        }
        let live = &world().live;
        (0..live.len).filter_map(|i| live.get(i)).any(|t| {
            // SAFETY: live tasks are records.
            unsafe { matches!(((*t).state, (*t).wait), (State::Chan, Wait::Host(_))) }
        })
    }

    /// Waits on the poller until it reports something or the clock
    /// reaches `until` (no bound with `None`). A failed wait marks the
    /// poller broken, which wakes every host waiter.
    fn wait_host(until: Option<i64>) {
        let Some(p) = crate::poll::existing() else {
            return;
        };
        let left = until.map(|t| t.saturating_sub(cap::agl_rt_clock_now()).max(0));
        if !p.broken && !p.wait(left) {
            p.broken = true;
        }
    }

    /// While a task waits on the host and others are ready, the poller is
    /// looked at once this many decisions or this many nanoseconds have
    /// passed since the last look, whichever comes first, so a host wait
    /// that became ready is seen within 32 switches or about 1 ms, the
    /// switch running then included (AR-82).
    const POLL_EVERY: u32 = 32;
    const POLL_GAP: i64 = 1_000_000;

    /// Looks at the poller without waiting.
    fn poll_now(now: i64) {
        let w = world();
        w.since_poll = 0;
        w.last_poll = now;
        wait_host(Some(0));
    }

    /// One scheduling decision (`World::decide`): the next task to run.
    /// With none ready it sleeps to the earliest wake; with none pending
    /// every task waits for another, which no program this backend
    /// compiles can reach. While a task waits on the host, the idle step
    /// waits on the poller, bounded by the next wake, instead (design
    /// 844); while tasks are ready the poller is looked at without
    /// waiting once [`POLL_EVERY`] decisions or [`POLL_GAP`] have passed,
    /// not at each decision, since each look is a system call and every
    /// I/O call is a decision (AR-82).
    fn decide() -> *mut Task {
        loop {
            let mut now = cap::agl_rt_clock_now();
            let due = {
                let w = world();
                w.since_poll = w.since_poll.saturating_add(1);
                w.since_poll >= POLL_EVERY || now.saturating_sub(w.last_poll) >= POLL_GAP
            };
            if due && host_waits() {
                poll_now(now);
                now = cap::agl_rt_clock_now();
            }
            fire_timers(now);
            let w = world();
            // A decision leaves the timers alone: the earliest is looked
            // for only when no task can run.
            match super::decide(&mut w.live, now, &mut w.rng) {
                Next::Run(i, n) => match w.live.get(i) {
                    Some(t) => {
                        if n > 1 && crate::simulated() {
                            trace_decision(&w.live, now, t);
                        }
                        return t;
                    }
                    None => internal(b"a decision picked no task"),
                },
                // The host waiters are looked at again: what ran since
                // the round began may have left none, and then a stuck
                // round is a deadlock.
                Next::Wait(t) if host_waits() => {
                    world().since_poll = 0;
                    world().last_poll = now;
                    wait_host(Some(next_timer(now).map_or(t, |x| x.min(t))));
                }
                Next::Wait(t) => cap::sleep_until(next_timer(now).map_or(t, |x| x.min(t))),
                Next::Stuck if host_waits() => {
                    world().since_poll = 0;
                    world().last_poll = now;
                    wait_host(next_timer(now));
                }
                Next::Stuck => match next_timer(now) {
                    Some(t) => cap::sleep_until(t),
                    None => deadlock(),
                },
            }
        }
    }

    /// Records the decision at `now` that picked `ran` among the ready
    /// tasks of `live`, which drew: [`super::decide`] found two or more
    /// (design 715, "The trace").
    fn trace_decision(live: &List<*mut Task>, now: i64, ran: *mut Task) {
        // SAFETY: live tasks are records.
        let id = |t: *mut Task| unsafe { (*t).id };
        let ready = (0..live.len)
            .filter_map(|i| live.get(i))
            // SAFETY: as above.
            .filter(|t| matches!(unsafe { (**t).state }, State::Ready))
            .map(id);
        crate::trace::task(since_epoch(now), ready, id(ran));
    }

    /// `now` as nanoseconds since the simulated clock's start.
    pub(crate) fn since_epoch(now: i64) -> u64 {
        now.saturating_sub(cap::EPOCH).max(0).cast_unsigned()
    }

    /// Delivers each due `after` timer in the order made, dropping one
    /// whose `Receiver` is gone (`World::fire_timers`; TK-4, TK-18).
    /// The list is walked only when a timer may be due or one's
    /// `Receiver` went: otherwise each entry would stay as it is.
    fn fire_timers(now: i64) {
        let w = world();
        if now < w.timer_due && !w.timer_gone {
            return;
        }
        let mut due = i64::MAX;
        w.timers.retain(|c| {
            let keep = chan::fire(c, now);
            if keep {
                due = chan::timer_after(c, now).map_or(due, |t| due.min(t));
            } else {
                chan::unhold(c);
            }
            keep
        });
        w.timer_due = due;
        w.timer_gone = false;
    }

    /// The last `Receiver` of a channel with a pending timer went: the
    /// next decision drops the timer (TK-18).
    pub(crate) fn timer_gone() {
        world().timer_gone = true;
    }

    /// The earliest instant after `now` at which something pending
    /// happens, besides a sleeper's wake (`agl-interp` `next_timer`): an
    /// `after` timer that can be seen, or a deadline over a blocked task's
    /// scope or a waiting `select` arm's, up to a shield.
    fn next_timer(now: i64) -> Option<i64> {
        let w = world();
        let timers = &w.timers;
        let mut best = (0..timers.len)
            .filter_map(|i| timers.get(i))
            .filter_map(|c| chan::timer_after(c, now))
            .min();
        let mut offer = |t: Option<i64>| {
            if let Some(t) = t.filter(|t| *t > now) {
                best = Some(best.map_or(t, |b| b.min(t)));
            }
        };
        for i in 0..w.live.len {
            let Some(t) = w.live.get(i) else { continue };
            // SAFETY: live tasks are records; a waiting select's arms
            // live in its frame.
            let (state, waits_in, wait) = unsafe { ((*t).state, (*t).waits_in, (*t).wait) };
            if matches!(state, State::Ready | State::Running | State::Done) {
                continue;
            }
            offer(deadline(waits_in));
            if let Wait::Select(a, n) = wait {
                for arm in chan::arms(a, n) {
                    offer(deadline(chan::arm_scope(arm).cast()));
                }
            }
        }
        best
    }

    /// No task can run and nothing is pending (DOC-SPEC 11 Scheduling;
    /// TK-9, BK-37): the report `agl run` writes, one line per blocked
    /// task in id order, then exit 101 at once, nothing unwound.
    fn deadlock() -> ! {
        let w = world();
        let mut put = |b: &[u8]| err(b);
        put(crate::sys::loc(w.main.at));
        put(b": deadlock: no task can run\n");
        for i in 0..w.live.len {
            let Some(t) = w.live.get(i) else { continue };
            // SAFETY: live tasks are records; a joined task's and a
            // group's live while waited for.
            unsafe {
                let state = (*t).state;
                if matches!(state, State::Ready | State::Running | State::Done) {
                    continue;
                }
                put(b"  ");
                super::write_who((*t).id, crate::sys::loc((*t).spawned), &mut put);
                put(b" waits at ");
                put(crate::sys::loc((*t).at));
                put(b" ");
                let joined = match state {
                    State::Join(j) => (*j).id,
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

    /// A fresh channel id.
    pub(crate) fn new_chan_id() -> u64 {
        let w = world();
        let id = w.next_chan;
        w.next_chan += 1;
        id
    }

    /// Lists pending timer `c`, whose reference the list now holds.
    pub(crate) fn add_timer(c: *mut Chan) {
        let w = world();
        w.timers.push(c);
        // SAFETY: the list now holds the record.
        if let Some(t) = unsafe { (*c).timer } {
            w.timer_due = w.timer_due.min(t);
        }
    }

    /// `main` returned: the timers still pending never fire, and the list
    /// lets go of their channels.
    pub(crate) fn drop_timers() {
        let mut timers = core::mem::replace(&mut world().timers, List::new());
        for i in 0..timers.len {
            if let Some(c) = timers.get(i) {
                chan::unhold(c);
            }
        }
        timers.free();
    }

    /// One draw among `n` ready choices (TK-16): none below 2.
    pub(crate) fn draw(n: usize) -> usize {
        if n < 2 { 0 } else { world().rng.index(n) }
    }

    /// The running task blocks on channels in `wait` through `scope`, at
    /// `site`, until a decision picks it again.
    pub(crate) fn block(wait: Wait, scope: *mut Scope, site: i32) {
        let me = world().running;
        // SAFETY: the running task's record.
        unsafe {
            (*me).wait = wait;
            (*me).at = site;
        }
        pause(State::Chan, scope);
        // SAFETY: as above.
        unsafe { (*me).wait = Wait::None };
    }

    /// Unmaps the stack of a task that ended, now that it no longer runs.
    fn reap() {
        let w = world();
        let (p, len) = core::mem::replace(&mut w.zombie, (null_mut(), 0));
        if !p.is_null() && !super::unmap_stack(p, len) {
            internal(b"a task's stack could not be unmapped");
        }
    }

    /// Runs `next` in place of `me`, which is ready or blocked; returns
    /// when `me` is picked again.
    fn switch_to(me: *mut Task, next: *mut Task) {
        if next == me {
            // SAFETY: `me` is the running task's record.
            unsafe { (*me).state = State::Running };
            return;
        }
        // SAFETY: `me` and `next` are live records; `next.sp` was saved by
        // `switch` or made by `init_stack`.
        unsafe {
            (*me).regs = Regs::save();
            (*next).regs.load();
            (*next).state = State::Running;
            world().running = next;
            arch::switch(&raw mut (*me).sp, (*next).sp);
        }
        reap();
    }

    /// The running task, after a decision: waits in `state` (or stays
    /// ready) while the task picked runs.
    fn pause(state: State, waits_in: *mut Scope) {
        let me = world().running;
        // SAFETY: the running task's record.
        unsafe {
            (*me).state = state;
            (*me).waits_in = waits_in;
        }
        let next = decide();
        switch_to(me, next);
    }

    /// A switch point where the running task could go on (TK-3). With no
    /// other task alive the decision is the running task, unseen.
    pub(crate) fn yield_now() {
        if world().live.len > 1 {
            pause(State::Ready, null_mut());
        } else {
            // The decision `agl run` makes here still fires timers.
            fire_timers(cap::agl_rt_clock_now());
        }
    }

    /// The running task's preemption flag (GT-3), which a loop with no
    /// switch point loads once per strip of at most 4096 passes. One
    /// worker runs one task at a time, so the worker's flag is the running
    /// task's. Nothing sets it under M:1 (ruling #728): a yield there would
    /// reorder output against `agl run`.
    // reason: the symbol name emitted code links against.
    #[allow(non_upper_case_globals)]
    #[unsafe(no_mangle)]
    pub static agl_rt_preempt_flag: AtomicU8 = AtomicU8::new(0);

    /// A loop's strip check found the flag set: clears it and yields, a
    /// switch point no program can see (DOC-SPEC 11 Scheduling).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_preempt() {
        agl_rt_preempt_flag.store(0, Ordering::Relaxed);
        yield_now();
    }

    /// `main`'s `Io`: the root scope.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_root() -> *mut Scope {
        &raw mut world().main.scope
    }

    /// The switch point of a blocking call through `scope` (`Console`,
    /// `checkpoint`): true when the call then gives `Err(Cancelled)`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_io_point(scope: *mut Scope) -> bool {
        yield_now();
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
        yield_now();
        loop {
            if let Some(code) = super::sleep_check(blocked(scope), cap::agl_rt_clock_now(), wake) {
                return code;
            }
            pause(State::Sleep(wake), scope);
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
                tasks: List::new(),
                ended: 0,
                failure: null_mut(),
                opened: site,
            });
        }
        g
    }

    /// The end of group `g` (DOC-SPEC 11 rules 4 and 5): after a body that
    /// returned, every task not joined or cancelled is cancelled; after
    /// one that trapped, the group is. Then it waits for every task,
    /// releases each value nobody joined (TK-10) and frees the group.
    /// True when the body returned and a task trapped: that trap's report
    /// is now the running task's, which the caller raises (TK-7).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_group_end(g: *mut Group, trapped: i32) -> bool {
        let trapped = trapped != 0;
        // SAFETY: `g` is the open group's record, freed only here.
        unsafe {
            if trapped {
                (*g).scope.cancelled = true;
            } else {
                for i in 0..(*g).tasks.len {
                    if let Some(t) = (*g).tasks.get(i)
                        && !(*t).settled
                    {
                        cancel_task(t);
                    }
                }
            }
            while !all_done(g) {
                (*world().running).at = (*g).opened;
                // It waits in the scope the group was opened through,
                // whose deadline the clock may stop at.
                pause(State::GroupEnd(g), (*g).scope.parent);
            }
            for i in 0..(*g).tasks.len {
                if let Some(t) = (*g).tasks.get(i)
                    && (*t).outcome == Outcome::Value
                {
                    (*t).outcome = Outcome::Taken;
                    if let Some(d) = (*t).drop {
                        d((*t).slot);
                    }
                }
            }
            let failure = (*g).failure;
            let raise = !trapped && !failure.is_null();
            if raise {
                (*failure).regs.move_report();
            }
            for i in 0..(*g).tasks.len {
                if let Some(t) = (*g).tasks.get(i) {
                    (*t).regs.drop_report();
                    free((*t).slot);
                    free(t.cast());
                }
            }
            (*g).tasks.free();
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
        let size = usize::try_from(size).unwrap_or(0);
        let t = new_task(g, entry, func, env, size, drop, site);
        if !t.is_null() {
            // The environment crosses to the task (GT-8).
            crate::count::cross_env(env);
        }
        t
    }

    /// `net.serve`'s task for one connection (design 736): as
    /// [`agl_rt_spawn`] of a `()` body, its slot holding `conn`, which the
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
        let t = agl_rt_spawn(g, entry, func, env, 8, None, site);
        if !t.is_null() {
            // SAFETY: a fresh record with an 8-byte slot.
            unsafe { (*t).slot.cast::<*mut u8>().write(conn) };
        }
        t
    }

    /// A ready task in `g` running `entry(task, func, env, slot)` with a
    /// `size`-byte slot, `drop` releasing a value left in it; null, with
    /// the `OutOfMemory` report at `site` written, when it cannot start.
    fn new_task(
        g: *mut Group,
        entry: Entry,
        func: *mut u8,
        env: *mut u8,
        size: usize,
        drop: Drop,
        site: i32,
    ) -> *mut Task {
        let w = world();
        // SAFETY: a constant the emitted module defines.
        let len = stack_size(unsafe { agl_stack_bytes });
        // SAFETY: a constant the emitted module defines.
        let heap = usize::try_from(unsafe { agl_heap_bytes }).unwrap_or(0);
        let stack = match super::admit(w.live.len, len, heap) {
            Ok(p) => p,
            Err(why) => {
                let mut text = [0u8; 64];
                let msg: &[u8] = match why {
                    super::Refused::Heap => super::heap_passed(heap, &mut text),
                    super::Refused::Map => b"could not start a task",
                };
                trap_with(b"OutOfMemory", msg, site);
                return null_mut();
            }
        };
        let t: *mut Task = alloc(core::mem::size_of::<Task>()).cast();
        // SAFETY: a fresh record and a fresh stack of `len` bytes.
        unsafe {
            t.write(task(&raw mut (*g).scope, g));
            (*t).stack = stack;
            (*t).stack_len = len;
            (*t).entry = Some(entry);
            (*t).func = func;
            (*t).env = env;
            (*t).slot = alloc(size);
            (*t).size = size;
            (*t).drop = drop;
            (*t).sp = arch::init_stack(stack.add(len), start, t.cast());
            (*t).id = w.next_task;
            (*t).spawned = site;
            w.next_task += 1;
            (*g).tasks.push(t);
        }
        w.live.push(t);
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
        // SAFETY: `g` is the record opened above, freed at the end; its
        // tasks are records until then, each slot `item.max(size)` bytes;
        // `items` holds `n` items and `out` room for `n` results.
        let failed = unsafe {
            loop {
                while !oom
                    && (*g).failure.is_null()
                    && (*g).tasks.len.saturating_sub((*g).ended) < limit
                    && next < n
                {
                    let t = new_task(g, entry, func, env, item.max(size), drop, site);
                    if t.is_null() {
                        oom = true;
                        (*g).scope.cancelled = true;
                        break;
                    }
                    core::ptr::copy_nonoverlapping(items.add(next * item), (*t).slot, item);
                    next += 1;
                }
                if oom {
                    // As `agl-interp`'s `each` after a failed start: the
                    // group's end, one wait for every body (BK-42).
                    while !all_done(g) {
                        (*world().running).at = (*g).opened;
                        pause(State::GroupEnd(g), (*g).scope.parent);
                    }
                    break;
                }
                let seen = (*g).ended;
                // Above, `next < n` with no failure stops only at `limit`.
                if (*g).tasks.len == seen && (oom || !(*g).failure.is_null() || next == n) {
                    break;
                }
                (*world().running).at = site;
                pause(State::AnyDone(g, seen), io);
            }
            let failure = (*g).failure;
            let failed = oom || !failure.is_null();
            // Every body has ended; task `k` ran item `k`.
            for k in 0..(*g).tasks.len {
                let Some(t) = (*g).tasks.get(k) else { continue };
                if (*t).outcome == Outcome::Value {
                    if failed {
                        if let Some(d) = drop {
                            d((*t).slot);
                        }
                    } else {
                        core::ptr::copy_nonoverlapping((*t).slot, out.add(k * size), size);
                    }
                }
                if !oom && t == failure {
                    (*t).regs.move_report();
                }
                (*t).regs.drop_report();
                free((*t).slot);
                free(t.cast());
            }
            (*g).tasks.free();
            free(g.cast());
            failed
        };
        crate::count::agl_rt_release_env(env);
        i32::from(failed)
    }

    /// The first code a spawned task runs, on its own stack.
    extern "C" fn start(arg: *mut u8) -> ! {
        reap();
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
    /// kept for `join` and the group's end (`Interp::finish`). A trap
    /// cancels the group at once and is its failure if the first.
    fn finish(t: *mut Task, trapped: bool) -> ! {
        let w = world();
        // SAFETY: the running task's record and its group's.
        unsafe {
            let mut regs = Regs::save();
            regs.drop_stack();
            (*t).regs = regs;
            if trapped {
                (*t).outcome = Outcome::Failed;
                let g = (*t).group;
                if (*g).failure.is_null() {
                    (*g).failure = t;
                }
                (*g).scope.cancelled = true;
            } else {
                (*t).outcome = Outcome::Value;
            }
            (*t).state = State::Done;
            (*(*t).group).ended += 1;
            if let Some(at) = (0..w.live.len).find(|i| w.live.get(*i) == Some(t)) {
                w.live.remove(at);
            }
            w.zombie = ((*t).stack, (*t).stack_len);
            (*t).stack = null_mut();
        }
        let next = decide();
        let mut gone = null_mut();
        // SAFETY: `next` is a live record whose `sp` was saved or made.
        unsafe {
            (*next).regs.load();
            (*next).state = State::Running;
            world().running = next;
            arch::switch(&raw mut gone, (*next).sp);
        }
        internal(b"an ended task ran again")
    }

    /// `task.join()` (DOC-SPEC 11 rule 3): a switch point, then a wait for
    /// the task. 0 when its value is moved to `out`; 1 when it trapped,
    /// whose report is now the running task's and which the caller raises
    /// (TK-6). The join takes the handle, so the task's record and slot
    /// are freed and its group forgets it.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_join(t: *mut Task, out: *mut u8, site: i32) -> i32 {
        yield_now();
        // SAFETY: a handle names a record until it is joined or its group
        // ends; `out` holds the task's `size`-byte value.
        unsafe {
            while !done(t) {
                let me = world().running;
                (*me).at = site;
                // It waits in the scope it runs in, whose deadline the
                // clock may stop at and whose cancellation it forwards
                // (BK-48): a `within` literal may capture the task.
                pause(State::Join(t), running_scope());
            }
            let code = match (*t).outcome {
                Outcome::Value => {
                    core::ptr::copy_nonoverlapping((*t).slot, out, (*t).size);
                    0
                }
                Outcome::Failed => {
                    (*t).regs.move_report();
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
            let tasks = &mut (*g).tasks;
            if let Some(at) = (0..tasks.len).find(|i| tasks.get(*i) == Some(t)) {
                tasks.remove(at);
                (*g).ended = (*g).ended.saturating_sub(1);
            }
            (*t).regs.drop_report();
            free((*t).slot);
            free(t.cast());
            code
        }
    }

    /// The scope the running task runs in (TK-3, BK-48): its innermost
    /// `group`, `within`, `shielded` or `isolate` body's, else its own.
    pub(crate) fn running_scope() -> *mut Scope {
        let me = world().running;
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
        let me = world().running;
        // SAFETY: the running task's record.
        unsafe { core::mem::replace(&mut (*me).runs_in, s) }
    }

    /// Restores the scope [`agl_rt_enter`] gave.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_leave(s: *mut Scope) {
        let me = world().running;
        // SAFETY: the running task's record.
        unsafe { (*me).runs_in = s };
    }

    /// `task.cancel()`: cancels the task's scope; the group's end still
    /// waits for it.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_cancel(t: *mut Task) {
        cancel_task(t);
        // SAFETY: a cancelled task's record lives until its group ends.
        unsafe { (*t).settled = true };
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

    /// Task states by id, the scope each sleeps in cancelled or not, and
    /// the group each is in; `Join` and `GroupEnd` name ids.
    struct Fake {
        states: Vec<State<usize, usize>>,
        cancelled: Vec<bool>,
        groups: Vec<usize>,
    }

    impl Fake {
        fn new(states: &[State<usize, usize>]) -> Fake {
            Fake {
                states: states.to_vec(),
                cancelled: vec![false; states.len()],
                groups: vec![0; states.len()],
            }
        }
    }

    impl Tasks for Fake {
        type Task = usize;
        type Group = usize;

        fn len(&self) -> usize {
            self.states.len()
        }

        fn state(&self, i: usize) -> Option<State<usize, usize>> {
            self.states.get(i).copied()
        }

        fn set_ready(&mut self, i: usize) {
            self.states[i] = State::Ready;
        }

        fn cancelled(&self, i: usize) -> bool {
            self.cancelled[i]
        }

        fn done(&self, t: usize) -> bool {
            self.states[t] == State::Done
        }

        /// A task's own scope is the one it waits in.
        fn forward(&mut self, t: usize) -> bool {
            !std::mem::replace(&mut self.cancelled[t], true)
        }

        /// The tasks of group `g` are those in it, less the one ending it.
        /// A channel waiter here goes on when its scope is cancelled.
        fn chan_ready(&self, i: usize) -> bool {
            self.cancelled[i]
        }

        fn ended_in(&self, g: usize) -> usize {
            (0..self.len())
                .filter(|i| self.groups[*i] == g && self.states[*i] == State::Done)
                .count()
        }

        fn all_done(&self, g: usize) -> bool {
            group_done(
                (0..self.len())
                    .filter(|i| self.groups[*i] == g)
                    .map(|i| self.states[i])
                    .filter(|s| *s != State::GroupEnd(g)),
            )
        }
    }

    #[test]
    fn a_group_s_end_goes_on_once_every_task_not_joined_has_ended() {
        let ended = |tasks: &[State<usize, usize>]| group_done(tasks.iter().copied());
        assert!(ended(&[]), "every task joined");
        assert!(ended(&[Done, Done]));
        assert!(!ended(&[Done, Running]));
        assert!(!ended(&[Sleep(1), Done]));
        assert!(!ended(&[Done, Join(0)]));
        assert!(!ended(&[Ready]));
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
    fn a_task_whose_stack_cannot_be_mapped_cannot_start() {
        let refused = usize::MAX & !0xFFFF;
        let heap = 4 << 20;
        assert_eq!(admit(1, refused, heap), Err(Refused::Map));
        assert_eq!(map_stack(4096), None, "smaller than its guard");
        // 4 MiB holds 204 charges: 203 tasks start, each leaving one free.
        assert_eq!(admit(204, 1 << 20, heap), Err(Refused::Heap));
        let len = 1 << 20;
        let p = admit(203, len, heap).expect("a stack");
        // SAFETY: the top page is writable; the guard is the bottom 64 KiB.
        unsafe { p.add(len - 8).write(1) };
        assert!(unmap_stack(p, len));
    }
}
