//! Reference counts (DOC-SPEC 10, rules 1 to 3; design 714): every
//! counted object starts with an `i64` count, which a long string's buffer
//! alone keeps in its second word ([`text_buf`]). Bit 63 marks storage that
//! has crossed tasks, whose count ops are atomic (GT-7, design 711); bit
//! 62 marks a static object, which retain and release skip (BK-19).
//!
//! A release that drops the last owner does not free at once: the object
//! and its drop function go on a worklist that the outermost release
//! drains, drop then free, so a long chain frees in constant stack
//! (BK-21). The counters behind `AGL_RT_STATS` live here (BK-20): `live`
//! objects, `copies` made because a buffer or node was shared, every
//! `alloc`, the `tables` of long strings' positions (`positions`), which are
//! live objects but no `alloc`, and the `tasks` whose records are held, with
//! their peak (design 926). With the stats on, a freed object is quarantined: held
//! back, its count poisoned. A retain or release of it is a count error
//! until the quarantine is full and lets it go; after that it may go unseen.
//!
//! The runtime of a plain `agl build` (`agl_counts`) also keeps a [`ledger`]
//! for each task and one for the program, checked as each ends (design 940, PR 4).
//! It always quarantines, but few objects when the stats are off.

use crate::worker::{self, Worker, worker};
use crate::{pool, positions, races, sys};
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicUsize, Ordering};

/// The count bit of a static object.
pub(crate) const STATIC: i64 = 1 << 62;

/// The count bit of storage that has crossed tasks (GT-7): its count
/// operations are atomic.
pub(crate) const SHARED: i64 = i64::MIN;

/// Both top bits: plain, static, shared, or (both set) the poison.
const TOP: i64 = SHARED | STATIC;

/// The owners in a count word.
const OWNERS: i64 = !TOP;

/// The count a quarantined object is left with: both top bits set, which
/// no live object has.
const POISON: i64 = -0x0DEA_D000;

/// Releases what an object holds, before it is freed.
pub(crate) type Drop = Option<extern "C" fn(*mut u8)>;

/// What each worker has of its own here (design 997, choice 5). Nothing
/// switches tasks while a release or a crossing walk is under way.
pub(crate) struct Own {
    allocs: Tally,
    /// Objects made that are no `alloc`: tables of positions.
    apart: Tally,
    /// Objects freed, whichever worker made them.
    frees: Tally,
    copies: Tally,
    /// The worklist of objects whose last owner went, and whether a release
    /// is going through it.
    work: Stack<Item>,
    draining: AtomicBool,
    /// Whether a crossing walk is running: [`release`] reaches instead.
    visiting: AtomicBool,
    /// Whether the object being walked marks all it reaches.
    whole: AtomicBool,
    /// The objects a crossing walk reached and has yet to walk.
    marks: Stack<Mark>,
    freed: Quarantine,
}

impl Own {
    pub(crate) const fn new() -> Own {
        Own {
            allocs: Tally::new(),
            apart: Tally::new(),
            frees: Tally::new(),
            copies: Tally::new(),
            work: Stack::new(),
            draining: AtomicBool::new(false),
            visiting: AtomicBool::new(false),
            whole: AtomicBool::new(false),
            marks: Stack::new(),
            freed: Quarantine::new(),
        }
    }
}

/// A count that one worker keeps and that is summed over all of them.
struct Tally(AtomicI64);

impl Tally {
    const fn new() -> Tally {
        Tally(AtomicI64::new(0))
    }

    /// One more. No other worker stores it, so nothing comes between.
    #[inline(always)]
    fn up(&self) {
        self.0
            .store(self.0.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
    }

    fn sum(of: impl Fn(&Own) -> &Tally) -> i64 {
        worker::all()
            .map(|w| of(&w.counts).0.load(Ordering::Relaxed))
            .sum()
    }
}

static TASKS: AtomicI64 = AtomicI64::new(0);
static TASKS_PEAK: AtomicI64 = AtomicI64::new(0);
static VIEWS: AtomicI64 = AtomicI64::new(0);
static VIEWS_PEAK: AtomicI64 = AtomicI64::new(0);
static TABLES: AtomicI64 = AtomicI64::new(0);
static CHECKED: AtomicBool = AtomicBool::new(false);

/// Whose each counted object is (DOC-SPEC 15, "Memory safety is a property
/// of the runtime", requirement 4; design 940, MS-3): the task's that made
/// it, until another task may reach it, and from then on the program's. A
/// ledger is how many objects are its owner's, and must be zero when the
/// owner ends. An object names its ledger in a head before its count word.
#[cfg(all(agl_counts, not(test)))]
pub(crate) mod ledger {
    use crate::sys::err;
    use core::sync::atomic::{AtomicI64, AtomicPtr, Ordering};

    pub(super) const ON: bool = true;

    /// The bytes of the head, which keep the alignment of the block.
    pub(super) const HEAD: usize = 16;

    /// How many counted objects belong to a task, or to the program.
    pub(crate) struct Ledger(AtomicI64);

    /// The program's: what two tasks may reach, or what outlives its task.
    pub(crate) static PROGRAM: Ledger = Ledger::new();

    impl Ledger {
        pub(crate) const fn new() -> Ledger {
            Ledger(AtomicI64::new(0))
        }

        /// The ledger's owner has ended: if a value is still its, says so,
        /// `who` first, and ends the program with status 3 (MS-9).
        /// `before` writes what must come before that line.
        pub(crate) fn check(&self, before: impl FnOnce(), who: impl FnOnce()) {
            let n = self.0.load(Ordering::Relaxed);
            if n == 0 {
                return;
            }
            before();
            err(b"agl: count error: ");
            who();
            err(b" ended with ");
            crate::sched::number(n.unsigned_abs(), &mut err);
            err(if n == 1 { b" value" } else { b" values" });
            err(b" not released\n");
            crate::sys::die(3)
        }
    }

    /// The ledger that object `p` names.
    fn named<'a>(p: *mut u8) -> &'a AtomicPtr<Ledger> {
        // SAFETY: callers pass an object `enter` gave, after its head.
        unsafe { AtomicPtr::from_ptr(block(p).cast()) }
    }

    /// Adds `n` to the ledger at `l`.
    fn add(l: *const Ledger, n: i64) {
        // SAFETY: the program's, or that in the head of a live task: it
        // ends with no object that names it.
        unsafe { (*l).0.fetch_add(n, Ordering::Relaxed) };
    }

    /// The new object in `block`, the running task's.
    pub(super) fn enter(block: *mut u8) -> *mut u8 {
        // SAFETY: a fresh block of the head and the object.
        let p = unsafe { block.add(HEAD) };
        let l = &raw const crate::head::head().ledger;
        named(p).store(l.cast_mut(), Ordering::Relaxed);
        add(l, 1);
        p
    }

    /// Object `p` is freed.
    pub(super) fn leave(p: *mut u8) {
        add(named(p).load(Ordering::Relaxed), -1);
    }

    /// Another task may reach live object `p`, or it outlives its task: it
    /// is the program's from now on.
    pub(crate) fn to_program(p: *mut u8) {
        leave(p);
        named(p).store((&raw const PROGRAM).cast_mut(), Ordering::Relaxed);
        add(&raw const PROGRAM, 1);
    }

    /// The block that holds object `p`.
    pub(crate) fn block(p: *mut u8) -> *mut u8 {
        super::start(p).wrapping_sub(HEAD)
    }
}

/// No ledger: an object is its block, and nothing is counted.
#[cfg(not(all(agl_counts, not(test))))]
pub(crate) mod ledger {
    pub(super) const ON: bool = false;

    pub(super) const HEAD: usize = 0;

    #[inline(always)]
    pub(super) fn enter(block: *mut u8) -> *mut u8 {
        block
    }

    #[inline(always)]
    pub(super) fn leave(_p: *mut u8) {}

    #[inline(always)]
    pub(crate) fn to_program(_p: *mut u8) {}

    #[cfg(any(agl_sanitize_thread, agl_sanitize_bug))]
    pub(crate) fn block(p: *mut u8) -> *mut u8 {
        super::start(p)
    }
}

/// Whether object `p` is a string buffer with a word before its count
/// ([`text_buf`]): blocks are aligned to 16, and only that count is not.
#[inline(always)]
fn is_long(p: *mut u8) -> bool {
    p.addr() & 8 != 0
}

/// Where what [`new_obj`] gave for object `p` starts.
#[inline(always)]
fn start(p: *mut u8) -> *mut u8 {
    p.map_addr(|a| a & !15)
}

/// The bytes of live object `p` from its count on, as its allocator gave
/// them.
#[cfg(agl_sanitize_thread)]
pub(crate) fn size(p: *mut u8) -> usize {
    let block = ledger::block(p);
    pool::size(block).saturating_sub(p.addr() - block.addr())
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Item {
    obj: *mut u8,
    drop: extern "C" fn(*mut u8),
}

/// Turns on the checked mode: freed objects are quarantined.
pub(crate) fn check() {
    CHECKED.store(true, Ordering::Relaxed);
}

/// The counters `AGL_RT_STATS` writes, each beside its name's place in
/// `lib.rs`'s `STAT_NAMES`: `live`, `copies`, `allocs`, `tasks`,
/// `tasks-peak`, `views-peak`, `fs-live` and `tables`. They are exact once
/// no other worker makes or frees an object.
pub(crate) fn stats() -> [i64; 8] {
    let allocs = Tally::sum(|o| &o.allocs);
    let copies = Tally::sum(|o| &o.copies);
    let live = allocs + Tally::sum(|o| &o.apart) - Tally::sum(|o| &o.frees);
    let [tasks, tasks_peak, views_peak, tables] =
        [&TASKS, &TASKS_PEAK, &VIEWS_PEAK, &TABLES].map(|n| n.load(Ordering::Relaxed));
    let fs_live = crate::sim::fs::blocks::live();
    [
        live, copies, allocs, tasks, tasks_peak, views_peak, fs_live, tables,
    ]
}

/// One more in `now`, whose most yet is `peak`: the most that all workers
/// together had at one time.
// reason: the unit tests build without the scheduler's entry points.
#[cfg_attr(test, allow(dead_code))]
fn one_more(now: &AtomicI64, peak: &AtomicI64) {
    let n = now.fetch_add(1, Ordering::Relaxed) + 1;
    if n > peak.load(Ordering::Relaxed) {
        peak.fetch_max(n, Ordering::Relaxed);
    }
}

/// A narrowed capability was made (`view`).
// reason: as for [`one_more`].
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn view_made() {
    one_more(&VIEWS, &VIEWS_PEAK);
}

/// A narrowed capability was freed.
// reason: as for [`one_more`].
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn view_gone() {
    VIEWS.fetch_sub(1, Ordering::Relaxed);
}

/// A spawned task's record was made.
// reason: as for [`one_more`].
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn task_made() {
    one_more(&TASKS, &TASKS_PEAK);
}

/// A spawned task's record was freed.
// reason: as for [`one_more`].
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn task_gone() {
    TASKS.fetch_sub(1, Ordering::Relaxed);
}

/// A new counted object of `n` bytes; the caller writes its count.
pub(crate) fn new_obj(n: usize) -> *mut u8 {
    let w = worker();
    w.counts.allocs.up();
    made(w, n)
}

/// A new object of `n` bytes, made by worker `w`, which has counted it.
#[inline(always)]
fn made(w: &Worker, n: usize) -> *mut u8 {
    #[cfg(test)]
    held();
    ledger::enter(pool::alloc(&w.heap, n.max(8).saturating_add(ledger::HEAD)))
}

/// A new counted object of `n` bytes that tasks share from the start: one
/// owner, marked, and the program's.
pub(crate) fn new_marked(n: usize) -> *mut u8 {
    share(new_obj(n))
}

/// Marks new object `p`: see [`new_marked`].
fn share(p: *mut u8) -> *mut u8 {
    // SAFETY: a fresh object of at least 8 bytes.
    unsafe { p.cast::<i64>().write(1 | SHARED) };
    ledger::to_program(p);
    p
}

/// A new object of `n` bytes for a table of positions (`positions`), which
/// may outlive the task that makes it. The program did not ask for it, so
/// `allocs`, whose budgets are exact (DOC-SPEC 12), leaves it out (BK-137).
pub(crate) fn new_table(n: usize) -> *mut u8 {
    let w = worker();
    w.counts.apart.up();
    share(made(w, n))
}

/// A table of positions was given to its string.
pub(crate) fn table_made() {
    TABLES.fetch_add(1, Ordering::Relaxed);
}

/// How many tables of positions were given to their strings.
#[cfg(test)]
pub(crate) fn tables() -> i64 {
    TABLES.load(Ordering::Relaxed)
}

/// Notes a copy made because a buffer or node was shared.
pub(crate) fn copied() {
    worker().counts.copies.up();
}

/// Frees object `p`, no string buffer, without dropping what it holds: its
/// last owner went and its contents were moved out or released.
pub(crate) fn free_obj(p: *mut u8) {
    free_by(worker(), p);
}

/// [`free_obj`] by worker `w`.
#[inline(always)]
fn free_by(w: &Worker, p: *mut u8) {
    // A string's goes with its table, by [`agl_rt_str_release`] alone, so
    // that no other object pays for the test.
    if (ledger::ON || cfg!(test)) && is_long(p) {
        sys::count_error();
    }
    gone(w, p, p);
}

/// Frees string buffer `p`, and its table of positions if it has one.
#[inline(always)]
fn free_text(w: &Worker, p: *mut u8) {
    if is_long(p) {
        free_long(w, p);
    } else {
        gone(w, p, p);
    }
}

/// [`free_text`] of a long one. Out of line, so that a short one's needs no
/// stack frame.
#[inline(never)]
fn free_long(w: &Worker, p: *mut u8) {
    positions::freed(p.wrapping_add(8));
    gone(w, p, start(p));
}

/// Object `p`, which starts at `at`, is freed by worker `w`.
#[inline(always)]
fn gone(w: &Worker, p: *mut u8, at: *mut u8) {
    #[cfg(test)]
    held();
    w.counts.frees.up();
    races::freed(p);
    ledger::leave(p);
    let block = at.wrapping_sub(ledger::HEAD);
    // A plain build holds back a few freed objects with the stats off too.
    let checked = CHECKED.load(Ordering::Relaxed);
    // The sanitizer's own quarantine also sees a read of what is freed.
    if (checked || ledger::ON) && !cfg!(agl_sanitize) {
        // SAFETY: `p` is a live object; its count word is dead now.
        unsafe { p.cast::<i64>().write(POISON) };
        hold_back(w, block, checked);
    } else {
        pool::free(&w.heap, block);
    }
}

/// Worker `w`'s quarantine takes `block`. Out of line, so that a free needs
/// no stack frame.
#[cold]
#[inline(never)]
fn hold_back(w: &Worker, block: *mut u8, checked: bool) {
    let (objects, bytes) = if checked {
        (QUARANTINE_OBJECTS, QUARANTINE_BYTES)
    } else {
        (1 << 10, 1 << 20)
    };
    w.counts
        .freed
        .hold_back(&w.heap, block, pool::size(block), objects, bytes);
}

/// How many freed objects the quarantine holds at most, with the stats on.
const QUARANTINE_OBJECTS: usize = 1 << 16;
/// How many bytes it holds at most, with the stats on.
const QUARANTINE_BYTES: usize = 256 << 20;

/// The blocks of the objects that one worker freed last, whoever made them,
/// in a ring: the oldest at `head`, `len` of them, `bytes` in all.
struct Quarantine {
    /// Null until the first is held: most programs run with none.
    ring: AtomicPtr<[AtomicPtr<u8>; QUARANTINE_OBJECTS]>,
    head: AtomicUsize,
    len: AtomicUsize,
    bytes: AtomicUsize,
}

impl Quarantine {
    const fn new() -> Quarantine {
        Quarantine {
            ring: AtomicPtr::new(core::ptr::null_mut()),
            head: AtomicUsize::new(0),
            len: AtomicUsize::new(0),
            bytes: AtomicUsize::new(0),
        }
    }

    /// The ring's slot `at`, counted from any slot's index on.
    fn slot(&self, at: usize) -> &AtomicPtr<u8> {
        let mut ring = self.ring.load(Ordering::Relaxed);
        if ring.is_null() {
            // Not cleared: `len` says which slots hold something.
            ring = sys::alloc(size_of::<[AtomicPtr<u8>; QUARANTINE_OBJECTS]>()).cast();
            self.ring.store(ring, Ordering::Relaxed);
        }
        // SAFETY: a slot of a block that is never freed.
        unsafe { &*ring.cast::<AtomicPtr<u8>>().add(at % QUARANTINE_OBJECTS) }
    }

    /// Holds back from its allocator block `p` of a freed object, `size`
    /// bytes, so that a retain or release of the object finds the poisoned
    /// count. Past `objects` (no more than the ring's length) or `max_bytes`
    /// the oldest block held is really freed, by the worker whose heap is
    /// `h`, so a long run's memory stays bounded.
    fn hold_back(&self, h: &pool::Heap, p: *mut u8, size: usize, objects: usize, max_bytes: usize) {
        let objects = objects.min(QUARANTINE_OBJECTS);
        let mut head = self.head.load(Ordering::Relaxed);
        let mut len = self.len.load(Ordering::Relaxed);
        let mut bytes = self.bytes.load(Ordering::Relaxed);
        while len > 0 && (len >= objects || bytes + size > max_bytes) {
            let old = self.slot(head).load(Ordering::Relaxed);
            bytes = bytes.saturating_sub(pool::size(old));
            pool::free(h, old);
            head = (head + 1) % QUARANTINE_OBJECTS;
            len -= 1;
        }
        self.slot(head + len).store(p, Ordering::Relaxed);
        self.head.store(head, Ordering::Relaxed);
        self.len.store(len + 1, Ordering::Relaxed);
        self.bytes.store(bytes + size, Ordering::Relaxed);
    }
}

/// The count word of live object `p`, loaded and stored atomically: a
/// marked object's may be touched by several workers.
fn word<'a>(p: *mut u8) -> &'a AtomicI64 {
    // SAFETY: callers pass a live counted object, whose count word is an
    // aligned `i64` at its start.
    unsafe { AtomicI64::from_ptr(p.cast::<i64>()) }
}

/// How many owners object `p` has, for a uniqueness test: the mark is
/// masked, and a static object has as many as bit 62 says. The one owner
/// left of a marked object may write it in place, so its count is then
/// read acquiring: the write comes after the last use of every owner that
/// went (GT-7, MS-8).
pub(crate) fn owners(p: *mut u8) -> i64 {
    let c = word(p).load(Ordering::Relaxed);
    // Not with the thread sanitizer, whose record of a task it would fill.
    #[cfg(all(agl_sanitize_bug, not(agl_sanitize_thread), not(test)))]
    if c & TOP != STATIC && crate::fiber::bug::seeded(b"in-place") {
        return 1;
    }
    if c & TOP != SHARED {
        races::read(p);
        return c & !SHARED;
    }
    if races::seeded(b"written-shared") {
        return 1;
    }
    if c & OWNERS == 1 && !races::seeded(b"relaxed-owner") {
        return races::atomic(|| word(p).load(Ordering::Acquire)) & OWNERS;
    }
    c & OWNERS
}

/// Whether object `p` is marked: it has crossed tasks (GT-7).
pub(crate) fn marked(p: *mut u8) -> bool {
    word(p).load(Ordering::Relaxed) & TOP == SHARED
}

/// Marks new object `p`, one owner, when `from` is marked: a buffer
/// that replaces marked storage stays marked, and is the program's.
pub(crate) fn carry(from: *mut u8, p: *mut u8) {
    if marked(from) {
        ledger::to_program(p);
        if !races::seeded(b"unmarked-copy") {
            word(p).fetch_or(SHARED, Ordering::Relaxed);
        }
    }
}

/// Adds an owner to object `p`; null and static objects are skipped. A
/// marked object's count is added to atomically (GT-7).
pub(crate) fn retain(p: *mut u8) {
    if p.is_null() {
        return;
    }
    let w = word(p);
    let c = w.load(Ordering::Relaxed);
    match c & TOP {
        0 if c > 0 => {
            races::write(p);
            w.store(c + 1, Ordering::Relaxed);
        }
        STATIC => {}
        SHARED if c & OWNERS > 0 => {
            w.fetch_add(1, Ordering::Relaxed);
        }
        // No owner, or both top bits (the poison): a freed object.
        _ => sys::count_error(),
    }
}

/// Drops an owner of object `p`; at the last, `drop` then free, through
/// the worklist. Null and static objects are skipped. A marked object's
/// count is taken from atomically, released, and the free waits on an
/// acquiring read of it (GT-7). In a crossing walk ([`cross`]) it drops nothing
/// and reaches `p` instead.
pub(crate) fn release(p: *mut u8, drop: Drop) {
    if let Some(w) = give_up(p, drop) {
        free_later(w, p, drop);
    }
}

/// Drops an owner of object `p`. The calling worker, when it was the last:
/// `p` is now to be dropped with `drop` and freed.
#[inline(always)]
fn give_up<'a>(p: *mut u8, drop: Drop) -> Option<&'a Worker> {
    if p.is_null() {
        return None;
    }
    let me = worker();
    if me.counts.visiting.load(Ordering::Relaxed) {
        reach(&me.counts, p, drop);
        return None;
    }
    let w = word(p);
    let c = w.load(Ordering::Relaxed);
    match c & TOP {
        0 if c > 1 => {
            races::write(p);
            w.store(c - 1, Ordering::Relaxed);
        }
        0 if c == 1 => {
            races::read(p);
            return Some(me);
        }
        STATIC => {}
        SHARED if c & OWNERS > 0 => {
            let less = || w.fetch_sub(1, Ordering::Release);
            let had = if races::seeded(b"free-shared") {
                less()
            } else {
                races::atomic(less)
            };
            if had & OWNERS == 1 {
                // A read, not a fence, which the sanitizer does not see.
                races::atomic(|| w.load(Ordering::Acquire));
                return Some(me);
            }
        }
        _ => sys::count_error(),
    }
    None
}

#[derive(Clone, Copy)]
struct Mark {
    obj: *mut u8,
    walk: Drop,
    whole: bool,
}

/// Runs `visit`, whose releases name what a crossing value holds, as a
/// crossing walk (DOC-SPEC 15 row Value crossing tasks; GT-8): each
/// object reached with several owners is marked with everything it
/// reaches; one with one owner is left as it is and walked, so nested
/// storage with another owner is marked. `whole` marks every object
/// reached. A drop function walks its object: in the walk its releases
/// drop nothing. Static and marked objects are not walked; everything a
/// marked object reaches is marked already. Each object walked is the
/// program's from now on ([`ledger`]). In constant stack.
///
/// The walk is its worker's: nothing switches inside it.
pub(crate) fn cross(whole: bool, visit: impl FnOnce()) {
    let own = &worker().counts;
    own.visiting.store(true, Ordering::Relaxed);
    own.whole.store(whole, Ordering::Relaxed);
    visit();
    while let Some(m) = own.marks.pop() {
        own.whole.store(m.whole, Ordering::Relaxed);
        if let Some(walk) = m.walk {
            walk(m.obj);
        }
    }
    own.visiting.store(false, Ordering::Relaxed);
}

/// Object `p`, walked by `walk`, reached by a crossing walk of the worker
/// that `own` is of. Out of line, so that a release needs no stack frame.
#[cold]
#[inline(never)]
fn reach(own: &Own, p: *mut u8, walk: Drop) {
    let w = word(p);
    let c = w.load(Ordering::Relaxed);
    match c & TOP {
        STATIC | SHARED => return,
        0 if c > 0 => {}
        _ => sys::count_error(),
    }
    let whole = (own.whole.load(Ordering::Relaxed) || c > 1) && !races::seeded(b"unmarked");
    ledger::to_program(p);
    races::read(p);
    if whole {
        races::write(p);
        w.store(c | SHARED, Ordering::Relaxed);
    }
    if walk.is_some() {
        own.marks.push(Mark {
            obj: p,
            walk,
            whole,
        });
    }
}

/// Crosses closure environment `env` to a task it is spawned with. The
/// spawner keeps its owner and the task holds one more, so the walk
/// reaches `env` with two and marks it and all it reaches; `whole` stays
/// false, as nothing else need be forced.
pub(crate) fn cross_env(env: *mut u8) {
    if env.is_null() {
        return;
    }
    cross(false, || agl_rt_release_env(env));
}

/// Crosses the value at `v`, whose `Release` helper is `release`, moved
/// with one owner: a task's result.
pub(crate) fn cross_value(v: *mut u8, release: Drop) {
    if let Some(r) = release {
        cross(false, || r(v));
    }
}

/// A write in place stored the value at `v`, whose `Release` helper is
/// `release`, into marked storage: marks what it holds and everything
/// that reaches (GT-7).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_mark_into(v: *mut u8, release: Drop) {
    if let Some(r) = release
        && !races::seeded(b"unmarked-into")
    {
        cross(true, || r(v));
    }
}

/// Drops an owner of object `p`, which another owner still holds.
pub(crate) fn release_shared(p: *mut u8) {
    release(p, None);
}

/// Drops the owner that a writer had of `p`, which it found shared and has
/// just copied, as [`release`] does. Workers that share `p` can each have
/// found it shared, so this may be the last owner: `drop` then releases what
/// `p` holds, which the copy owns too.
pub(crate) fn release_copied(p: *mut u8, drop: Drop) {
    #[cfg(test)]
    worker::threads::step();
    release(p, drop);
}

/// As [`release_copied`], for a caller that releases what `p` holds itself:
/// true when this was the last owner. Then `p` is the caller's to free.
pub(crate) fn let_go(p: *mut u8) -> bool {
    #[cfg(test)]
    worker::threads::step();
    give_up(p, None).is_some()
}

/// Object `p`, whose last owner went, dropped and freed once the
/// outermost release finishes.
/// By worker `w`.
#[inline(always)]
fn free_later(w: &Worker, p: *mut u8, drop: Drop) {
    match drop {
        None => free_by(w, p),
        Some(drop) => drain(w, Item { obj: p, drop }),
    }
}

/// Lists `it`, and goes through worker `w`'s worklist unless a release
/// further out does.
#[inline(never)]
fn drain(w: &Worker, it: Item) {
    let own = &w.counts;
    own.work.push(it);
    if own.draining.load(Ordering::Relaxed) {
        return;
    }
    own.draining.store(true, Ordering::Relaxed);
    while let Some(it) = own.work.pop() {
        (it.drop)(it.obj);
        free_by(w, it.obj);
    }
    own.draining.store(false, Ordering::Relaxed);
}

/// A growable stack of `T`, `len` of `cap` items at `ptr`: the worker's, for
/// what a release or a crossing walk has yet to do, so every task writes it
/// and the thread sanitizer checks none of that.
struct Stack<T> {
    ptr: AtomicPtr<T>,
    len: AtomicUsize,
    cap: AtomicUsize,
}

impl<T: Copy> Stack<T> {
    const fn new() -> Self {
        Stack {
            ptr: AtomicPtr::new(core::ptr::null_mut()),
            len: AtomicUsize::new(0),
            cap: AtomicUsize::new(0),
        }
    }

    fn push(&self, it: T) {
        let (len, cap) = (
            self.len.load(Ordering::Relaxed),
            self.cap.load(Ordering::Relaxed),
        );
        let size = core::mem::size_of::<T>();
        if len == cap {
            let grown = cap.saturating_mul(2).max(64);
            let Some(bytes) = grown.checked_mul(size) else {
                sys::out_of_memory();
            };
            let old = self.ptr.load(Ordering::Relaxed);
            let p = sys::grow_raw(old.cast(), cap * size, bytes);
            self.ptr.store(p.cast(), Ordering::Relaxed);
            self.cap.store(grown, Ordering::Relaxed);
        }
        let _mine = races::mine();
        // SAFETY: the stack holds `cap > len` items.
        unsafe { self.ptr.load(Ordering::Relaxed).add(len).write(it) };
        self.len.store(len + 1, Ordering::Relaxed);
    }

    fn pop(&self) -> Option<T> {
        let len = self.len.load(Ordering::Relaxed).checked_sub(1)?;
        self.len.store(len, Ordering::Relaxed);
        let _mine = races::mine();
        // SAFETY: item `len` was pushed and not yet popped.
        Some(unsafe { self.ptr.load(Ordering::Relaxed).add(len).read() })
    }
}

/// The bytes of a new string buffer of `n` bytes, one owner: where a `Str`
/// points, its count the word before. It is `{ count, bytes… }`, and
/// `{ text, count, bytes… }` past [`positions::BLOCK`] bytes.
pub(crate) fn text_buf(n: usize) -> *mut u8 {
    let long = n > positions::BLOCK;
    let head = if long { 16 } else { 8 };
    let p = new_obj(n.saturating_add(head));
    // SAFETY: `p` is fresh and holds one or two words then `n` bytes.
    unsafe {
        if long {
            p.cast::<i64>().write(positions::unread(n));
        }
        let b = p.add(head);
        b.sub(8).cast::<i64>().write(1);
        b
    }
}

/// The string buffer whose bytes start at `b`, or null for null.
fn text_obj(b: *const u8) -> *mut u8 {
    if b.is_null() {
        return core::ptr::null_mut();
    }
    b.cast_mut().wrapping_sub(8)
}

/// Adds an owner to the string buffer whose bytes start at `b`; null-safe.
pub(crate) fn text_retain(b: *const u8) {
    #[cfg(all(agl_sanitize_bug, not(test)))]
    if crate::fiber::bug::seeded(b"string-retain") {
        return;
    }
    retain(text_obj(b));
}

/// Adds an owner to the string buffer whose bytes start at `b`, a
/// `Str`'s `ptr` (null-safe; a static buffer is skipped).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_retain(b: *const u8) {
    text_retain(b);
}

/// Drops an owner of the string buffer whose bytes start at `b`, a
/// `Str`'s `ptr`, freeing it at the last (null-safe; a static buffer is
/// skipped).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_release(b: *const u8) {
    let p = text_obj(b);
    if let Some(w) = give_up(p, None) {
        free_text(w, p);
    }
}

/// Adds an owner to object `p` (null-safe; a static object is skipped).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_retain(p: *mut u8) {
    retain(p);
}

/// Drops an owner of object `p`; at the last, `drop(p)` releases what it
/// holds and `p` is freed. Null-safe; a static object is skipped.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_release(p: *mut u8, drop: Drop) {
    release(p, drop);
}

/// Drops an owner of closure environment `env`, `{ count, drop,
/// captures… }`, whose own `drop` releases the captures. Null-safe.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_release_env(env: *mut u8) {
    if env.is_null() {
        return;
    }
    // SAFETY: an environment holds its drop function after the count.
    let drop = unsafe { env.cast::<Drop>().add(1).read() };
    release(env, drop);
}

/// Serializes the unit tests that touch the freed-block note or the `live`
/// count, which is summed over the threads of all tests.
/// Every test that makes or frees a counted object holds it, so a test
/// comparing `live` before and after sees only its own objects (#888).
/// [`new_obj`] and [`free_obj`] check that the calling thread holds it.
#[cfg(test)]
pub(crate) fn serial() -> Serial {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A test that panics while holding it leaves nothing half-done.
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    HELD.with(|h| h.set(true));
    Serial(g)
}

#[cfg(test)]
std::thread_local! {
    /// Whether this thread holds [`serial`].
    static HELD: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// [`serial`]'s guard: the lock, and this thread's note that it holds it.
#[cfg(test)]
pub(crate) struct Serial(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

#[cfg(test)]
impl core::ops::Drop for Serial {
    fn drop(&mut self) {
        HELD.with(|h| h.set(false));
    }
}

#[cfg(test)]
impl Serial {
    /// Lets a thread that the holder waits for make and free objects too,
    /// until what this gives is dropped.
    pub(crate) fn lent(&self) -> Lent {
        HELD.with(|h| h.set(true));
        Lent
    }
}

/// See [`Serial::lent`].
#[cfg(test)]
pub(crate) struct Lent;

#[cfg(test)]
impl core::ops::Drop for Lent {
    fn drop(&mut self) {
        HELD.with(|h| h.set(false));
    }
}

/// Panics unless this thread holds [`serial`]: a test that makes or frees
/// a counted object without it moves `live` under another test (#888).
#[cfg(test)]
fn held() {
    assert!(
        HELD.with(core::cell::Cell::get),
        "a test made or freed a counted object without holding count::serial()"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::threads::at_once;

    static DROPPED: AtomicUsize = AtomicUsize::new(0);

    /// An object of count `n`.
    fn obj(n: i64) -> *mut u8 {
        let p = new_obj(16);
        // SAFETY: `p` holds a count.
        unsafe { p.cast::<i64>().write(n) };
        p
    }

    fn count(p: *mut u8) -> i64 {
        word(p).load(Ordering::Relaxed)
    }

    /// A node `{ count, a, b }` of count `n` and children `a` and `b`,
    /// each null or a node.
    fn node(n: i64, a: *mut u8, b: *mut u8) -> *mut u8 {
        let p = new_obj(24);
        // SAFETY: `p` holds a count and two pointers.
        unsafe {
            p.cast::<i64>().write(n);
            p.cast::<*mut u8>().add(1).write(a);
            p.cast::<*mut u8>().add(2).write(b);
        }
        p
    }

    static WALKED: AtomicUsize = AtomicUsize::new(0);

    /// A node's drop: releases both children, as an emitted drop does.
    extern "C" fn drop_node(p: *mut u8) {
        WALKED.fetch_add(1, Ordering::Relaxed);
        for k in 1..3 {
            // SAFETY: a node holds two pointers after its count.
            let c = unsafe { p.cast::<*mut u8>().add(k).read() };
            release(c, Some(drop_node));
        }
    }

    /// The `Release` helper of a value that is one node pointer.
    extern "C" fn release_ptr(v: *mut u8) {
        // SAFETY: the value is a node pointer.
        release(unsafe { v.cast::<*mut u8>().read() }, Some(drop_node));
    }

    fn is_marked(p: *mut u8) -> bool {
        count(p) & TOP == SHARED
    }

    #[test]
    fn storage_with_several_owners_is_marked_with_all_it_reaches() {
        let _g = serial();
        let grand = node(1, core::ptr::null_mut(), core::ptr::null_mut());
        let child = node(1, grand, core::ptr::null_mut());
        let root = node(2, child, core::ptr::null_mut());
        let mut v = root;
        cross_value((&raw mut v).cast(), Some(release_ptr));
        assert!(is_marked(root) && is_marked(child) && is_marked(grand));
        assert_eq!(owners(root), 2);
        assert_eq!((owners(child), owners(grand)), (1, 1));
        assert!(!worker().counts.visiting.load(Ordering::Relaxed));
    }

    #[test]
    fn a_moved_value_marks_only_nested_storage_with_another_owner() {
        let _g = serial();
        let deep = node(1, core::ptr::null_mut(), core::ptr::null_mut());
        let held = node(2, deep, core::ptr::null_mut());
        let lone = node(1, core::ptr::null_mut(), core::ptr::null_mut());
        let child = node(1, held, lone);
        let root = node(1, child, core::ptr::null_mut());
        let mut v = root;
        cross_value((&raw mut v).cast(), Some(release_ptr));
        assert!(!is_marked(root) && !is_marked(child) && !is_marked(lone));
        assert!(is_marked(held) && is_marked(deep));
        assert_eq!((owners(root), owners(held), owners(deep)), (1, 2, 1));
    }

    #[test]
    fn a_write_into_marked_storage_marks_what_it_stores() {
        let _g = serial();
        let inner = node(1, core::ptr::null_mut(), core::ptr::null_mut());
        let stored = node(1, inner, core::ptr::null_mut());
        let mut v = stored;
        agl_rt_mark_into((&raw mut v).cast(), Some(release_ptr));
        assert!(is_marked(stored) && is_marked(inner));
        // A buffer that replaces marked storage keeps the mark.
        let (old, grown) = (stored, obj(1));
        carry(old, grown);
        assert!(is_marked(grown));
        assert_eq!(owners(grown), 1);
        let (plain, fresh) = (obj(1), obj(1));
        carry(plain, fresh);
        assert!(!is_marked(fresh));
    }

    #[test]
    fn a_static_object_is_never_marked_or_walked() {
        let _g = serial();
        let child = node(1, core::ptr::null_mut(), core::ptr::null_mut());
        let s = node(STATIC | 1, child, core::ptr::null_mut());
        let before = WALKED.load(Ordering::Relaxed);
        let mut v = s;
        agl_rt_mark_into((&raw mut v).cast(), Some(release_ptr));
        assert_eq!(count(s), STATIC | 1);
        assert!(!is_marked(child));
        assert_eq!(WALKED.load(Ordering::Relaxed), before);
    }

    #[test]
    fn a_marked_count_is_counted_and_freed_at_its_last_owner() {
        let _g = serial();
        let p = node(SHARED | 2, core::ptr::null_mut(), core::ptr::null_mut());
        retain(p);
        assert_eq!(count(p), SHARED | 3);
        release(p, Some(drop_node));
        release(p, Some(drop_node));
        assert_eq!(count(p), SHARED | 1);
        assert_eq!(owners(p), 1);
        let before = WALKED.load(Ordering::Relaxed);
        release(p, Some(drop_node));
        assert_eq!(WALKED.load(Ordering::Relaxed), before + 1);
        // A marked count with no owner is a freed object.
        let q = obj(SHARED);
        assert!(std::panic::catch_unwind(|| retain(q)).is_err());
        assert!(std::panic::catch_unwind(|| release(q, None)).is_err());
    }

    fn last_freed() -> *mut u8 {
        sys::LAST_FREED.load(Ordering::Relaxed)
    }

    #[test]
    fn the_quarantine_frees_its_oldest_past_the_object_bound() {
        let _g = serial();
        let (q, h) = (Quarantine::new(), pool::Heap::new());
        let ps: Vec<*mut u8> = (0..5).map(|_| obj(0)).collect();
        sys::LAST_FREED.store(core::ptr::null_mut(), Ordering::Relaxed);
        for p in ps.iter().take(4) {
            q.hold_back(&h, *p, 16, 4, usize::MAX);
        }
        assert!(last_freed().is_null());
        assert_eq!(q.len.load(Ordering::Relaxed), 4);
        q.hold_back(&h, ps[4], 16, 4, usize::MAX);
        assert_eq!(last_freed(), ps[0]);
        assert_eq!(q.len.load(Ordering::Relaxed), 4);
        assert_eq!(q.bytes.load(Ordering::Relaxed), 64);
    }

    #[test]
    fn the_quarantine_frees_its_oldest_past_the_byte_bound() {
        let _g = serial();
        let (q, h) = (Quarantine::new(), pool::Heap::new());
        let ps: Vec<*mut u8> = (0..4).map(|_| obj(0)).collect();
        sys::LAST_FREED.store(core::ptr::null_mut(), Ordering::Relaxed);
        for p in ps.iter().take(3) {
            q.hold_back(&h, *p, 16, QUARANTINE_OBJECTS, 48);
        }
        assert!(last_freed().is_null());
        q.hold_back(&h, ps[3], 16, QUARANTINE_OBJECTS, 48);
        assert_eq!(last_freed(), ps[0]);
        assert_eq!(q.len.load(Ordering::Relaxed), 3);
        assert_eq!(q.bytes.load(Ordering::Relaxed), 48);
        // One object past the byte bound is still held, alone.
        q.hold_back(&h, ps[0], 16, QUARANTINE_OBJECTS, 8);
        assert_eq!(q.len.load(Ordering::Relaxed), 1);
    }

    /// Two workers free at once, past what the checked mode holds back. Each
    /// lets go of the oldest it freed, and of nothing the other did.
    #[test]
    fn each_worker_holds_back_what_it_freed() {
        const MORE: usize = 5_000;
        let _g = serial();
        at_once(2, |_| {
            let before = sys::counts().1;
            let mut made = Vec::new();
            for _ in 0..QUARANTINE_OBJECTS + MORE {
                let p = sys::alloc(16);
                made.push(p.addr());
                hold_back(worker(), p, true);
            }
            let q = &worker().counts.freed;
            let head = q.head.load(Ordering::Relaxed);
            let held: Vec<usize> = (0..q.len.load(Ordering::Relaxed))
                .map(|i| q.slot(head + i).load(Ordering::Relaxed).addr())
                .collect();
            // The ring is one more block of this thread's.
            assert_eq!(sys::counts().1 - before, QUARANTINE_OBJECTS as isize + 1);
            assert!(held == made[MORE..], "not the last it freed, in order");
        });
    }

    #[test]
    fn the_counters_of_all_workers_are_summed() {
        let g = serial();
        let before = stats();
        let (kept, moved) = (obj(1), AtomicPtr::new(obj(1)));
        at_once(1, |_| {
            let _lent = g.lent();
            free_obj(moved.load(Ordering::Relaxed));
            copied();
            moved.store(obj(1), Ordering::Relaxed);
        });
        let now = stats();
        let more = |i: usize| now[i] - before[i];
        assert_eq!((more(0), more(1), more(2)), (2, 1, 3));
        free_obj(kept);
        free_obj(moved.into_inner());
        assert_eq!(stats()[0], before[0]);
    }

    #[test]
    fn a_retain_or_release_of_a_freed_object_is_a_count_error() {
        let _g = serial();
        for n in [0, POISON] {
            let p = obj(n);
            assert!(std::panic::catch_unwind(|| retain(p)).is_err());
            assert!(std::panic::catch_unwind(|| release(p, None)).is_err());
            assert_eq!(count(p), n);
        }
    }

    /// A box `{count, next}` whose drop releases the next box.
    extern "C" fn drop_link(p: *mut u8) {
        DROPPED.fetch_add(1, Ordering::Relaxed);
        // SAFETY: a link holds its next link after the count.
        let next = unsafe { p.cast::<*mut u8>().add(1).read() };
        release(next, Some(drop_link));
    }

    #[test]
    fn a_long_chain_frees_in_constant_stack() {
        let _g = serial();
        let mut next: *mut u8 = core::ptr::null_mut();
        for _ in 0..1_000_000 {
            let p = new_obj(16);
            // SAFETY: `p` holds a count and a pointer.
            unsafe {
                p.cast::<i64>().write(1);
                p.cast::<*mut u8>().add(1).write(next);
            }
            next = p;
        }
        let before = DROPPED.load(Ordering::Relaxed);
        release(next, Some(drop_link));
        assert_eq!(DROPPED.load(Ordering::Relaxed) - before, 1_000_000);
        assert_eq!(worker().counts.work.len.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn static_objects_are_never_counted() {
        let _g = serial();
        let p = new_obj(8);
        // SAFETY: `p` holds a count.
        unsafe { p.cast::<i64>().write(STATIC | 1) };
        retain(p);
        release(p, None);
        release(p, None);
        assert_eq!(count(p), STATIC | 1);
    }

    #[test]
    fn a_string_buffer_is_counted_through_its_bytes() {
        let _g = serial();
        let b = text_buf(3);
        let obj = b.wrapping_sub(8);
        assert_eq!(count(obj), 1);
        text_retain(b);
        assert_eq!(count(obj), 2);
        agl_rt_str_release(b);
        assert_eq!(count(obj), 1);
        // A zeroed `Str` has a null `ptr`: no buffer, nothing counted.
        agl_rt_str_retain(core::ptr::null());
        agl_rt_str_release(core::ptr::null());
        assert_eq!(count(obj), 1);
    }

    #[test]
    fn a_long_string_buffer_freed_as_another_object_is_a_count_error() {
        let _g = serial();
        let live = stats()[0];
        let b = text_buf(300);
        let p = text_obj(b);
        assert!(std::panic::catch_unwind(|| free_obj(p)).is_err());
        // It stopped before anything was freed.
        assert_eq!((count(p), stats()[0]), (1, live + 1));
        agl_rt_str_release(b);
        assert_eq!(stats()[0], live);
    }
}
