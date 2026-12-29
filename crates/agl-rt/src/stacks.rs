//! The stacks tasks run on (DOC-SPEC 15; GT-14, BK-34; design 997, choice
//! 2): each a power of two long and aligned to its length, which is what
//! [`crate::head`] rests on, with a guard at its bottom.

use crate::grow::Grow;
use core::ptr::null_mut;

unsafe extern "C" {
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn munmap(addr: *mut u8, len: usize) -> i32;
    fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
    #[cfg(not(target_os = "macos"))]
    fn madvise(addr: *mut u8, len: usize, advice: i32) -> i32;
    #[cfg(target_os = "macos")]
    fn mincore(addr: *const u8, len: usize, vec: *mut u8) -> i32;
}

const PROT_RW: i32 = 3;
const PROT_NONE: i32 = 0;
/// `MAP_PRIVATE`, `MAP_ANONYMOUS` and `MAP_NORESERVE`.
#[cfg(target_os = "macos")]
const MAP_FLAGS: i32 = 0x0002 | 0x1000 | 0x0040;
#[cfg(not(target_os = "macos"))]
const MAP_FLAGS: i32 = 0x0002 | 0x0020 | 0x4000;
/// The guard at the bottom of a task's stack: a multiple of every page
/// size the hosts use.
const GUARD: usize = 64 << 10;
/// How many stacks are reserved at once: aligning them wastes the address
/// space of one.
const SLAB: usize = 64;
/// How many stacks of ended tasks are kept for the next, if not all. On
/// Linux each costs two mappings, of which a process may have 65,530, and
/// 4 KiB of page tables. On macOS it costs about 300 bytes, and unmapping one
/// takes longer than emptying it: `tasks` in `bench/suite` took 14% more
/// cycles with 256.
const KEPT: Option<usize> = if cfg!(target_os = "macos") {
    None
} else {
    Some(256)
};

/// `len` bytes of address space, none to be touched before [`open`]: so no
/// host counts them as memory promised. `None` when the host refuses them.
pub(crate) fn reserve(len: usize) -> Option<*mut u8> {
    reserve_near(null_mut(), len)
}

/// [`reserve`], at `at` where the host has room there.
fn reserve_near(at: *mut u8, len: usize) -> Option<*mut u8> {
    // SAFETY: an anonymous private mapping, which replaces none.
    let p = unsafe { mmap(at, len, PROT_NONE, MAP_FLAGS, -1, 0) };
    (!p.is_null() && p as isize != -1).then_some(p)
}

/// Makes `len` bytes at `p`, part of a [`reserve`], memory to read and
/// write, zeroed; false when the host refuses.
pub(crate) fn open(p: *mut u8, len: usize) -> bool {
    // SAFETY: part of a mapping of the runtime's that nothing uses yet.
    unsafe { mprotect(p, len, PROT_RW) == 0 }
}

/// `n` stacks' worth of [`reserve`], aligned to a stack's length `len`,
/// what that takes at either end given back.
fn reserve_stacks(n: usize, len: usize) -> Option<*mut u8> {
    let size = len.checked_mul(n)?;
    let p = reserve(size.checked_add(len)?)?;
    let before = below(p.addr(), len);
    // SAFETY: the mapping just made is `size + len` bytes and `before` at
    // most `len`, so each piece lies in it; nothing uses them. A piece
    // that stays mapped is address space lost, no more.
    unsafe {
        let first = p.add(before);
        if before > 0 {
            munmap(p, before);
        }
        if before < len {
            munmap(first.add(size), len - before);
        }
        Some(no_huge_pages(first, size))
    }
}

/// How far into a mapping at `at`, `len` bytes longer than what is wanted of
/// it, to start: at a multiple of `len`. macOS maps upwards and Linux
/// downwards, so what is left out must lie above on the one and below on the
/// other, where the next mapping takes it. Else each stack mapped alone
/// leaves a hole of its own length.
fn below(at: usize, len: usize) -> usize {
    if cfg!(target_os = "macos") {
        at.wrapping_neg() & (len - 1)
    } else {
        len - (at & (len - 1))
    }
}

/// One stack's worth of [`reserve_stacks`] from a host that refuses twice
/// that at once, as under `ulimit -v`: `len` bytes where they are aligned as
/// they come, else at one of the next multiples of `len` that way the host
/// maps.
fn reserve_tight(len: usize) -> Option<*mut u8> {
    let (first, step) = if cfg!(target_os = "macos") {
        (len, len)
    } else {
        (0, len.wrapping_neg())
    };
    let mut p = reserve(len)?;
    let mut at = p.map_addr(|a| (a & !(len - 1)).wrapping_add(first));
    let mut tries = 8;
    while p.addr() & (len - 1) != 0 {
        // SAFETY: the mapping just made, which nothing uses.
        unsafe { munmap(p, len) };
        if tries == 0 {
            return None;
        }
        tries -= 1;
        p = reserve_near(at, len)?;
        at = at.wrapping_add(step);
    }
    Some(no_huge_pages(p, len))
}

/// `p`, whose `len` bytes, of a [`reserve`], take no huge page: else the top
/// of each stack, aligned as it is, takes one.
fn no_huge_pages(p: *mut u8, len: usize) -> *mut u8 {
    #[cfg(not(target_os = "macos"))]
    // SAFETY: advice on a mapping of the runtime's.
    unsafe {
        madvise(p, len, NO_HUGE_PAGES)
    };
    #[cfg(target_os = "macos")]
    let _ = len;
    p
}

#[cfg(not(target_os = "macos"))]
const NO_HUGE_PAGES: i32 = 15;

/// Makes the stack of `len` bytes at `p`, reserved, one to run on, all but
/// its guard; false when the host refuses.
fn open_stack(p: *mut u8, len: usize) -> bool {
    open(p.wrapping_add(GUARD), len - GUARD)
}

/// A stack of `len` bytes with a mapping of its own. `None` when the host
/// refuses it, or `len` is no length for a stack.
pub(crate) fn map_stack(len: usize) -> Option<*mut u8> {
    if len <= GUARD || !len.is_power_of_two() {
        return None;
    }
    let p = reserve_stacks(1, len).or_else(|| reserve_tight(len))?;
    if !open_stack(p, len) {
        // SAFETY: the mapping just made.
        unsafe { munmap(p, len) };
        return None;
    }
    Some(p)
}

/// Unmaps a stack of `len` bytes, [`map_stack`]'s or one of a slab, which
/// nothing runs on; false when the host refuses.
pub(crate) fn unmap_stack(p: *mut u8, len: usize) -> bool {
    let Some((p, len)) = crate::fiber::hold_back(p, len) else {
        return true;
    };
    // SAFETY: a mapping of the runtime's, unmapped once.
    unsafe { munmap(p, len) == 0 }
}

/// Gives the memory of the stack of `len` bytes at `p`, which nothing runs
/// on, back to the host; the stack may be used again, and holds nothing.
#[cfg(not(target_os = "macos"))]
fn empty(p: *mut u8, len: usize) -> bool {
    const DONT_NEED: i32 = 4;
    // SAFETY: a stack of the runtime's, which nothing uses now.
    unsafe { madvise(p.add(GUARD), len - GUARD, DONT_NEED) == 0 }
}

/// As above, by new memory in its place, as pages that macOS's `madvise`
/// marks free cost 25 µs a stack when the process ends. Replacing 1 GiB
/// takes as long, used or not, so only the top is replaced when the task got
/// no deeper.
#[cfg(target_os = "macos")]
fn empty(p: *mut u8, len: usize) -> bool {
    const MAP_FIXED: i32 = 0x0010;
    let keep = if below_top_used(p, len) {
        GUARD
    } else {
        len - TOP
    };
    // SAFETY: a stack of the runtime's, which nothing uses now.
    unsafe {
        let p = p.add(keep);
        mmap(p, len - keep, PROT_RW, MAP_FLAGS | MAP_FIXED, -1, 0) == p
    }
}

/// What most tasks need of a stack.
#[cfg(target_os = "macos")]
const TOP: usize = 64 << 10;

/// Whether a task on the stack of `len` bytes at `p` used more than its
/// [`TOP`]. It then used the page below that, as compiled code touches each
/// page its stack grows by.
#[cfg(target_os = "macos")]
fn below_top_used(p: *mut u8, len: usize) -> bool {
    /// Of an Apple CPU, and four of an Intel one.
    const PAGE: usize = 16 << 10;
    /// `MINCORE_INCORE` and `MINCORE_PAGED_OUT`.
    const USED: u8 = 0x01 | 0x20;
    let mut pages = [0u8; 4];
    // SAFETY: part of a stack of the runtime's, at least 1 MiB long;
    // `pages` has a byte for each page asked about.
    let asked = unsafe { mincore(p.add(len - TOP - PAGE), PAGE, pages.as_mut_ptr()) == 0 };
    !asked || pages.iter().any(|page| page & USED != 0)
}

/// How many stacks of ended tasks one worker empties at a time, and how many
/// wait at most before one does so rather than run the next task
/// ([`Stacks::many_spent`]).
pub(crate) const BATCH: usize = 16;

/// A stack that [`Stacks::find`] gave, which only the caller has.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Found {
    p: *mut u8,
    /// Not opened yet.
    shut: bool,
}

impl Found {
    /// The stack, ready to run on, `len` as [`Stacks::len`]. The one found,
    /// to [`Stacks::keep_shut`], when the host refuses to open it.
    pub(crate) fn open(self, len: usize) -> Result<*mut u8, Found> {
        if self.shut && !open_stack(self.p, len) {
            return Err(self);
        }
        Ok(self.p)
    }
}

/// Some stacks of ended tasks, which only the caller has ([`Stacks::spent`]).
pub(crate) struct Spent {
    /// First those there are, then nulls.
    all: [*mut u8; BATCH],
    /// How many are to be kept. The others are to be unmapped.
    keep: usize,
    len: usize,
}

impl Spent {
    /// Gives their memory back to the host; false when it refuses one's. What
    /// is left goes to [`Stacks::emptied`].
    pub(crate) fn empty(&mut self) -> bool {
        let there = self.all.iter_mut().take_while(|p| !p.is_null());
        for (i, p) in there.enumerate() {
            // Refused where it splits a mapping past the last allowed: then
            // kept.
            if i >= self.keep && unmap_stack(*p, self.len) {
                *p = null_mut();
            } else if !empty(*p, self.len) {
                return false;
            }
        }
        true
    }
}

/// The stacks of a program's tasks, all of one length. The scheduler's lock
/// guards them. What the host takes its time over needs no lock, and has none
/// where several workers run: opening a new one ([`Found::open`]) and emptying
/// those of ended tasks ([`Spent::empty`]).
pub(crate) struct Stacks {
    len: usize,
    /// Those of tasks that ended, empty, at most [`KEPT`].
    free: Grow<*mut u8>,
    /// Those of tasks that ended, to be emptied.
    spent: Grow<*mut u8>,
    /// How many of a [`Spent`] are to come back to `free`.
    coming: usize,
    /// The next stack of the slab last reserved, and how many are left.
    next: *mut u8,
    left: usize,
    /// Of a slab too, but the host refused to open them.
    shut: Grow<*mut u8>,
}

impl Stacks {
    /// Whether an ended task's stack is used again. Not with a sanitizer:
    /// a stale pointer into one is reported only while it is not, and what
    /// they know of its bytes goes as it is unmapped.
    const REUSED: bool = !cfg!(any(agl_sanitize, agl_sanitize_thread));

    /// None yet, each to be `len` bytes long, a power of two.
    pub(crate) const fn new(len: usize) -> Stacks {
        Stacks {
            len,
            free: Grow::new(),
            spent: Grow::new(),
            coming: 0,
            next: null_mut(),
            left: 0,
            shut: Grow::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// A stack for a new task: one that a task left, else the next of a
    /// slab, else, when the host refuses a slab, one alone, else one that
    /// waits to be emptied. `None` when there is none of those.
    pub(crate) fn take(&mut self) -> Option<*mut u8> {
        match self.find().map(|found| found.open(self.len)) {
            Some(Ok(p)) => return Some(p),
            Some(Err(found)) => self.keep_shut(found),
            None => {}
        }
        let p = self.spent.pop()?;
        if !self.give(p) {
            return None;
        }
        self.free.pop()
    }

    /// As [`Stacks::take`], but the stack is yet to be opened, for which the
    /// caller needs no lock, and it is none that waits to be emptied.
    pub(crate) fn find(&mut self) -> Option<Found> {
        let open = |p| Found { p, shut: false };
        if !Self::REUSED {
            return map_stack(self.len).map(open);
        }
        if let Some(p) = self.free.pop() {
            return Some(open(p));
        }
        if let Some(p) = self.shut.pop() {
            return Some(Found { p, shut: true });
        }
        if self.left == 0 {
            let Some(p) = reserve_stacks(SLAB, self.len) else {
                return map_stack(self.len).map(open);
            };
            (self.next, self.left) = (p, SLAB);
        }
        let p = self.next;
        self.next = p.wrapping_add(self.len);
        self.left -= 1;
        Some(Found { p, shut: true })
    }

    /// Takes back one that [`Found::open`] could not open.
    pub(crate) fn keep_shut(&mut self, found: Found) {
        self.shut.push(found.p);
    }

    /// Takes back the stack `p` of a task that ended, or never began, which
    /// nothing runs on, to be emptied without the lock ([`Stacks::spent`]);
    /// false when the host refuses its memory.
    pub(crate) fn give_later(&mut self, p: *mut u8) -> bool {
        if !Self::REUSED {
            return self.give(p);
        }
        self.spent.push(p);
        true
    }

    /// Whether any waits to be emptied.
    pub(crate) fn has_spent(&self) -> bool {
        self.spent.len() > 0
    }

    /// Whether so many wait that a worker should see to them first.
    pub(crate) fn many_spent(&self) -> bool {
        self.spent.len() >= BATCH
    }

    /// Up to [`BATCH`] of those that wait, for [`Spent::empty`] without the
    /// lock and then [`Stacks::emptied`]. As many of them are kept as
    /// [`KEPT`] has room for.
    pub(crate) fn spent(&mut self) -> Spent {
        let mut all = [null_mut(); BATCH];
        let mut n = 0;
        for slot in &mut all {
            let Some(p) = self.spent.pop() else {
                break;
            };
            *slot = p;
            n += 1;
        }
        let keep = KEPT.map_or(n, |most| {
            most.saturating_sub(self.free.len() + self.coming).min(n)
        });
        self.coming += keep;
        Spent {
            all,
            keep,
            len: self.len,
        }
    }

    /// Those of `s` that are kept may be used again.
    pub(crate) fn emptied(&mut self, s: &Spent) {
        self.coming -= s.keep;
        for p in s.all.iter().filter(|p| !p.is_null()) {
            self.free.push(*p);
        }
    }

    /// Takes back the stack `p` of a task that ended, which nothing runs
    /// on; false when the host refuses its memory. Past [`KEPT`] it is
    /// unmapped, from the middle of a slab too: a slab has no record but
    /// `next` and `left`, for the stacks it has not given yet, and each stack
    /// holds its own guard. The gap is free address space, which a later
    /// mapping may take.
    pub(crate) fn give(&mut self, p: *mut u8) -> bool {
        if !Self::REUSED {
            return unmap_stack(p, self.len);
        }
        let enough = KEPT.is_some_and(|most| self.free.len() >= most);
        // Refused where it splits a mapping past the last allowed: then kept.
        if enough && unmap_stack(p, self.len) {
            return true;
        }
        let empty = empty(p, self.len);
        if empty {
            self.free.push(p);
        }
        empty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: usize = 1 << 20;

    /// Held by each test that says where the host maps, as the tests may
    /// share a process.
    fn alone() -> impl Drop {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn a_stack_is_aligned_to_its_length() {
        let _alone = alone();
        for len in [LEN, 4 * LEN, 1 << 30] {
            let p = map_stack(len).expect("a stack");
            assert_eq!(p.addr() % len, 0);
            // SAFETY: what is above the guard, to the last byte.
            unsafe {
                p.add(GUARD).write(1);
                p.add(len - 1).write(1);
            }
            assert!(unmap_stack(p, len));
        }
    }

    /// Linux gives a process 128 TiB, and the thread sanitizer's builds 6 of
    /// them on x86-64, which 5,000 stacks of 1 GiB must fit.
    #[test]
    fn stacks_mapped_alone_leave_no_holes() {
        const BIG: usize = 1 << 30;
        let _alone = alone();
        let stacks = [(); 32].map(|()| map_stack(BIG).expect("a stack"));
        let mut at = stacks.map(|p| p.addr());
        at.sort_unstable();
        // Some lie apart, where the process had mappings before.
        let beside = at.windows(2).filter(|w| w[1] - w[0] == BIG).count();
        assert!(beside >= 20, "{beside} of 32 follow another: {at:x?}");
        for p in stacks {
            // SAFETY: mapped above. Not [`unmap_stack`], as so many would
            // push out those that a test of the address sanitizer's holds.
            assert_eq!(unsafe { munmap(p, BIG) }, 0);
        }
    }

    #[test]
    fn where_a_stack_starts_in_a_mapping_twice_its_length() {
        for at in [4 * LEN, 4 * LEN + 1, 5 * LEN - 4096] {
            let first = at + below(at, LEN);
            assert_eq!(first % LEN, 0);
            assert!((at..=at + LEN).contains(&first));
        }
        // Aligned as it came: the half that the next mapping goes on from.
        let half = if cfg!(target_os = "macos") { 0 } else { LEN };
        assert_eq!(below(4 * LEN, LEN), half);
    }

    #[test]
    fn a_host_that_refuses_twice_a_stack_still_gives_one() {
        const BIG: usize = 1 << 30;
        let _alone = alone();
        let p = reserve_tight(BIG).expect("a stack");
        assert_eq!(p.addr() % BIG, 0);
        assert!(open_stack(p, BIG));
        // SAFETY: the last byte of a stack.
        unsafe { p.add(BIG - 1).write(1) };
        assert!(unmap_stack(p, BIG));
    }

    #[test]
    fn no_stack_is_smaller_than_its_guard_or_of_another_length() {
        assert_eq!(map_stack(4096), None);
        assert_eq!(map_stack(GUARD), None);
        assert_eq!(map_stack(3 * LEN), None);
    }

    /// The slab of `s` is unmapped, for the next test's address space.
    #[cfg(not(agl_sanitize))]
    fn unmap(s: &mut Stacks, first: *mut u8) {
        // SAFETY: the slab the test cut every stack of `s` from.
        assert_eq!(unsafe { munmap(first, SLAB * s.len) }, 0);
        s.free.free();
    }

    #[cfg(not(agl_sanitize))]
    #[test]
    fn a_slab_gives_64_stacks_side_by_side() {
        let _alone = alone();
        let mut s = Stacks::new(LEN);
        let first = s.take().expect("a stack");
        assert_eq!(first.addr() % LEN, 0);
        for i in 1..SLAB {
            let p = s.take().expect("a stack");
            assert_eq!(p.addr(), first.addr() + i * LEN);
            // SAFETY: the last byte of a stack.
            unsafe { p.add(LEN - 1).write(1) };
        }
        assert_eq!(s.left, 0);
        let other = s.take().expect("a stack of the next slab");
        assert_eq!((other.addr() % LEN, s.left), (0, SLAB - 1));
        // SAFETY: the second slab, whose one stack goes with it.
        assert_eq!(unsafe { munmap(other, SLAB * LEN) }, 0);
        unmap(&mut s, first);
    }

    #[cfg(not(agl_sanitize))]
    #[test]
    fn a_stack_given_back_is_used_next_and_its_memory_went_back() {
        let _alone = alone();
        let mut s = Stacks::new(LEN);
        let first = s.take().expect("a stack");
        let second = s.take().expect("a stack");
        // SAFETY: every byte a task may touch, as one that went deep does.
        unsafe { first.add(GUARD).write_bytes(1, LEN - GUARD) };
        assert!(s.give(first));
        assert_eq!(s.take(), Some(first));
        // SAFETY: as above.
        unsafe {
            assert_eq!(first.add(GUARD).read(), 0, "a page was kept");
            assert_eq!(first.add(LEN - 1).read(), 0);
            // A task that used the top alone.
            first.add(LEN - 1).write(2);
        }
        assert!(s.give(first));
        assert_eq!(s.take(), Some(first));
        // SAFETY: as above.
        unsafe {
            assert_eq!(first.add(LEN - 1).read(), 0, "the top was kept");
            first.add(LEN - 1).write(3);
        }
        let third = s.take().expect("a stack");
        assert_eq!(third.addr(), second.addr() + LEN, "none was left");
        assert!(s.give(second) && s.give(third));
        assert_eq!(s.take(), Some(third), "the last to come back");
        unmap(&mut s, first);
    }

    /// Whether the page at `p` is mapped.
    #[cfg(not(any(agl_sanitize, target_os = "macos")))]
    fn mapped(p: *mut u8) -> bool {
        unsafe extern "C" {
            fn msync(addr: *mut u8, len: usize, flags: i32) -> i32;
        }
        const ASYNC: i32 = 1;
        // SAFETY: writes no memory, and fails where none is mapped.
        unsafe { msync(p, GUARD, ASYNC) == 0 }
    }

    #[cfg(not(any(agl_sanitize, target_os = "macos")))]
    #[test]
    fn a_burst_of_tasks_leaves_no_more_than_256_stacks() {
        const PAST: usize = 4 * SLAB;
        let _alone = alone();
        let most = KEPT.expect("a cap");
        let mut s = Stacks::new(LEN);
        let burst: Vec<_> = (0..most + PAST)
            .map(|_| s.take().expect("a stack"))
            .collect();
        assert_eq!(s.left, 0, "whole slabs");
        for p in &burst {
            assert!(s.give(*p));
        }
        assert_eq!(s.free.len(), 256);
        let (kept, past) = burst.split_at(most);
        assert!(kept.iter().all(|p| mapped(*p)));
        // Other threads may have mapped where some of them were.
        assert!(past.iter().any(|p| !mapped(*p)), "none was unmapped");
        assert_eq!(s.take(), kept.last().copied(), "the last one kept");
        for p in kept {
            assert!(unmap_stack(*p, LEN));
        }
        s.free.free();
    }

    #[cfg(not(agl_sanitize))]
    #[test]
    fn a_host_that_refuses_a_slab_still_gives_a_stack() {
        let _alone = alone();
        // 64 of these are past any address space, and one is not.
        const HUGE: usize = 1 << 42;
        assert_eq!(reserve_stacks(SLAB, HUGE), None);
        let mut s = Stacks::new(HUGE);
        let p = s.take().expect("a stack alone");
        assert_eq!((p.addr() % HUGE, s.left), (0, 0));
        // SAFETY: the last byte of a stack.
        unsafe { p.add(HUGE - 1).write(1) };
        assert!(unmap_stack(p, HUGE));
    }

    #[cfg(not(agl_sanitize))]
    #[test]
    fn stacks_given_for_later_come_back_empty_a_batch_at_a_time() {
        let _alone = alone();
        let mut s = Stacks::new(LEN);
        let all: Vec<_> = (0..=BATCH).map(|_| s.take().expect("a stack")).collect();
        for (i, p) in all.iter().enumerate() {
            assert_eq!(s.many_spent(), i == BATCH);
            // SAFETY: the last byte of a stack.
            unsafe { p.add(LEN - 1).write(1) };
            assert!(s.give_later(*p));
        }
        assert!(s.many_spent());
        let mut batch = s.spent();
        assert!(batch.empty());
        assert_eq!((s.free.len(), s.coming), (0, BATCH), "not before `emptied`");
        s.emptied(&batch);
        assert_eq!((s.free.len(), s.coming), (BATCH, 0));
        assert!(s.has_spent() && !s.many_spent());
        for _ in 0..BATCH {
            let p = s.take().expect("a stack");
            // SAFETY: as above.
            assert_eq!(unsafe { p.add(LEN - 1).read() }, 0, "a page was kept");
        }
        // The one that nobody emptied is not used while the host has others.
        assert_ne!(s.take(), Some(all[0]));
        assert!(s.has_spent());
        unmap(&mut s, all[0]);
    }

    /// What several workers empty at once counts against the cap too.
    #[cfg(not(any(agl_sanitize, target_os = "macos")))]
    #[test]
    fn no_more_than_256_stacks_are_kept_of_batches_emptied_at_once() {
        let _alone = alone();
        let most = KEPT.expect("a cap");
        let mut s = Stacks::new(LEN);
        let all: Vec<_> = (0..most + BATCH)
            .map(|_| s.take().expect("a stack"))
            .collect();
        for p in &all {
            assert!(s.give_later(*p));
        }
        let mut batches: Vec<_> = (0..all.len().div_ceil(BATCH)).map(|_| s.spent()).collect();
        assert!(!s.has_spent());
        for b in &mut batches {
            assert!(b.empty());
            s.emptied(b);
        }
        assert_eq!((s.free.len(), s.coming), (most, 0));
        while let Some(p) = s.free.pop() {
            assert!(unmap_stack(p, LEN));
        }
    }

    /// It still holds what the task left.
    #[cfg(not(agl_sanitize))]
    #[test]
    fn a_stack_the_host_would_not_empty_is_not_used_again() {
        let mut s = Stacks::new(LEN);
        // Past any address space.
        assert!(!s.give(core::ptr::without_provenance_mut(1 << 62)));
        assert_eq!(s.free.len(), 0);
    }

    /// The host refuses to open what is not there. One waits to be emptied,
    /// and serves.
    #[cfg(not(agl_sanitize))]
    #[test]
    fn a_stack_the_host_would_not_open_is_tried_again_and_a_spent_one_serves() {
        let _alone = alone();
        let mut s = Stacks::new(LEN);
        let p = s.take().expect("a stack");
        assert!(s.give_later(p));
        // A page past any address space.
        let shut = |s: &mut Stacks| {
            s.keep_shut(Found {
                p: core::ptr::without_provenance_mut(1 << 62),
                shut: true,
            });
        };
        shut(&mut s);
        let found = s.find().expect("the one kept shut");
        let found = found.open(LEN).expect_err("the host refuses");
        s.keep_shut(found);
        assert_eq!(s.take(), Some(p));
        assert_eq!(s.take(), None, "and none is left");
        s.shut.free();
        unmap(&mut s, p);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_stack_used_below_its_top_is_told_from_one_that_is_not() {
        let p = map_stack(LEN).expect("a stack");
        // SAFETY: the top of a stack, then the page below it.
        unsafe {
            p.add(LEN - TOP).write_bytes(1, TOP);
            assert!(!below_top_used(p, LEN));
            p.add(LEN - TOP - 1).write(1);
        }
        assert!(below_top_used(p, LEN));
        assert!(unmap_stack(p, LEN));
    }

    #[test]
    fn a_length_the_host_refuses_gives_no_stack() {
        // A slab of these is past any address space, and so is one.
        assert_eq!(Stacks::new(1 << 62).take(), None);
        assert!(Stacks::new(1 << 62).find().is_none());
    }
}
