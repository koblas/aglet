//! Where counted objects live (`count`; BK-123, BK-141): a pool of small
//! blocks, and the C library's allocator for what is too large for it.
//!
//! The pool is one reservation of address space cut into pages of
//! [`PAGE`] bytes, each holding blocks of one size behind a header. An
//! address says whether a block is the pool's and which page holds it, so a
//! block carries no header of its own.
//!
//! A page in use belongs to the worker whose [`Heap`] took it, which alone
//! allocates from it and lists its free blocks. Another worker that frees a
//! block of it pushes the block on the one list its owner has of those. The
//! owner takes that list whole when a size runs out and before it waits. A
//! page whose blocks are all free goes back to the [`Space`] that all
//! workers share, under a lock, and serves any worker and any size next;
//! past [`KEEP`] such pages the rest give their memory back to the host.
//!
//! Only workers make and free counted objects: what a helper thread
//! allocates comes from `sys`. A build with a sanitizer leaves the pool
//! out: it must see each block made and freed.

use crate::gate::Gate;
use crate::lock::Lock;
use core::ptr::null_mut;
use core::sync::atomic::{
    AtomicBool, AtomicPtr, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};

/// A page's bytes; it starts at a multiple of them.
const PAGE: usize = 256 << 10;
/// Block sizes are multiples of this, and so are their addresses.
const STEP: usize = 16;
/// The largest block.
const LARGEST: usize = 512;
const CLASSES: usize = LARGEST / STEP;
/// Where a page's first block starts, past its header.
const FIRST: usize = 256;
/// How many pages with no block in use keep their memory.
const KEEP: usize = 64;

unsafe extern "C" {
    fn madvise(addr: *mut u8, len: usize, advice: i32) -> i32;
    fn getpagesize() -> i32;
}
/// `MADV_FREE`.
#[cfg(target_os = "macos")]
const GIVE_BACK: i32 = 5;
/// `MADV_DONTNEED`.
#[cfg(not(target_os = "macos"))]
const GIVE_BACK: i32 = 4;

/// Gives the host back the memory of page `p`, whose blocks are all free,
/// but for the host's page that holds its header. False when the host
/// refuses, which only keeps the memory.
fn give_back(p: *mut Page) -> bool {
    // SAFETY: libc `getpagesize`; then bytes of the page past its header,
    // which hold nothing.
    unsafe {
        let held = getpagesize().unsigned_abs() as usize;
        held < PAGE && madvise(p.cast::<u8>().add(held), PAGE - held, GIVE_BACK) == 0
    }
}

/// A page's header.
#[repr(C)]
struct Page {
    /// Its freed blocks.
    free: *mut Free,
    /// How many of its blocks are in use.
    used: u32,
    /// Where the blocks not yet used once start.
    fresh: u32,
    /// The bytes of each block.
    size: u32,
    /// Whether it had no block left when its class last asked for one. It
    /// is then on no list.
    full: bool,
    next: *mut Page,
    prev: *mut Page,
    owner: Owner,
}

/// Whose a page is, which does not change while a block is in use. Every
/// worker that frees a block reads it, so it has a cache line apart from what
/// the owner writes.
#[repr(align(128))]
struct Owner(*const Heap);

const _: () = assert!(size_of::<Page>() <= FIRST && FIRST.is_multiple_of(STEP));

/// A freed block. A late retain or release of its object is a count error
/// until the block is used again: the first word is a count of zero, and
/// the second, where a long string's buffer has its count, is as no count is.
#[repr(C)]
struct Free {
    count: i64,
    next: Next,
}

/// The freed block after one, or null, with both top bits of the address set:
/// as a count, that of a freed object (`count`'s `POISON`).
#[repr(transparent)]
#[derive(Clone, Copy)]
struct Next(*mut Free);

impl Next {
    const TOP: usize = 0b11 << 62;

    #[inline(always)]
    fn of(p: *mut Free) -> Next {
        Next(p.map_addr(|a| a | Next::TOP))
    }

    #[inline(always)]
    fn get(self) -> *mut Free {
        self.0.map_addr(|a| a & !Next::TOP)
    }
}

impl Page {
    /// The page that holds the pool's block `b`.
    #[inline(always)]
    fn of(b: *mut u8) -> *mut Page {
        b.map_addr(|a| a & !(PAGE - 1)).cast()
    }

    /// A block of page `p`, or null when all are in use.
    ///
    /// # Safety
    /// `p` is a page of a pool, in use for some size.
    #[inline(always)]
    unsafe fn take(p: *mut Page) -> *mut u8 {
        // SAFETY: the header is live, a block on `free` is the page's and
        // unused, and `fresh` stays inside the page.
        unsafe {
            let b = (*p).free;
            if !b.is_null() {
                (*p).free = (*b).next.get();
                (*p).used += 1;
                return b.cast();
            }
            let at = (*p).fresh;
            if (at + (*p).size) as usize > PAGE {
                return core::ptr::null_mut();
            }
            (*p).fresh = at + (*p).size;
            (*p).used += 1;
            p.cast::<u8>().add(at as usize)
        }
    }
}

/// A list of pages.
struct Pages(AtomicPtr<Page>);

impl Pages {
    const fn new() -> Pages {
        Pages(AtomicPtr::new(core::ptr::null_mut()))
    }

    /// Adds `p`, which is on no list.
    ///
    /// # Safety
    /// `p`'s header is live.
    unsafe fn push(&self, p: *mut Page) {
        let head = self.0.load(Relaxed);
        // SAFETY: as above, and every page listed has a live header.
        unsafe {
            (*p).prev = core::ptr::null_mut();
            (*p).next = head;
            if !head.is_null() {
                (*head).prev = p;
            }
        }
        self.0.store(p, Relaxed);
    }

    /// Takes off `p`, which is on this list.
    ///
    /// # Safety
    /// `p`'s header is live.
    unsafe fn remove(&self, p: *mut Page) {
        // SAFETY: as for `push`.
        unsafe {
            let (prev, next) = ((*p).prev, (*p).next);
            if prev.is_null() {
                self.0.store(next, Relaxed);
            } else {
                (*prev).next = next;
            }
            if !next.is_null() {
                (*next).prev = prev;
            }
        }
    }

    fn pop(&self) -> Option<*mut Page> {
        let p = self.0.load(Relaxed);
        if p.is_null() {
            return None;
        }
        // SAFETY: a page on the list has a live header.
        unsafe { self.remove(p) };
        Some(p)
    }
}

/// The reservation, and its pages that no worker uses.
struct Space {
    /// The first page; [`Space::NOWHERE`] until, and unless, the host gave
    /// the bytes.
    base: AtomicPtr<u8>,
    /// The bytes of all pages, less than `NOWHERE`.
    len: usize,
    /// Held to change what follows, and `base`.
    lock: Gate,
    /// Whether the host was asked for the bytes.
    asked: AtomicBool,
    /// How many of them have been cut into pages.
    cut: AtomicUsize,
    /// Pages with no block in use, `kept` of them.
    empty: Pages,
    kept: AtomicUsize,
    /// Pages with no block in use whose memory the host has back.
    returned: Pages,
    /// Held to change whether a heap's worker sleeps, or to use the heap of
    /// one that does.
    sleep: Lock,
    /// The heaps whose workers slept once, each before the next.
    sleepers: AtomicPtr<Heap>,
    #[cfg(test)]
    host: tests::Host,
}

impl Space {
    /// Past every address, by more than the bytes of any pool: so a thread
    /// that has not yet seen `base` set takes no other allocator's block
    /// for the pool's.
    const NOWHERE: usize = 1 << 63;

    /// One that will reserve `bytes` for its pages.
    const fn new(bytes: usize) -> Space {
        Space {
            base: AtomicPtr::new(core::ptr::without_provenance_mut(Space::NOWHERE)),
            len: bytes,
            lock: Gate::new(),
            asked: AtomicBool::new(false),
            cut: AtomicUsize::new(0),
            empty: Pages::new(),
            kept: AtomicUsize::new(0),
            returned: Pages::new(),
            sleep: Lock::new(),
            sleepers: AtomicPtr::new(null_mut()),
            #[cfg(test)]
            host: tests::Host::new(),
        }
    }

    /// The page of the pool that holds `b`; `None` for another
    /// allocator's block.
    #[inline(always)]
    fn holds(&self, b: *mut u8) -> Option<*mut Page> {
        let at = b.addr().wrapping_sub(self.base.load(Relaxed).addr());
        (at < self.len).then(|| Page::of(b))
    }

    /// Whether [`Space::page`] would find none, as when the host refused
    /// the bytes and each block is asked for here first.
    fn spent(&self) -> bool {
        self.uncut() < PAGE && self.all_used()
    }

    /// Whether no page cut is free, as far as the calling worker sees.
    fn all_used(&self) -> bool {
        self.empty.0.load(Relaxed).is_null() && self.returned.0.load(Relaxed).is_null()
    }

    /// Puts what others freed of the pages of workers that sleep back in those
    /// pages, which may leave some empty.
    fn wring(&self) {
        let _held = self.sleep.lock();
        let mut at = self.sleepers.load(Relaxed).cast_const();
        // SAFETY: a heap lasts. One whose worker sleeps is the lock's.
        while let Some(h) = unsafe { at.as_ref() } {
            if h.others.asleep.load(Relaxed) {
                h.collect(self);
            }
            at = h.others.sleeper.load(Relaxed);
        }
    }

    /// The bytes not yet cut into pages.
    fn uncut(&self) -> usize {
        self.len.saturating_sub(self.cut.load(Relaxed))
    }

    /// A page with no block in use, for its caller alone.
    fn page(&self) -> Option<*mut Page> {
        if self.spent() {
            return None;
        }
        let cut = {
            let _held = self.lock.lock();
            if let Some(p) = self.empty.pop() {
                self.kept.store(self.kept.load(Relaxed) - 1, Relaxed);
                return Some(p);
            }
            if let Some(p) = self.returned.pop() {
                return Some(p);
            }
            self.cut()?
        };
        if !self.open(cut) {
            // The host has no more memory to promise: it is not asked again.
            // Under the lock, or a worker that saw room would cut past the end.
            let _held = self.lock.lock();
            self.cut.store(self.len, Relaxed);
            return None;
        }
        Some(cut.cast())
    }

    /// Makes page `p`, just cut, memory; false when the host refuses.
    fn open(&self, p: *mut u8) -> bool {
        #[cfg(test)]
        if self
            .host
            .refuses(p.addr() - self.base.load(Relaxed).addr() >= self.len)
        {
            return false;
        }
        crate::stacks::open(p, PAGE)
    }

    /// The next page never used, not yet open, or `None` past the last. The
    /// lock is held.
    fn cut(&self) -> Option<*mut u8> {
        if !self.asked.swap(true, Relaxed) {
            // A page more than asked, so that whole pages start at a
            // multiple of their size.
            let Some(at) = self.len.checked_add(PAGE).and_then(crate::stacks::reserve) else {
                self.cut.store(self.len, Relaxed);
                return None;
            };
            self.base
                .store(at.map_addr(|a| a.next_multiple_of(PAGE)), Relaxed);
        }
        if self.uncut() < PAGE {
            return None;
        }
        // Where a test's other workers may come in between.
        #[cfg(test)]
        std::thread::yield_now();
        let cut = self.cut.fetch_add(PAGE, Relaxed);
        Some(self.base.load(Relaxed).wrapping_add(cut))
    }

    /// Takes back page `p`, whose blocks are all free and which is on no
    /// list.
    fn put(&self, p: *mut Page) {
        {
            let _held = self.lock.lock();
            let kept = self.kept.load(Relaxed);
            if kept < KEEP {
                self.kept.store(kept + 1, Relaxed);
                // SAFETY: the caller's page, on no list.
                unsafe { self.empty.push(p) };
                return;
            }
        }
        give_back(p);
        let _held = self.lock.lock();
        // SAFETY: as above.
        unsafe { self.returned.push(p) };
    }
}

/// A worker's part of the pool: the pages it owns that have a block free.
pub(crate) struct Heap {
    /// The page each size takes its blocks from, or null.
    current: [AtomicPtr<Page>; CLASSES],
    /// The other pages of each size that have a block free and one in use.
    partial: [Pages; CLASSES],
    others: Others,
}

/// What other workers write of a heap, on a cache line of its own.
#[repr(align(128))]
struct Others {
    /// Blocks of its pages that they freed.
    freed: AtomicPtr<Free>,
    /// Whether its worker sleeps, and another may use it ([`Space::sleep`]).
    asleep: AtomicBool,
    /// Whether it is one of [`Space::sleepers`], and the next of them.
    listed: AtomicBool,
    sleeper: AtomicPtr<Heap>,
}

impl Heap {
    pub(crate) const fn new() -> Heap {
        Heap {
            current: [const { AtomicPtr::new(null_mut()) }; CLASSES],
            partial: [const { Pages::new() }; CLASSES],
            others: Others {
                freed: AtomicPtr::new(null_mut()),
                asleep: AtomicBool::new(false),
                listed: AtomicBool::new(false),
                sleeper: AtomicPtr::new(null_mut()),
            },
        }
    }

    /// A block of at least `n` bytes from the page in turn; null when that
    /// has none.
    #[inline(always)]
    fn at_hand(&self, n: usize) -> *mut u8 {
        let Some(p) = self.current.get(n.saturating_sub(1) / STEP) else {
            return null_mut();
        };
        let p = p.load(Relaxed);
        if p.is_null() {
            return p.cast();
        }
        // SAFETY: a class's current page is in use for its size.
        unsafe { Page::take(p) }
    }

    /// A block of at least `n` bytes; null when `n` is past [`LARGEST`] or
    /// the pool has no room.
    fn take(&self, space: &Space, n: usize) -> *mut u8 {
        let b = self.at_hand(n);
        if !b.is_null() {
            return b;
        }
        let class = n.saturating_sub(1) / STEP;
        let (Some(current), Some(partial)) = (self.current.get(class), self.partial.get(class))
        else {
            return null_mut();
        };
        let old = current.load(Relaxed);
        let others = self.collect(space);
        if !old.is_null() {
            // SAFETY: the current page's header is live.
            unsafe {
                let b = if others { Page::take(old) } else { null_mut() };
                if !b.is_null() {
                    return b;
                }
                (*old).full = true;
            }
        }
        let p = partial
            .pop()
            .or_else(|| self.page(space, (class + 1) * STEP))
            .unwrap_or(null_mut());
        current.store(p, Relaxed);
        if p.is_null() {
            return p.cast();
        }
        // SAFETY: a page with a free block, of this class's size.
        unsafe { Page::take(p) }
    }

    /// A page of its own with no block in use, set up for blocks of `size`
    /// bytes.
    fn page(&self, space: &Space, size: usize) -> Option<*mut Page> {
        let p = space.page()?;
        // SAFETY: a page of the pool that nothing uses.
        unsafe {
            p.write(Page {
                free: null_mut(),
                used: 0,
                fresh: FIRST as u32,
                size: size as u32,
                full: false,
                next: null_mut(),
                prev: null_mut(),
                owner: Owner(self),
            });
        }
        Some(p)
    }

    /// Takes back `b`; false when it is not the pool's.
    #[inline(always)]
    fn give(&self, space: &Space, b: *mut u8) -> bool {
        let Some(p) = space.holds(b) else {
            return false;
        };
        // SAFETY: the header of the page of a block in use.
        let owner = unsafe { (*p).owner.0 };
        if core::ptr::eq(owner, self) {
            self.put(space, p, b);
        } else {
            // SAFETY: a page's owner is a heap, and a heap lasts.
            unsafe { (*owner).give_from_afar(b) };
        }
        true
    }

    /// Whether a block of `n` bytes needs a page while none is free, and some
    /// worker slept: [`Space::wring`] may then find one.
    fn wants_page(&self, space: &Space, n: usize) -> bool {
        !space.sleepers.load(Relaxed).is_null()
            && space.all_used()
            && (self.partial.get(n.saturating_sub(1) / STEP))
                .is_some_and(|p| p.0.load(Relaxed).is_null())
    }

    /// Another worker frees `b`, a block of a page of this heap's. Its page
    /// may be the next worker's as soon as `b` is on the list.
    #[cold]
    #[inline(never)]
    fn give_from_afar(&self, b: *mut u8) {
        let b: *mut Free = b.cast();
        let mut first = self.others.freed.load(Relaxed);
        loop {
            // SAFETY: a block in use, which its owner gives up.
            unsafe {
                b.write(Free {
                    count: 0,
                    next: Next::of(first),
                });
            }
            match self
                .others
                .freed
                .compare_exchange_weak(first, b, Release, Relaxed)
            {
                Ok(_) => return,
                Err(now) => first = now,
            }
        }
    }

    /// Puts the blocks that other workers freed back in their pages; false
    /// when there are none.
    fn collect(&self, space: &Space) -> bool {
        if self.others.freed.load(Relaxed).is_null() {
            return false;
        }
        let mut b = self.others.freed.swap(null_mut(), Acquire);
        while !b.is_null() {
            // SAFETY: a freed block of a page of this heap's, which `put`
            // may write.
            let next = unsafe { (*b).next.get() };
            self.put(space, Page::of(b.cast()), b.cast());
            b = next;
        }
        true
    }

    /// The worker whose heap this is does `sleep`, and makes and frees nothing
    /// there. Meanwhile others that need a page put back what was freed of its
    /// pages ([`Space::wring`]), which would stay out of use until it wakes.
    fn sleeps(&self, space: &Space, sleep: impl FnOnce()) {
        self.collect(space);
        {
            let _held = space.sleep.lock();
            self.others.asleep.store(true, Relaxed);
            if !self.others.listed.swap(true, Relaxed) {
                self.others
                    .sleeper
                    .store(space.sleepers.load(Relaxed), Relaxed);
                space
                    .sleepers
                    .store(core::ptr::from_ref(self).cast_mut(), Relaxed);
            }
        }
        sleep();
        let _held = space.sleep.lock();
        self.others.asleep.store(false, Relaxed);
    }

    /// Lists `b`, a block of its page `p`, as free.
    #[inline(always)]
    fn put(&self, space: &Space, p: *mut Page, b: *mut u8) {
        // SAFETY: a block no longer in use, and the header of its page.
        let turned = unsafe {
            b.cast::<Free>().write(Free {
                count: 0,
                next: Next::of((*p).free),
            });
            (*p).free = b.cast();
            (*p).used -= 1;
            (*p).used == 0 || (*p).full
        };
        if turned {
            self.turned(space, p);
        }
    }

    /// Lists page `p` anew: a block of it was freed that is its first free
    /// one or its last in use.
    #[inline(never)]
    fn turned(&self, space: &Space, p: *mut Page) {
        // SAFETY: the header is live.
        let (size, full) = unsafe { ((*p).size as usize, (*p).full) };
        let class = size / STEP - 1;
        let (Some(current), Some(partial)) = (self.current.get(class), self.partial.get(class))
        else {
            return;
        };
        if full {
            // SAFETY: a full page is on no list, and holds other blocks
            // still in use: a page has room for many.
            unsafe {
                (*p).full = false;
                partial.push(p);
            }
            return;
        }
        if current.load(Relaxed) == p {
            return;
        }
        // SAFETY: a page neither full nor current is on its size's list.
        unsafe { partial.remove(p) };
        space.put(p);
    }
}

#[cfg(any(test, agl_sanitize, agl_sanitize_thread))]
pub(crate) use plain::*;
#[cfg(not(any(test, agl_sanitize, agl_sanitize_thread)))]
pub(crate) use pooled::*;

/// The blocks of a program's counted objects.
#[cfg(not(any(test, agl_sanitize, agl_sanitize_thread)))]
mod pooled {
    use super::{Heap, Space};
    use crate::sys;

    /// Address space, not memory: what no object used costs nothing.
    static SPACE: Space = Space::new(64 << 30);

    /// A block of `n` bytes, aligned to 16, from the calling worker's heap
    /// `h`. Ends the program when there is no memory.
    #[inline(always)]
    pub(crate) fn alloc(h: &Heap, n: usize) -> *mut u8 {
        let b = h.at_hand(n);
        if b.is_null() { more(h, n) } else { b }
    }

    /// [`alloc`] when no block is at hand. Out of line, so that it alone
    /// needs a stack frame.
    #[cold]
    #[inline(never)]
    fn more(h: &Heap, n: usize) -> *mut u8 {
        if h.wants_page(&SPACE, n) {
            wring();
        }
        let b = h.take(&SPACE, n);
        if b.is_null() { sys::alloc(n) } else { b }
    }

    /// [`Space::wring`] with no argument: with one, LLVM passes the space on to
    /// what a release of a block calls too, and `binary-trees` runs 6% slower.
    #[cold]
    #[inline(never)]
    fn wring() {
        SPACE.wring();
    }

    /// Frees block `b`, from any worker's [`alloc`]; `h` is the caller's.
    #[inline(always)]
    pub(crate) fn free(h: &Heap, b: *mut u8) {
        if !h.give(&SPACE, b) {
            sys::free_raw(b);
        }
    }

    /// The calling worker, whose heap is `h`, is about to wait: takes back
    /// what others freed, which may leave pages for them to use.
    pub(crate) fn waits(h: &Heap) {
        h.collect(&SPACE);
    }

    /// The calling worker, whose heap is `h`, sleeps in `sleep`: as [`waits`],
    /// but what others free meanwhile is of use to them.
    pub(crate) fn sleeps(h: &Heap, sleep: impl FnOnce()) {
        h.sleeps(&SPACE, sleep);
    }

    /// The bytes block `b`, from [`alloc`], has room for.
    pub(crate) fn size(b: *mut u8) -> usize {
        match SPACE.holds(b) {
            // SAFETY: the header of a page in use.
            Some(p) => unsafe { (*p).size as usize },
            None => sys::block_size(b),
        }
    }
}

/// Every block from `sys`, for the unit tests and the sanitizers to see.
#[cfg(any(test, agl_sanitize, agl_sanitize_thread))]
mod plain {
    use super::Heap;
    use crate::sys;

    pub(crate) fn alloc(_: &Heap, n: usize) -> *mut u8 {
        sys::alloc(n)
    }

    pub(crate) fn free(_: &Heap, b: *mut u8) {
        sys::free_raw(b);
    }

    pub(crate) fn waits(_: &Heap) {}

    // reason: the unit tests build without the caller.
    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn sleeps(_: &Heap, sleep: impl FnOnce()) {
        sleep();
    }

    pub(crate) fn size(b: *mut u8) -> usize {
        sys::block_size(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::threads::{Meeting, at_once};
    use core::sync::atomic::Ordering::AcqRel;

    /// The host of a test's [`Space`], which may refuse memory.
    pub(super) struct Host {
        /// Whether it refuses the next page.
        refuse: AtomicBool,
        /// Whether it was asked for a page past the space's last.
        strayed: AtomicBool,
    }

    impl Host {
        pub(super) const fn new() -> Host {
            Host {
                refuse: AtomicBool::new(false),
                strayed: AtomicBool::new(false),
            }
        }

        /// Whether it refuses a page, one `past` the last always.
        pub(super) fn refuses(&self, past: bool) -> bool {
            self.strayed.fetch_or(past, Relaxed);
            self.refuse.swap(false, Relaxed) || past
        }
    }

    /// A space with one worker's heap, for the tests that need no second.
    struct Pool {
        space: Space,
        heap: Heap,
    }

    impl Pool {
        fn new(bytes: usize) -> Pool {
            Pool {
                space: Space::new(bytes),
                heap: Heap::new(),
            }
        }

        fn take(&self, n: usize) -> *mut u8 {
            self.heap.take(&self.space, n)
        }

        fn give(&self, b: *mut u8) -> bool {
            self.heap.give(&self.space, b)
        }
    }

    /// How many blocks of `size` bytes a page holds.
    fn room(size: usize) -> usize {
        (PAGE - FIRST) / size
    }

    /// `n` blocks of `size` bytes, none of them null.
    fn blocks(pool: &Pool, size: usize, n: usize) -> Vec<*mut u8> {
        let got: Vec<_> = (0..n).map(|_| pool.take(size)).collect();
        assert!(got.iter().all(|b| !b.is_null()));
        got
    }

    fn give_all(pool: &Pool, blocks: Vec<*mut u8>) {
        for b in blocks {
            assert!(pool.give(b));
        }
    }

    fn pages_cut(pool: &Pool) -> usize {
        pool.space.cut.load(Relaxed) / PAGE
    }

    #[test]
    fn each_size_gets_blocks_of_its_own_with_room_for_it() {
        let pool = Pool::new(64 * PAGE);
        let mut got = Vec::new();
        for n in 1..=LARGEST {
            let b = pool.take(n);
            assert!(!b.is_null() && b.addr().is_multiple_of(STEP), "{n} bytes");
            // SAFETY: a block of at least `n` bytes.
            unsafe { b.write_bytes(n as u8, n) };
            got.push((b, n));
        }
        for (b, n) in got {
            // SAFETY: as above.
            let bytes = unsafe { core::slice::from_raw_parts(b, n) };
            assert!(bytes.iter().all(|&x| x == n as u8), "{n} bytes");
        }
    }

    #[test]
    fn a_freed_block_is_next_with_a_count_of_zero() {
        let pool = Pool::new(PAGE);
        let (a, b) = (pool.take(24), pool.take(24));
        // SAFETY: a block of 24 bytes.
        unsafe { a.cast::<i64>().write(1) };
        assert!(pool.give(a));
        // SAFETY: the pool's memory stays mapped.
        assert_eq!(unsafe { a.cast::<i64>().read() }, 0);
        assert_eq!(pool.take(32), a);
        assert_ne!(pool.take(32), b);
    }

    /// A buffer of over 256 bytes keeps its count in a block's second word.
    #[test]
    fn a_late_retain_of_a_freed_long_buffer_is_a_count_error() {
        let pool = Pool::new(PAGE);
        let (a, b) = (pool.take(300), pool.take(300));
        // The last freed, and one that names the block freed before it.
        for block in [a, b] {
            assert!(pool.give(block));
            // SAFETY: a block of 304 bytes, whose memory stays mapped.
            let count = unsafe { block.add(8) };
            let late = std::panic::catch_unwind(|| crate::count::retain(count));
            assert!(late.is_err());
            let late = std::panic::catch_unwind(|| crate::count::release(count, None));
            assert!(late.is_err());
        }
        assert_eq!([pool.take(300), pool.take(300)], [b, a]);
    }

    #[test]
    fn a_page_that_was_full_serves_again_after_a_free() {
        let pool = Pool::new(2 * PAGE);
        let first = blocks(&pool, 512, room(512));
        let second = blocks(&pool, 512, room(512));
        assert!(pool.take(512).is_null(), "both pages are full");
        let (a, b) = (first[3], second[5]);
        assert!(pool.give(a) && pool.give(b));
        let mut again = [pool.take(512), pool.take(512)];
        again.sort();
        let mut want = [a, b];
        want.sort();
        assert_eq!(again, want);
        assert!(pool.take(512).is_null());
    }

    #[test]
    fn a_page_left_empty_serves_another_size() {
        let pool = Pool::new(8 * PAGE);
        give_all_of(&pool, 32, 3);
        assert_eq!(pages_cut(&pool), 3);
        // The page 32 bytes still takes from stays its own.
        blocks(&pool, 48, 2 * room(48));
        assert_eq!(pages_cut(&pool), 3);
        blocks(&pool, 48, 1);
        assert_eq!(pages_cut(&pool), 4);
    }

    /// Fills `pages` pages with blocks of `size` bytes and frees them.
    fn give_all_of(pool: &Pool, size: usize, pages: usize) {
        let all = blocks(pool, size, pages * room(size));
        give_all(pool, all);
    }

    #[test]
    fn pages_past_those_kept_give_their_memory_back_and_serve_again() {
        let pages = KEEP + 8;
        let pool = Pool::new(pages * PAGE);
        let all = blocks(&pool, 512, pages * room(512));
        for &b in &all {
            // SAFETY: a block of 512 bytes.
            unsafe { b.write_bytes(1, 512) };
        }
        give_all(&pool, all);
        assert_eq!(pool.space.kept.load(Relaxed), KEEP);
        let back = pool.space.returned.0.load(Relaxed);
        assert!(!back.is_null());
        // Linux takes the bytes at once, macOS when it needs them.
        // SAFETY: the last host page of a page no block is in.
        #[cfg(not(target_os = "macos"))]
        assert_eq!(unsafe { back.cast::<u8>().add(PAGE - 512).read() }, 0);
        assert!(give_back(back), "the host takes it");
        let all = blocks(&pool, 512, pages * room(512));
        for (i, &b) in all.iter().enumerate() {
            // SAFETY: a block of 512 bytes.
            unsafe { b.cast::<usize>().write(i) };
        }
        for (i, &b) in all.iter().enumerate() {
            // SAFETY: as above.
            assert_eq!(unsafe { b.cast::<usize>().read() }, i);
        }
        assert_eq!(pages_cut(&pool), pages);
        assert_eq!(pool.space.kept.load(Relaxed), 0);
    }

    #[test]
    fn what_the_pool_cannot_hold_is_left_to_another_allocator() {
        let pool = Pool::new(PAGE);
        let mut own = 0u64;
        assert!(!pool.give((&raw mut own).cast()), "before it has a page");
        assert!(pool.take(LARGEST + 1).is_null());
        assert!(!pool.take(16).is_null());
        assert!(pool.take(32).is_null(), "its one page is for 16 bytes");
        assert!(!pool.give((&raw mut own).cast()));
        for ask in [usize::MAX, usize::MAX / 2] {
            let refused = Pool::new(ask);
            assert!(refused.take(16).is_null());
            assert!(refused.take(16).is_null(), "it does not ask again");
        }
    }

    /// Every block of a new page of `h`'s, for blocks of 512 bytes.
    fn page_of(space: &Space, h: &Heap) -> Vec<*mut u8> {
        let got: Vec<_> = (0..room(512)).map(|_| h.take(space, 512)).collect();
        assert!(got.iter().all(|b| !b.is_null()));
        assert!(got.iter().all(|&b| Page::of(b) == Page::of(got[0])));
        got
    }

    #[test]
    fn a_block_another_worker_frees_serves_its_pages_owner() {
        let space = Space::new(2 * PAGE);
        let (a, b) = (Heap::new(), Heap::new());
        let of_a = page_of(&space, &a);
        assert!(b.give(&space, of_a[3]) && b.give(&space, of_a[7]));
        let of_b = page_of(&space, &b);
        assert!(!of_b.contains(&of_a[3]));
        assert!(b.take(&space, 512).is_null(), "no page is left for it");
        // The owner's own page serves again, the last freed first.
        assert_eq!(a.take(&space, 512), of_a[3]);
        assert_eq!(a.take(&space, 512), of_a[7]);
        assert!(a.take(&space, 512).is_null());
        // One of a page that is full and no longer the one in turn.
        assert!(b.give(&space, of_a[5]));
        assert_eq!(a.take(&space, 512), of_a[5]);
    }

    #[test]
    fn a_page_left_empty_serves_another_worker() {
        let space = Space::new(2 * PAGE);
        let (a, b) = (Heap::new(), Heap::new());
        let (first, second) = (page_of(&space, &a), page_of(&space, &a));
        for &x in first.iter().chain(&second) {
            assert!(b.give(&space, x));
        }
        assert!(b.take(&space, 32).is_null(), "the owner has not looked");
        assert!(a.collect(&space));
        assert!(!a.collect(&space));
        let x = b.take(&space, 32);
        assert_eq!(Page::of(x), Page::of(first[0]));
        // It is the other worker's now.
        assert!(a.give(&space, x));
        assert!(b.collect(&space));
    }

    #[test]
    fn a_page_freed_while_its_owner_sleeps_serves_who_needs_one() {
        let space = Space::new(2 * PAGE);
        let (a, b) = (Heap::new(), Heap::new());
        // As `pooled::more`.
        let take = |n| {
            if b.wants_page(&space, n) {
                space.wring();
            }
            b.take(&space, n)
        };
        let (first, second) = (page_of(&space, &a), page_of(&space, &a));
        for &x in first.iter().chain(&second) {
            assert!(b.give(&space, x));
        }
        assert!(take(32).is_null(), "the owner is awake");
        // What is there as it falls asleep, and what comes later.
        a.sleeps(&space, || {
            let x = take(32);
            assert_eq!(Page::of(x), Page::of(first[0]));
            assert!(take(512).is_null(), "it kept the page in turn");
        });
        let more = page_of(&space, &a);
        assert_eq!(Page::of(more[0]), Page::of(second[0]));
        a.sleeps(&space, || {
            more.iter().for_each(|&x| assert!(b.give(&space, x)));
            assert!(!a.others.freed.load(Relaxed).is_null());
            assert!(take(512).is_null());
            assert!(a.others.freed.load(Relaxed).is_null(), "put back for it");
        });
        assert!(!a.take(&space, 512).is_null());
    }

    /// Two workers sleep and wake while two others free into their pages and
    /// look through their heaps. Run under the thread sanitizer too.
    #[test]
    fn a_heap_is_its_workers_again_once_it_wakes() {
        const WORKERS: usize = 4;
        let space = Space::new(256 * PAGE);
        let heaps = [const { Heap::new() }; WORKERS];
        let slots: Vec<AtomicPtr<u8>> = (0..1 << 12).map(|_| AtomicPtr::default()).collect();
        at_once(WORKERS, |i| {
            for round in 0..300 {
                let seed = (round * WORKERS + i + 1) as u64;
                trades(&space, &heaps[i], &slots, seed, 500);
                if i < 2 {
                    heaps[i].sleeps(&space, std::thread::yield_now);
                } else {
                    space.wring();
                }
            }
        });
        for slot in slots {
            let b = slot.into_inner();
            if !b.is_null() {
                frees(&space, &heaps[0], b);
            }
        }
        for h in &heaps {
            h.collect(&space);
            assert!(h.partial.iter().all(|l| l.0.load(Relaxed).is_null()));
        }
    }

    /// Workers trade blocks through `slots`: each puts one it filled in a
    /// slot, then checks and frees the one that was there, which may be any
    /// worker's. In every other wave it puts none, so that pages empty.
    fn trades(space: &Space, h: &Heap, slots: &[AtomicPtr<u8>], seed: u64, turns: usize) {
        let mut x = seed;
        for turn in 0..turns {
            // xorshift64
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let mut b = null_mut();
            if (turn / slots.len()).is_multiple_of(2) {
                // Of few sizes, so that each has many pages.
                let n = LARGEST - (x >> 8) as usize % (4 * STEP);
                b = h.take(space, n);
                assert!(!b.is_null());
                // SAFETY: a block of at least `n` bytes.
                unsafe {
                    b.write_bytes(n as u8, n);
                    b.cast::<u16>().write(n as u16);
                }
            }
            let was = slots[(x >> 32) as usize % slots.len()].swap(b, AcqRel);
            if !was.is_null() {
                frees(space, h, was);
            }
        }
    }

    /// Checks that `b` holds what [`trades`] wrote, and frees it.
    fn frees(space: &Space, h: &Heap, b: *mut u8) {
        // SAFETY: a block in use, of the bytes its first two say.
        unsafe {
            let n = usize::from(b.cast::<u16>().read());
            let bytes = core::slice::from_raw_parts(b, n);
            assert!(bytes[2..].iter().all(|&y| y == n as u8));
        }
        assert!(h.give(space, b));
    }

    /// Run under the thread sanitizer too, by `sanitize.sh`.
    #[test]
    fn workers_free_each_others_blocks() {
        const WORKERS: usize = 4;
        let space = Space::new(1024 * PAGE);
        let heaps = [const { Heap::new() }; WORKERS];
        let slots: Vec<AtomicPtr<u8>> = (0..1 << 14).map(|_| AtomicPtr::default()).collect();
        at_once(WORKERS, |i| {
            trades(&space, &heaps[i], &slots, i as u64 + 1, 200_000);
        });
        for slot in slots {
            let b = slot.into_inner();
            if !b.is_null() {
                frees(&space, &heaps[0], b);
            }
        }
        // Every page is free or the one its worker takes some size from.
        let mut pages = 0;
        for h in &heaps {
            h.collect(&space);
            assert!(h.partial.iter().all(|l| l.0.load(Relaxed).is_null()));
            for p in h.current.iter().map(|p| p.load(Relaxed)) {
                // SAFETY: null or a page in use.
                if let Some(p) = unsafe { p.as_ref() } {
                    assert_eq!(p.used, 0);
                    pages += 1;
                }
            }
        }
        pages += unused(&space);
        assert_eq!(pages * PAGE, space.cut.load(Relaxed));
        assert!(pages > WORKERS * 4, "some page emptied");
    }

    /// How many pages `space` lists.
    fn unused(space: &Space) -> usize {
        let mut n = 0;
        for list in [&space.empty, &space.returned] {
            let mut p = list.0.load(Relaxed);
            while !p.is_null() {
                // SAFETY: a page on a list.
                p = unsafe { (*p).next };
                n += 1;
            }
        }
        n
    }

    /// Under the thread sanitizer this finds a list of pages used without
    /// the lock, which [`workers_free_each_others_blocks`] seldom does.
    #[test]
    fn workers_pass_pages_on() {
        const WORKERS: usize = 4;
        const EACH: usize = 3;
        let space = Space::new(WORKERS * EACH * PAGE);
        let heaps = [const { Heap::new() }; WORKERS];
        at_once(WORKERS, |i| {
            for _ in 0..5_000 {
                let got = [(); EACH].map(|()| heaps[i].page(&space, LARGEST).unwrap());
                for p in got {
                    // SAFETY: a page that is this worker's alone.
                    assert!(core::ptr::eq(unsafe { (*p).owner.0 }, &heaps[i]));
                    space.put(p);
                }
            }
        });
        assert_eq!(unused(&space) * PAGE, space.cut.load(Relaxed));
        assert_eq!(unused(&space), space.kept.load(Relaxed));
    }

    #[test]
    fn a_page_refused_to_one_worker_sends_no_other_past_the_last() {
        const WORKERS: usize = 4;
        let spaces: Vec<Space> = (0..3_000).map(|_| Space::new(8 * PAGE)).collect();
        for space in &spaces {
            space.host.refuse.store(true, Relaxed);
        }
        let all = Meeting::new(WORKERS);
        at_once(WORKERS, |_| {
            for (i, space) in spaces.iter().enumerate() {
                all.wait(i + 1);
                while space.page().is_some() {}
            }
        });
        let strayed = |s: &&Space| s.host.strayed.load(Relaxed);
        assert_eq!(spaces.iter().filter(strayed).count(), 0);
        assert!(spaces.iter().all(|s| s.spent()));
    }

    /// The fault the script needs the thread sanitizer to report: a worker
    /// that does not ask whose page it frees into.
    #[cfg(agl_sanitize_bug)]
    #[test]
    fn seeded_free_into_anothers_page() {
        let space = Space::new(PAGE);
        let (a, b) = (Heap::new(), Heap::new());
        let theirs: Vec<_> = (0..100)
            .map(|_| AtomicPtr::new(a.take(&space, 16)))
            .collect();
        at_once(2, |i| {
            for x in &theirs {
                if i == 0 {
                    a.take(&space, 16);
                } else {
                    let x = x.load(Relaxed);
                    b.put(&space, Page::of(x), x);
                }
            }
        });
    }

    #[test]
    fn blocks_keep_their_bytes_through_mixed_frees() {
        let pool = Pool::new(256 * PAGE);
        let mut live: Vec<(*mut u8, usize, u8)> = Vec::new();
        let mut x = 1u64;
        for step in 0..200_000u32 {
            // xorshift64
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            // Grows and shrinks in waves, so pages fill and empty.
            let grow = if step % 40_000 < 20_000 { 3 } else { 1 };
            if live.is_empty() || x % 4 < grow {
                let n = 16 + (x >> 8) as usize % (LARGEST - 15);
                let (b, tag) = (pool.take(n), (x >> 32) as u8);
                assert!(!b.is_null());
                // SAFETY: a block of at least `n` bytes.
                unsafe { b.write_bytes(tag, n) };
                live.push((b, n, tag));
            } else {
                let (b, n, tag) = live.swap_remove((x >> 8) as usize % live.len());
                // SAFETY: as above, still in use.
                let bytes = unsafe { core::slice::from_raw_parts(b, n) };
                assert!(bytes.iter().all(|&y| y == tag), "step {step}");
                assert!(pool.give(b));
            }
        }
    }
}
