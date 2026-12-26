//! Where counted objects live (`count`; BK-123): a pool of small blocks,
//! and the C library's allocator for what is too large for it.
//!
//! The pool is one reservation of address space cut into pages of
//! [`PAGE`] bytes, each holding blocks of one size behind a header. An
//! address says whether a block is the pool's and which page holds it, so a
//! block carries no header of its own. A page whose blocks are all free
//! serves any size next, and past [`KEEP`] such pages the rest give their
//! memory back to the host.
//!
//! One worker makes and frees every counted object, so nothing here locks;
//! what a helper thread allocates comes from `sys`. A build with a
//! sanitizer leaves the pool out: it must see each block made and freed.

use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering::Relaxed};

/// A page's bytes; it starts at a multiple of them.
const PAGE: usize = 256 << 10;
/// Block sizes are multiples of this, and so are their addresses.
const STEP: usize = 16;
/// The largest block.
const LARGEST: usize = 512;
const CLASSES: usize = LARGEST / STEP;
/// Where a page's first block starts, past its header.
const FIRST: usize = 64;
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
}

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

struct Pool {
    /// The bytes to reserve; 0 once that was tried.
    ask: AtomicUsize,
    /// The first page, and the bytes of all pages: 0 until, and unless, the
    /// host gave them.
    base: AtomicPtr<u8>,
    len: AtomicUsize,
    /// How many of those bytes have been cut into pages.
    cut: AtomicUsize,
    /// The page each size takes its blocks from, or null.
    current: [AtomicPtr<Page>; CLASSES],
    /// The other pages of each size that have a block free and one in use.
    partial: [Pages; CLASSES],
    /// Pages with no block in use, `kept` of them.
    empty: Pages,
    kept: AtomicUsize,
    /// Pages with no block in use whose memory the host has back.
    returned: Pages,
}

impl Pool {
    /// A pool that will reserve `bytes` for its pages.
    const fn new(bytes: usize) -> Pool {
        Pool {
            ask: AtomicUsize::new(bytes),
            base: AtomicPtr::new(core::ptr::null_mut()),
            len: AtomicUsize::new(0),
            cut: AtomicUsize::new(0),
            current: [const { AtomicPtr::new(core::ptr::null_mut()) }; CLASSES],
            partial: [const { Pages::new() }; CLASSES],
            empty: Pages::new(),
            kept: AtomicUsize::new(0),
            returned: Pages::new(),
        }
    }

    /// A block of at least `n` bytes; null when `n` is past [`LARGEST`] or
    /// the pool has no room.
    #[inline(always)]
    fn take(&self, n: usize) -> *mut u8 {
        let class = n.saturating_sub(1) / STEP;
        let Some(current) = self.current.get(class) else {
            return core::ptr::null_mut();
        };
        let p = current.load(Relaxed);
        if !p.is_null() {
            // SAFETY: a class's current page is in use for its size.
            let b = unsafe { Page::take(p) };
            if !b.is_null() {
                return b;
            }
        }
        self.refill(class)
    }

    /// [`Pool::take`] once the current page of `class` has no block left.
    #[cold]
    #[inline(never)]
    fn refill(&self, class: usize) -> *mut u8 {
        let (Some(current), Some(partial)) = (self.current.get(class), self.partial.get(class))
        else {
            return core::ptr::null_mut();
        };
        let old = current.load(Relaxed);
        if !old.is_null() {
            // SAFETY: the current page's header is live.
            unsafe { (*old).full = true };
        }
        let p = partial
            .pop()
            .or_else(|| self.page((class + 1) * STEP))
            .unwrap_or(core::ptr::null_mut());
        current.store(p, Relaxed);
        if p.is_null() {
            return p.cast();
        }
        // SAFETY: a page with a free block, of this class's size.
        unsafe { Page::take(p) }
    }

    /// A page with no block in use, set up for blocks of `size` bytes.
    fn page(&self, size: usize) -> Option<*mut Page> {
        let p = if let Some(p) = self.empty.pop() {
            self.kept.store(self.kept.load(Relaxed) - 1, Relaxed);
            p
        } else if let Some(p) = self.returned.pop() {
            p
        } else {
            self.cut()?
        };
        // SAFETY: a page of the pool that nothing uses.
        unsafe {
            p.write(Page {
                free: core::ptr::null_mut(),
                used: 0,
                fresh: FIRST as u32,
                size: size as u32,
                full: false,
                next: core::ptr::null_mut(),
                prev: core::ptr::null_mut(),
            });
        }
        Some(p)
    }

    /// The next page never used, or `None` past the last.
    fn cut(&self) -> Option<*mut Page> {
        let ask = self.ask.swap(0, Relaxed);
        if ask > 0 {
            // A page more than asked, so that whole pages start at a
            // multiple of their size.
            let at = crate::stacks::reserve(ask.checked_add(PAGE)?)?;
            self.base
                .store(at.map_addr(|a| a.next_multiple_of(PAGE)), Relaxed);
            self.len.store(ask, Relaxed);
        }
        let cut = self.cut.load(Relaxed);
        if cut + PAGE > self.len.load(Relaxed) {
            return None;
        }
        let p = self.base.load(Relaxed).wrapping_add(cut);
        if !crate::stacks::open(p, PAGE) {
            // The host has no more memory to promise: it is not asked again.
            self.cut.store(self.len.load(Relaxed), Relaxed);
            return None;
        }
        self.cut.store(cut + PAGE, Relaxed);
        Some(p.cast())
    }

    /// The page of the pool that holds `b`; `None` for another
    /// allocator's block.
    #[inline(always)]
    fn holds(&self, b: *mut u8) -> Option<*mut Page> {
        let at = b.addr().wrapping_sub(self.base.load(Relaxed).addr());
        (at < self.len.load(Relaxed)).then(|| b.map_addr(|a| a & !(PAGE - 1)).cast())
    }

    /// Takes back `b`; false when it is not the pool's.
    #[inline(always)]
    fn give(&self, b: *mut u8) -> bool {
        let Some(p) = self.holds(b) else {
            return false;
        };
        // SAFETY: a block in use, which its owner gives up, and the header
        // of its page.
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
            self.turned(p);
        }
        true
    }

    /// Lists page `p` anew: a block of it was freed that is its first free
    /// one or its last in use.
    #[inline(never)]
    fn turned(&self, p: *mut Page) {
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
        let kept = self.kept.load(Relaxed);
        let list = if kept < KEEP {
            self.kept.store(kept + 1, Relaxed);
            &self.empty
        } else {
            give_back(p);
            &self.returned
        };
        // SAFETY: the page is on no list now.
        unsafe { list.push(p) };
    }
}

#[cfg(any(test, agl_sanitize, agl_sanitize_thread))]
pub(crate) use plain::*;
#[cfg(not(any(test, agl_sanitize, agl_sanitize_thread)))]
pub(crate) use pooled::*;

/// The blocks of a program's counted objects.
#[cfg(not(any(test, agl_sanitize, agl_sanitize_thread)))]
mod pooled {
    use super::Pool;
    use crate::sys;

    /// Address space, not memory: what no object used costs nothing.
    static POOL: Pool = Pool::new(64 << 30);

    /// A block of `n` bytes, aligned to 16. Ends the program when there is
    /// no memory.
    #[inline(always)]
    pub(crate) fn alloc(n: usize) -> *mut u8 {
        one_thread();
        let b = POOL.take(n);
        if b.is_null() { sys::alloc(n) } else { b }
    }

    /// Frees block `b`, from [`alloc`].
    #[inline(always)]
    pub(crate) fn free(b: *mut u8) {
        one_thread();
        if !POOL.give(b) {
            sys::free_raw(b);
        }
    }

    /// The bytes block `b`, from [`alloc`], has room for.
    pub(crate) fn size(b: *mut u8) -> usize {
        match POOL.holds(b) {
            // SAFETY: the header of a page in use.
            Some(p) => unsafe { (*p).size as usize },
            None => sys::block_size(b),
        }
    }

    /// A debug build ends the program when a second thread gets here.
    #[inline(always)]
    fn one_thread() {
        #[cfg(agl_audit)]
        {
            unsafe extern "C" {
                fn pthread_self() -> usize;
            }
            use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
            static WORKER: AtomicUsize = AtomicUsize::new(0);
            // SAFETY: libc `pthread_self`.
            let me = unsafe { pthread_self() };
            if WORKER
                .compare_exchange(0, me, Relaxed, Relaxed)
                .is_err_and(|w| w != me)
            {
                sys::err(b"agl: count error: an object was made or freed off the worker\n");
                crate::sys::die(3);
            }
        }
    }
}

/// Every block from `sys`, for the unit tests and the sanitizers to see.
#[cfg(any(test, agl_sanitize, agl_sanitize_thread))]
mod plain {
    use crate::sys;

    pub(crate) fn alloc(n: usize) -> *mut u8 {
        sys::alloc(n)
    }

    pub(crate) fn free(b: *mut u8) {
        sys::free_raw(b);
    }

    pub(crate) fn size(b: *mut u8) -> usize {
        sys::block_size(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        pool.cut.load(Relaxed) / PAGE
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
        assert_eq!(pool.kept.load(Relaxed), KEEP);
        let back = pool.returned.0.load(Relaxed);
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
        assert_eq!(pool.kept.load(Relaxed), 0);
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
