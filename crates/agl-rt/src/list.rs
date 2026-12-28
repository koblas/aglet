//! `List` buffers (DOC-SPEC 15 lowering table, "List"; design 713): a
//! pointer to `{ i64 count, i64 len, i64 cap, elements }`, elements inline
//! at `HEAD` bytes, `esize` bytes apart. The calls are type-erased: the
//! emitted code passes the element size and, for an element type that
//! holds counted storage, a function that retains one element and the drop
//! function of the list.
//!
//! A buffer with one owner is written in place (rule 3); a shared one is
//! copied first, its elements retained, and the copy replaces this
//! owner's reference to the original (design 714). Growth at one owner
//! moves the elements to a new buffer and frees the old.

use crate::count::{self, Drop};
use crate::sys::out_of_memory;
use core::sync::atomic::AtomicI64;

/// The header's size: count, len and cap.
pub(crate) const HEAD: usize = 24;

/// Retains one element at the pointer.
pub(crate) type Retain = Option<extern "C" fn(*mut u8)>;

/// Orders the elements at the two pointers for the context: negative,
/// zero or positive.
pub(crate) type Cmp = extern "C" fn(*mut u8, *const u8, *const u8) -> i32;

#[repr(C)]
pub(crate) struct Head {
    /// Other workers may change it while this one reads the rest.
    pub(crate) count: AtomicI64,
    pub(crate) len: i64,
    pub(crate) cap: i64,
}

fn head<'a>(l: *mut u8) -> &'a Head {
    // SAFETY: the emitted code passes a live list buffer.
    unsafe { &*l.cast::<Head>() }
}

/// The head of a list that the caller alone owns.
fn head_mut<'a>(l: *mut u8) -> &'a mut Head {
    // SAFETY: a live list buffer, which nobody else reads.
    unsafe { &mut *l.cast::<Head>() }
}

/// Element `i` of list `l`.
pub(crate) fn at(l: *mut u8, esize: usize, i: usize) -> *mut u8 {
    // SAFETY: callers pass `i <= cap`.
    unsafe { l.add(HEAD + i * esize) }
}

/// The length of list `l`.
pub(crate) fn len(l: *mut u8) -> usize {
    head(l).len.max(0) as usize
}

/// Sets the length of list `l`, whose first `n` elements are written.
pub(crate) fn set_len(l: *mut u8, n: usize) {
    head_mut(l).len = n as i64;
}

/// The bytes a buffer of `cap` elements of `esize` bytes takes, or `None`
/// when that does not fit a `usize`.
fn list_bytes(cap: usize, esize: usize) -> Option<usize> {
    cap.checked_mul(esize)?.checked_add(HEAD)
}

/// A new list with room for `cap` elements of `esize` bytes, count one.
/// A size past the address space stops the program as a failed
/// allocation does.
pub(crate) fn new(cap: usize, esize: usize) -> *mut u8 {
    let Some(bytes) = list_bytes(cap, esize) else {
        out_of_memory();
    };
    let l = count::new_obj(bytes);
    let h = head_mut(l);
    *h.count.get_mut() = 1;
    h.len = 0;
    h.cap = cap as i64;
    l
}

/// A new list of `l`'s elements with room for `cap`, each retained.
fn copy(l: *mut u8, esize: usize, cap: usize, retain: Retain) -> *mut u8 {
    let len = head(l).len.max(0) as usize;
    let out = new(cap.max(len), esize);
    // SAFETY: both buffers hold `len` elements of `esize` bytes.
    unsafe { core::ptr::copy_nonoverlapping(at(l, esize, 0), at(out, esize, 0), len * esize) };
    head_mut(out).len = len as i64;
    if let Some(r) = retain {
        for i in 0..len {
            r(at(out, esize, i));
        }
    }
    out
}

#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_list_new(cap: i64, esize: i64) -> *mut u8 {
    new(cap.max(0) as usize, esize.max(0) as usize)
}

/// Makes the list in `slot` one this owner may write: a shared buffer is
/// copied once and the copy stored in `slot`. `drop` releases what a list of
/// its type holds: this may drop the original's last owner
/// ([`count::release_copied`]).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_list_unique(slot: *mut *mut u8, esize: i64, retain: Retain, drop: Drop) {
    // SAFETY: `slot` is the owner's live slot.
    let l = unsafe { *slot };
    if count::owners(l) > 1 {
        copy_shared(slot, esize, retain, drop);
    }
}

/// The copy of [`agl_rt_list_unique`], out of it: a loop that writes asks at
/// each write, and seldom copies.
#[cold]
#[inline(never)]
fn copy_shared(slot: *mut *mut u8, esize: i64, retain: Retain, drop: Drop) {
    // SAFETY: `slot` is the owner's live slot.
    let l = unsafe { *slot };
    let cap = head(l).len.max(0) as usize;
    // SAFETY: as above.
    unsafe { *slot = copy(l, esize.max(0) as usize, cap, retain) };
    count::copied();
    count::release_copied(l, drop);
}

/// Ends a pass of a `for` that has owned list `l` alone since before its
/// first pass (SH-12; `agl-interp`'s `for_items`): `release` drops the
/// pass's element `i`, which leaves the list, and the index of the next
/// pass's element is returned, 0 once none is left.
///
/// The first pass reads element 0, and its end turns the rest around: every
/// later one reads the last element, so that the list holds just the
/// elements to come and none is moved again.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_list_passed(l: *mut u8, i: i64, esize: i64, release: Retain) -> i64 {
    debug_assert!(count::owners(l) == 1, "the loop owns its list alone");
    let (n, es) = (len(l), esize.max(0) as usize);
    let Some(last) = n.checked_sub(1) else {
        return 0;
    };
    let i = (i.max(0) as usize).min(last);
    if let Some(release) = release {
        release(at(l, es, i));
    }
    if i == 0 {
        for k in 0..n / 2 {
            // SAFETY: `k` and `last - k` are two of the `n` elements.
            unsafe { core::ptr::swap_nonoverlapping(at(l, es, k), at(l, es, last - k), es) };
        }
    }
    set_len(l, last);
    last.saturating_sub(1) as i64
}

/// Makes the box in `slot` (`{ i64 count, payload }`, a boxed field,
/// BK-12) one this owner may write: a shared box is copied once, its
/// `size` payload bytes retained by `retain`, and the copy stored in
/// `slot`. With one owner it is written in place (rule 3). `drop` releases
/// what the box holds, as for [`agl_rt_list_unique`].
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_box_unique(slot: *mut *mut u8, size: i64, retain: Retain, drop: Drop) {
    // SAFETY: `slot` is the owner's live slot.
    let b = unsafe { *slot };
    if count::owners(b) > 1 {
        copy_shared_box(slot, size, retain, drop);
    }
}

/// The copy of [`agl_rt_box_unique`], out of it as [`copy_shared`] is.
#[cold]
#[inline(never)]
fn copy_shared_box(slot: *mut *mut u8, size: i64, retain: Retain, drop: Drop) {
    // SAFETY: `slot` is the owner's live slot.
    let b = unsafe { *slot };
    let size = size.max(0) as usize;
    let out = count::new_obj(size + 8);
    // SAFETY: both boxes hold a count word then `size` payload bytes.
    unsafe {
        out.cast::<i64>().write(1);
        core::ptr::copy_nonoverlapping(b.add(8), out.add(8), size);
    }
    // A marked box may sit in marked storage (a box on the path
    // before it), which must reach only marked storage (GT-7).
    count::carry(b, out);
    if let Some(r) = retain {
        // SAFETY: as above.
        r(unsafe { out.add(8) });
    }
    // SAFETY: as above.
    unsafe { *slot = out };
    count::copied();
    count::release_copied(b, drop);
}

/// Makes the list in `slot` unique with room for `n` more elements,
/// doubling its capacity when it grows. A shared buffer is copied once,
/// straight to the grown capacity. `drop` is as for [`agl_rt_list_unique`].
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_list_reserve(
    slot: *mut *mut u8,
    esize: i64,
    n: i64,
    retain: Retain,
    drop: Drop,
) {
    // SAFETY: `slot` is the owner's live slot.
    let l = unsafe { *slot };
    let h = head(l);
    let need = h.len.saturating_add(n.max(0));
    let grown = |cap: i64| need.max(cap.saturating_mul(2)).max(4) as usize;
    let out = if count::owners(l) > 1 {
        let cap = if need > h.len {
            grown(h.len)
        } else {
            h.len.max(0) as usize
        };
        let out = copy(l, esize.max(0) as usize, cap, retain);
        count::copied();
        count::release_copied(l, drop);
        out
    } else if need > h.cap {
        // One owner: the elements move to the grown buffer.
        let out = copy(l, esize.max(0) as usize, grown(h.cap), None);
        count::carry(l, out);
        count::free_obj(l);
        out
    } else {
        return;
    };
    // SAFETY: as above.
    unsafe { *slot = out };
}

/// One pass of the stable bottom-up merge `agl-interp` runs: the runs of
/// `width` positions in `0..n` merged in pairs, left to right. Of the
/// heads `a` of the left run and `b` of the right, `b` goes first only
/// when `right_first(b, a)`; `put` takes each position in output order.
/// Once a package `cmp` trapped it is not asked again (design 712): the
/// rest merges in order. [`agl_rt_list_sort`] and `json.decode`'s trees
/// both sort through it, so a `cmp` sees the same pairs in the same order.
pub(crate) fn merge_pass(
    n: usize,
    width: usize,
    mut right_first: impl FnMut(usize, usize) -> bool,
    mut put: impl FnMut(usize),
) {
    let mut lo = 0;
    while lo < n {
        let mid = lo.saturating_add(width).min(n);
        let hi = mid.saturating_add(width).min(n);
        let (mut a, mut b) = (lo, mid);
        while a < mid && b < hi {
            if !crate::unwind::pending() && right_first(b, a) {
                put(b);
                b += 1;
            } else {
                put(a);
                a += 1;
            }
        }
        for k in (a..mid).chain(b..hi) {
            put(k);
        }
        lo = hi;
    }
}

/// Copies one element of `es` bytes. The sizes most elements have go by load
/// and store, as a call of `memcpy` costs more than the copy.
///
/// # Safety
///
/// Both pointers are to `es` bytes, which do not overlap.
#[inline(always)]
unsafe fn copy_one(from: *const u8, to: *mut u8, es: usize) {
    // SAFETY: the caller's.
    unsafe {
        match es {
            8 => core::ptr::copy_nonoverlapping(from, to, 8),
            16 => core::ptr::copy_nonoverlapping(from, to, 16),
            24 => core::ptr::copy_nonoverlapping(from, to, 24),
            32 => core::ptr::copy_nonoverlapping(from, to, 32),
            _ => core::ptr::copy_nonoverlapping(from, to, es),
        }
    }
}

/// A new list of `l`'s elements in order, stable: of two elements the
/// right one goes first only when `cmp(ctx, right, left)` is negative.
/// The same bottom-up merge `agl-interp` runs, so a package `cmp` is
/// called on the same pairs in the same order. Passes merge back and
/// forth between two buffers.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_list_sort(
    l: *mut u8,
    esize: i64,
    cmp: Cmp,
    ctx: *mut u8,
    retain: Retain,
) -> *mut u8 {
    let es = esize.max(0) as usize;
    let n = head(l).len.max(0) as usize;
    let mut src = copy(l, es, n, retain);
    if n < 2 {
        return src;
    }
    let mut dst = new(n, es);
    let mut width = 1usize;
    while width < n {
        let mut out = 0;
        merge_pass(
            n,
            width,
            |b, a| cmp(ctx, at(src, es, b), at(src, es, a)) < 0,
            |from| {
                // SAFETY: `from < n` and `out < n`.
                unsafe { copy_one(at(src, es, from), at(dst, es, out), es) };
                out += 1;
            },
        );
        head_mut(dst).len = n as i64;
        core::mem::swap(&mut src, &mut dst);
        width = width.saturating_mul(2);
    }
    // The scratch buffer's elements are bit copies of `src`'s: freed
    // without dropping them.
    count::free_obj(dst);
    src
}

/// [`agl_rt_list_sort`] for integers of `esize` bytes in their built-in
/// order, that of unsigned ones unless `unsigned` is 0. Equal ones cannot be
/// told apart, so it needs no stable sort: it takes O(n log n) time whatever
/// the list holds, as `sort_unstable` promises, and no scratch buffer.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_list_sort_ints(l: *mut u8, esize: i64, unsigned: i32) -> *mut u8 {
    let es = esize.max(0) as usize;
    let out = copy(l, es, len(l), None);
    let unsigned = unsigned != 0;
    match es {
        1 => sort_ints(out, unsigned.then_some(i8::MIN)),
        2 => sort_ints(out, unsigned.then_some(i16::MIN)),
        4 => sort_ints(out, unsigned.then_some(i32::MIN)),
        8 => sort_ints(out, unsigned.then_some(i64::MIN)),
        _ => debug_assert!(false, "no integer has {es} bytes"),
    }
    out
}

/// Sorts list `l` of `T`, which the caller alone owns, in place. With `top`,
/// the top bit, the elements are unsigned: turning that bit makes their order
/// the signed one, so that each width puts one sort in every program, not two.
fn sort_ints<T: Copy + Ord + core::ops::BitXorAssign>(l: *mut u8, top: Option<T>) {
    // SAFETY: `l` holds `len` elements of the size of `T`, from a multiple of
    // 8 bytes, and nobody else has it.
    let xs = unsafe { core::slice::from_raw_parts_mut(at(l, 0, 0).cast::<T>(), len(l)) };
    let turn = |xs: &mut [T]| {
        if let Some(top) = top {
            xs.iter_mut().for_each(|x| *x ^= top);
        }
    };
    turn(xs);
    xs.sort_unstable();
    turn(xs);
}

/// Retains the `n` elements of `esize` bytes from `p`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_retain_n(p: *mut u8, n: i64, esize: i64, retain: Retain) {
    if let Some(r) = retain {
        for i in 0..n.max(0) as usize {
            // SAFETY: `p` holds `n` elements.
            r(unsafe { p.add(i * esize.max(0) as usize) });
        }
    }
}

/// `a == b` for strings or bytes.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_eq(a: *const crate::Str, b: *const crate::Str) -> bool {
    crate::sys::bytes(a) == crate::sys::bytes(b)
}

/// The hash under `seed` of strings or bytes that [`agl_rt_str_eq`] calls
/// equal.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_hash(a: *const crate::Str, seed: u64) -> u64 {
    crate::hash::text(crate::sys::bytes(a), seed)
}

/// The order of strings or bytes: by bytes, which for UTF-8 is the
/// order of scalar values (`agl-interp`'s `compare`).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_cmp(a: *const crate::Str, b: *const crate::Str) -> i32 {
    crate::sys::bytes(a).cmp(crate::sys::bytes(b)) as i32
}

/// `main`'s `args`: a `List<String>` of the words after the program name.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_args() -> *mut u8 {
    use core::sync::atomic::Ordering;
    let argv = crate::ARGV.load(Ordering::Relaxed);
    let n = crate::ARGC.load(Ordering::Relaxed).max(0) as usize;
    let es = core::mem::size_of::<crate::Str>();
    let l = new(n, es);
    for i in 0..n {
        // SAFETY: `argv` holds the program name then `n` NUL-terminated
        // strings, alive for the whole run.
        let a = crate::sys::cstr(unsafe { *argv.add(i + 1) });
        // Each argument is copied into a counted buffer the list owns.
        let p = crate::count::text_buf(a.len());
        // SAFETY: `p` holds `a.len()` bytes; `a` does not overlap it.
        unsafe { core::ptr::copy_nonoverlapping(a.as_ptr(), p, a.len()) };
        let s = crate::Str {
            ptr: p,
            off: 0,
            len: a.len() as i64,
        };
        // SAFETY: element `i` is within the capacity.
        unsafe { at(l, es, i).cast::<crate::Str>().write(s) };
    }
    head_mut(l).len = n as i64;
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::threads::in_turns;
    use core::sync::atomic::{AtomicPtr, Ordering};

    fn ints(xs: &[i64]) -> *mut u8 {
        let l = new(xs.len(), 8);
        for (i, x) in xs.iter().enumerate() {
            // SAFETY: element `i` is within the capacity.
            unsafe { at(l, 8, i).cast::<i64>().write(*x) };
        }
        set_len(l, xs.len());
        l
    }

    fn read(l: *mut u8) -> Vec<i64> {
        // SAFETY: `l` holds `len` `i64`s.
        (0..len(l))
            .map(|i| unsafe { *at(l, 8, i).cast::<i64>() })
            .collect()
    }

    #[test]
    fn a_size_past_the_address_space_is_refused() {
        assert_eq!(list_bytes(i64::MAX as usize, 8), None);
        assert_eq!(list_bytes(usize::MAX / 8, 8), None);
        assert_eq!(list_bytes(3, 8), Some(HEAD + 24));
    }

    #[test]
    #[should_panic(expected = "out of memory")]
    fn a_repeat_count_past_the_address_space_stops_as_out_of_memory() {
        // `agl_rt_list_new`'s body; an `extern "C"` frame cannot unwind.
        new(i64::MAX as usize, 7);
    }

    #[test]
    fn a_push_onto_a_shared_list_copies_once_to_the_grown_capacity() {
        let _g = crate::count::serial();
        let l = ints(&[1, 2, 3]);
        *head_mut(l).count.get_mut() = 2;
        let mut slot = l;
        agl_rt_list_reserve(&mut slot, 8, 1, None, None);
        assert_ne!(slot, l);
        assert_eq!((count::owners(slot), head(slot).cap), (1, 6));
        assert_eq!(read(slot), [1, 2, 3]);
        // The copy replaced this owner's reference to the original.
        assert_eq!(count::owners(l), 1);
        let grown = slot;
        agl_rt_list_reserve(&mut slot, 8, 1, None, None);
        assert_eq!(slot, grown);
    }

    extern "C" fn bump(p: *mut u8) {
        // SAFETY: the payload is an `i64`.
        unsafe { *p.cast::<i64>() += 100 };
    }

    thread_local! {
        static RELEASED: std::cell::RefCell<Vec<i64>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    extern "C" fn note(p: *mut u8) {
        // SAFETY: the element is an `i64`.
        let x = unsafe { *p.cast::<i64>() };
        RELEASED.with(|r| r.borrow_mut().push(x));
    }

    #[test]
    fn a_for_releases_each_element_in_order_after_its_pass() {
        let _g = crate::count::serial();
        for n in 0..6 {
            let all: Vec<i64> = (1..=n).collect();
            let l = ints(&all);
            // The loop the emitted code runs.
            let (mut k, mut seen) = (0, Vec::new());
            while k < len(l) as i64 {
                let at = read(l);
                seen.push(at[k as usize]);
                k = agl_rt_list_passed(l, k, 8, Some(note));
                // Every element is released or still in the list.
                assert_eq!(RELEASED.with(|r| r.borrow().clone()), seen);
                let mut to_come = read(l);
                to_come.sort_unstable();
                assert_eq!(to_come, all[seen.len()..]);
            }
            assert_eq!(seen, all);
            assert_eq!(RELEASED.with(|r| r.take()), all);
            count::free_obj(l);
        }
    }

    #[test]
    fn a_shared_box_is_copied_once_and_a_unique_one_kept() {
        let _g = crate::count::serial();
        let b = count::new_obj(16);
        // SAFETY: `b` holds a count word and an `i64` payload.
        unsafe {
            b.cast::<i64>().write(2);
            b.add(8).cast::<i64>().write(7);
        }
        let mut slot = b;
        agl_rt_box_unique(&mut slot, 8, Some(bump), None);
        assert_ne!(slot, b);
        assert_eq!(count::owners(slot), 1);
        // SAFETY: both boxes are live.
        assert_eq!(
            unsafe { (*slot.add(8).cast::<i64>(), *b.add(8).cast::<i64>()) },
            (107, 7)
        );
        // The copy replaced this owner's reference to the original.
        assert_eq!(count::owners(b), 1);
        let copy = slot;
        agl_rt_box_unique(&mut slot, 8, Some(bump), None);
        assert_eq!(slot, copy, "one owner: written in place");
        assert!(!count::marked(copy));
        count::free_obj(b);
        count::free_obj(copy);
    }

    /// A counted object with one owner.
    fn object() -> *mut u8 {
        let p = count::new_obj(8);
        // SAFETY: `p` holds a count.
        unsafe { p.cast::<i64>().write(1) };
        p
    }

    /// Adds an owner to the object whose pointer is the element at `p`.
    extern "C" fn retain_object(p: *mut u8) {
        // SAFETY: the element is an object's pointer.
        count::retain(unsafe { p.cast::<*mut u8>().read() });
    }

    extern "C" fn drop_objects(l: *mut u8) {
        for i in 0..len(l) {
            // SAFETY: as above.
            count::release(unsafe { at(l, 8, i).cast::<*mut u8>().read() }, None);
        }
    }

    extern "C" fn drop_boxed(b: *mut u8) {
        // SAFETY: the box holds a count and an object's pointer.
        count::release(unsafe { b.add(8).cast::<*mut u8>().read() }, None);
    }

    #[test]
    fn two_threads_that_each_copy_a_shared_list_or_box_leave_nothing_of_it() {
        let g = count::serial();
        let list: fn() -> *mut u8 = || {
            let l = new(3, 8);
            for i in 0..3 {
                // SAFETY: element `i` is within the capacity.
                unsafe { at(l, 8, i).cast::<*mut u8>().write(object()) };
            }
            set_len(l, 3);
            l
        };
        let boxed: fn() -> *mut u8 = || {
            let b = count::new_obj(16);
            // SAFETY: `b` holds a count word and a pointer.
            unsafe {
                b.cast::<i64>().write(1);
                b.add(8).cast::<*mut u8>().write(object());
            }
            b
        };
        type Case = (&'static str, fn() -> *mut u8, Drop, fn(&mut *mut u8));
        let cases: [Case; 3] = [
            ("unique", list, Some(drop_objects), |l| {
                agl_rt_list_unique(l, 8, Some(retain_object), Some(drop_objects));
            }),
            ("reserve", list, Some(drop_objects), |l| {
                agl_rt_list_reserve(l, 8, 1, Some(retain_object), Some(drop_objects));
            }),
            ("box", boxed, Some(drop_boxed), |b| {
                agl_rt_box_unique(b, 8, Some(retain_object), Some(drop_boxed));
            }),
        ];
        let left = cases.map(|(name, make, drop, change)| {
            let live = count::stats()[0];
            let p = make();
            count::cross(true, || count::release(p, drop));
            count::retain(p);
            let shared = AtomicPtr::new(p);
            in_turns(|_| {
                let _held = g.lent();
                let mut mine = shared.load(Ordering::Relaxed);
                change(&mut mine);
                assert_ne!(mine, shared.load(Ordering::Relaxed));
                count::release(mine, drop);
            });
            (name, count::stats()[0] - live)
        });
        assert_eq!(left, [("unique", 0), ("reserve", 0), ("box", 0)]);
    }

    #[test]
    fn a_static_box_is_copied_and_left_as_it_was() {
        let _g = crate::count::serial();
        let b = count::new_obj(16);
        // SAFETY: `b` holds a count word and an `i64` payload.
        unsafe {
            b.cast::<i64>().write(count::STATIC);
            b.add(8).cast::<i64>().write(7);
        }
        let mut slot = b;
        agl_rt_box_unique(&mut slot, 8, Some(bump), None);
        assert_ne!(slot, b, "a static box is never written in place");
        assert_eq!(count::owners(slot), 1);
        assert!(!count::marked(slot));
        // SAFETY: both boxes are live; the static one keeps its count.
        assert_eq!(
            unsafe { (*slot.add(8).cast::<i64>(), *b.add(8).cast::<i64>()) },
            (107, 7)
        );
        assert_eq!(unsafe { *b.cast::<i64>() }, count::STATIC);
        count::free_obj(b);
        count::free_obj(slot);
    }

    #[test]
    fn a_copy_of_a_marked_box_is_marked() {
        let _g = crate::count::serial();
        let b = count::new_obj(16);
        // SAFETY: `b` holds a count word and an `i64` payload.
        unsafe {
            b.cast::<i64>().write(2 | count::SHARED);
            b.add(8).cast::<i64>().write(7);
        }
        let mut slot = b;
        agl_rt_box_unique(&mut slot, 8, None, None);
        assert_ne!(slot, b);
        assert!(count::marked(slot));
        assert_eq!((count::owners(slot), count::owners(b)), (1, 1));
        count::free_obj(b);
        count::free_obj(slot);
    }

    #[test]
    fn a_grown_buffer_of_marked_storage_is_marked() {
        let _g = crate::count::serial();
        let l = ints(&[1, 2, 3]);
        *head_mut(l).count.get_mut() = 1 | count::SHARED;
        let cap = head(l).cap;
        let mut slot = l;
        agl_rt_list_reserve(&mut slot, 8, cap - 3 + 1, None, None);
        assert_ne!(slot, l, "grown past its capacity");
        assert!(count::marked(slot));
        assert_eq!(count::owners(slot), 1);
        assert_eq!(read(slot), [1, 2, 3]);
    }

    extern "C" fn by_tens(_: *mut u8, a: *const u8, b: *const u8) -> i32 {
        // SAFETY: the elements are `i64`s.
        let (a, b) = unsafe { (*a.cast::<i64>() / 10, *b.cast::<i64>() / 10) };
        a.cmp(&b) as i32
    }

    #[test]
    fn sort_is_stable_and_leaves_its_input() {
        let _g = crate::count::serial();
        let xs: Vec<i64> = (0..37).map(|i| (i * 7919) % 50 * 10 + i % 3).collect();
        let l = ints(&xs);
        let sorted = agl_rt_list_sort(l, 8, by_tens, core::ptr::null_mut(), None);
        let mut want = xs.clone();
        want.sort_by_key(|x| x / 10);
        assert_eq!(read(sorted), want);
        assert_eq!(read(l), xs);
        assert_eq!(count::owners(sorted), 1);
    }

    /// Items of `K` numbers that differ in every half, the first the key:
    /// [`by_tens`] calls five or six of them equal.
    fn sorts_whole_items<const K: usize>() {
        let es = 8 * K;
        let item = |i: i64| -> [i64; K] {
            core::array::from_fn(|k| match k {
                0 => (i * 5 % 7) * (10 << 40) + i % 10,
                _ => i << 33 | i << 8 | k as i64,
            })
        };
        let l = new(37, es);
        for i in 0..37 {
            // SAFETY: element `i` is within the capacity.
            unsafe { at(l, es, i).cast::<[i64; K]>().write(item(i as i64)) };
        }
        set_len(l, 37);
        let out = agl_rt_list_sort(l, es as i64, by_tens, core::ptr::null_mut(), None);
        let mut want: Vec<[i64; K]> = (0..37).map(item).collect();
        want.sort_by_key(|x| x[0] / 10);
        let got: Vec<[i64; K]> = (0..len(out))
            // SAFETY: element `i` of the list.
            .map(|i| unsafe { *at(out, es, i).cast::<[i64; K]>() })
            .collect();
        assert_eq!(got, want);
        count::free_obj(l);
        count::free_obj(out);
    }

    #[test]
    fn sort_moves_items_of_every_size_whole() {
        let _g = crate::count::serial();
        sorts_whole_items::<1>();
        sorts_whole_items::<2>();
        sorts_whole_items::<3>();
        sorts_whole_items::<4>();
        sorts_whole_items::<5>();
    }

    /// Lists of `n` whole numbers in the patterns a sort may be slow or wrong
    /// at, all over the range of an `i64`.
    fn patterns(n: usize) -> Vec<Vec<i64>> {
        let mut x = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = || {
            // xorshift64
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as i64
        };
        let any: Vec<i64> = (0..n).map(|_| random()).collect();
        let few = any.iter().map(|x| x % 3).collect();
        let mut up = any.clone();
        up.sort_unstable();
        let down = up.iter().rev().copied().collect();
        // Up then down, runs of up, and all but the last few in order.
        let pipe = (0..n).map(|i| i.min(n - i) as i64).collect();
        let saw = (0..n).map(|i| i as i64 % 100 - 50).collect();
        let mut nearly = up.clone();
        nearly.iter_mut().rev().take(3).for_each(|x| *x = random());
        let ends = [i64::MIN, i64::MAX, 0, -1, 1];
        let ends = (0..n).map(|i| ends[i * 7 % 5]).collect();
        vec![any, few, up, down, pipe, saw, nearly, ends, vec![7; n]]
    }

    /// `xs` cut to `T`, sorted by the runtime: the numbers read back.
    fn sorted_ints<T: Copy + TryInto<i128>>(
        xs: &[i64],
        cut: fn(i64) -> T,
        unsigned: bool,
    ) -> (Vec<i128>, Vec<i128>) {
        let es = size_of::<T>();
        // Room to spare: what lies past the length is no element.
        let l = new(xs.len() + 3, es);
        // SAFETY: the list has room for them all.
        unsafe { at(l, es, 0).write_bytes(0x80, (xs.len() + 3) * es) };
        for (i, x) in xs.iter().enumerate() {
            // SAFETY: as above.
            unsafe { at(l, es, i).cast::<T>().write(cut(*x)) };
        }
        set_len(l, xs.len());
        let back = |l: *mut u8| -> Vec<i128> {
            (0..len(l))
                // SAFETY: element `i` of the list.
                .map(|i| {
                    unsafe { *at(l, es, i).cast::<T>() }
                        .try_into()
                        .ok()
                        .unwrap()
                })
                .collect()
        };
        let given = back(l);
        let out = agl_rt_list_sort_ints(l, es as i64, i32::from(unsigned));
        assert_ne!(out, l);
        assert_eq!(count::owners(out), 1);
        assert_eq!(back(l), given, "the list given stays as it was");
        let got = back(out);
        count::free_obj(l);
        count::free_obj(out);
        (given, got)
    }

    #[test]
    fn integers_of_every_width_sort_by_their_own_sign() {
        let _g = crate::count::serial();
        let check = |name: &str, (given, got): (Vec<i128>, Vec<i128>)| {
            let n = given.len();
            assert!(got.is_sorted(), "{name} {n}: {got:?}");
            // The same numbers, each as often.
            let count = |xs: Vec<i128>| {
                let mut m = std::collections::BTreeMap::new();
                xs.iter().for_each(|x| *m.entry(*x).or_insert(0) += 1);
                m
            };
            assert_eq!(count(got), count(given), "{name} {n}");
        };
        for n in (0..70).chain([500, 5000]) {
            for xs in patterns(n) {
                check("Int8", sorted_ints(&xs, |x| x as i8, false));
                check("Int16", sorted_ints(&xs, |x| x as i16, false));
                check("Int32", sorted_ints(&xs, |x| x as i32, false));
                check("Int", sorted_ints(&xs, |x| x, false));
                check("UInt8", sorted_ints(&xs, |x| x as u8, true));
                check("UInt16", sorted_ints(&xs, |x| x as u16, true));
                check("UInt32", sorted_ints(&xs, |x| x as u32, true));
                check("UInt64", sorted_ints(&xs, |x| x as u64, true));
            }
        }
    }

    std::thread_local! {
        /// How many pairs [`Asked`] was compared for.
        static ASKED: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
        /// What M. D. McIlroy's adversary ("A Killer Adversary for
        /// Quicksort") has settled: the value of each item, `u64::MAX` while
        /// it may still be the greatest, how many it settled, and the item
        /// last seen beside a settled one, which is likely the pivot.
        static FOE: core::cell::RefCell<(Vec<u64>, u64, usize)> =
            const { core::cell::RefCell::new((Vec::new(), 0, 0)) };
    }

    /// An integer that counts what the sort asks, or, for the adversary, an
    /// item whose value is settled only when the sort asks.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Asked {
        Int(i64),
        Item(usize),
    }

    impl Ord for Asked {
        fn cmp(&self, other: &Asked) -> core::cmp::Ordering {
            ASKED.set(ASKED.get() + 1);
            match (*self, *other) {
                (Asked::Int(a), Asked::Int(b)) => a.cmp(&b),
                (Asked::Item(a), Asked::Item(b)) => FOE.with_borrow_mut(|(of, next, pivot)| {
                    let open = u64::MAX;
                    if of[a] == open && of[b] == open {
                        let settled = if a == *pivot { a } else { b };
                        of[settled] = *next;
                        *next += 1;
                    }
                    if of[a] == open {
                        *pivot = a;
                    } else if of[b] == open {
                        *pivot = b;
                    }
                    of[a].cmp(&of[b])
                }),
                _ => unreachable!("a list holds one kind"),
            }
        }
    }

    impl PartialOrd for Asked {
        fn partial_cmp(&self, other: &Asked) -> Option<core::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }

    impl core::ops::BitXorAssign for Asked {
        fn bitxor_assign(&mut self, _: Asked) {}
    }

    #[test]
    fn no_list_of_integers_takes_quadratic_time() {
        let _g = crate::count::serial();
        let n = 1 << 14;
        let sort = |items: Vec<Asked>| {
            let l = new(n, size_of::<Asked>());
            for (i, x) in items.iter().enumerate() {
                // SAFETY: element `i` is within the capacity.
                unsafe { at(l, size_of::<Asked>(), i).cast::<Asked>().write(*x) };
            }
            set_len(l, items.len());
            ASKED.set(0);
            sort_ints::<Asked>(l, None);
            count::free_obj(l);
            ASKED.get()
        };
        // A merge asks up to n log2 n times, a quadratic sort of these items
        // tens of millions.
        let most = 5 * n as u64 * u64::from(n.ilog2());
        for (k, xs) in patterns(n).into_iter().enumerate() {
            let asked = sort(xs.into_iter().map(Asked::Int).collect());
            assert!(asked < most, "pattern {k}: {asked}");
        }
        FOE.set((vec![u64::MAX; n], 0, 0));
        let asked = sort((0..n).map(Asked::Item).collect());
        assert!(asked < most, "the adversary: {asked}");
    }
}
