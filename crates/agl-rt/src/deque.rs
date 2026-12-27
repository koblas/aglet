//! The ring of a `collections.Deque` (DOC-SPEC 13, "Linked structures";
//! design 939). The record is `{ ring, head, len }`, and `ring` a
//! [`crate::list`] buffer as long as its capacity, each cell an `Option`:
//! item `i` in cell `head + i`, less the length when past the end, and
//! `None` in every other, so the list's own drop and retain are right.
//!
//! The calls are type-erased: the emitted code passes the size of a cell
//! and a pointer to a `None`, and moves the item in or out of the cell a
//! call names.

use crate::count::{self, Drop};
use crate::list::{Retain, at, len, new, set_len};

/// The fewest cells a ring that grows is given.
const LEAST: usize = 4;

/// A `Deque` value, as the emitted code lays it out.
#[repr(C)]
pub struct Deque {
    ring: *mut u8,
    head: i64,
    len: i64,
}

/// The cell `i` after cell `head` in a ring of `cap`.
fn wrapped(head: usize, i: usize, cap: usize) -> usize {
    let at = head.saturating_add(i);
    if at >= cap { at - cap } else { at }
}

/// Copies `n` cells of `esize` bytes.
fn cells(from: *const u8, to: *mut u8, n: usize, esize: usize) {
    // SAFETY: callers pass places that hold `n` cells, in two buffers.
    unsafe { core::ptr::copy_nonoverlapping(from, to, n * esize) };
}

/// Makes the ring of `d` this owner's alone, with room for `more` items
/// besides those it has. One that is shared, or too short, is replaced by a
/// new one, the items from cell 0 on: copied from a shared ring, moved from
/// one with one owner. A new ring of marked storage is marked (GT-7).
/// `counts` adds an owner to what a cell holds, and releases what a ring
/// holds ([`count::release_copied`]).
fn rebuild(d: &mut Deque, esize: usize, more: usize, none: *const u8, counts: (Retain, Drop)) {
    let (retain, drop) = counts;
    let (old, cap) = (d.ring, len(d.ring));
    let (head, n) = (d.head.max(0) as usize, d.len.max(0) as usize);
    let shared = count::owners(old) > 1;
    let need = n.saturating_add(more);
    if !shared && need <= cap {
        return;
    }
    let room = if more > 0 {
        need.max(n.saturating_mul(2)).max(LEAST)
    } else {
        need
    };
    let ring = new(room, esize);
    // The items up to the end of the old ring, then those from its start.
    let run = n.min(cap - head.min(cap));
    cells(at(old, esize, head), at(ring, esize, 0), run, esize);
    cells(at(old, esize, 0), at(ring, esize, run), n - run, esize);
    for i in n..room {
        cells(none, at(ring, esize, i), 1, esize);
    }
    set_len(ring, room);
    count::carry(old, ring);
    if shared {
        if let Some(r) = retain {
            for i in 0..n {
                r(at(ring, esize, i));
            }
        }
        count::copied();
        count::release_copied(old, drop);
    } else {
        count::free_obj(old);
    }
    d.ring = ring;
    d.head = 0;
}

/// The cell of a new item at the front (`front`) or the back of the `Deque`
/// at `d`, counted in its length: this owner's alone, and holding `None`,
/// for the caller to write.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_deque_push(
    d: *mut Deque,
    esize: i64,
    front: bool,
    none: *const u8,
    retain: Retain,
    drop: Drop,
) -> i64 {
    // SAFETY: the emitted code passes the address of a live `Deque`.
    let d = unsafe { &mut *d };
    rebuild(d, esize.max(0) as usize, 1, none, (retain, drop));
    let cap = len(d.ring);
    let head = d.head.max(0) as usize;
    let cell = if front {
        let at = head.checked_sub(1).unwrap_or(cap.saturating_sub(1));
        d.head = at as i64;
        at
    } else {
        wrapped(head, d.len.max(0) as usize, cap)
    };
    d.len += 1;
    cell as i64
}

/// The cell of the item taken from the front (`front`) or the back of the
/// `Deque` at `d`, no longer counted in its length: this owner's alone, for
/// the caller to move the item out of and put a `None` in. The value has an
/// item.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_deque_pop(
    d: *mut Deque,
    esize: i64,
    front: bool,
    none: *const u8,
    retain: Retain,
    drop: Drop,
) -> i64 {
    // SAFETY: as in `agl_rt_deque_push`.
    let d = unsafe { &mut *d };
    rebuild(d, esize.max(0) as usize, 0, none, (retain, drop));
    let cap = len(d.ring);
    let head = d.head.max(0) as usize;
    d.len -= 1;
    let cell = if front {
        d.head = wrapped(head, 1, cap) as i64;
        head
    } else {
        wrapped(head, d.len.max(0) as usize, cap)
    };
    cell as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::threads::in_turns;
    use core::sync::atomic::{AtomicPtr, Ordering::Relaxed};

    /// A cell: whether it holds an item, then the item, a counted box.
    type Cell = [i64; 2];
    const ESIZE: i64 = 16;
    const NONE: Cell = [0, 0];

    fn none() -> *const u8 {
        NONE.as_ptr().cast()
    }

    extern "C" fn retain_cell(c: *mut u8) {
        // SAFETY: a cell of the tests' rings.
        let [some, b] = unsafe { c.cast::<Cell>().read() };
        if some == 1 {
            count::retain(b as *mut u8);
        }
    }

    /// Releases the item of each cell of `ring`, as the emitted drop of a
    /// list of cells does.
    extern "C" fn drop_ring(ring: *mut u8) {
        for i in 0..len(ring) {
            // SAFETY: a cell of the ring.
            let [some, b] = unsafe { at(ring, ESIZE as usize, i).cast::<Cell>().read() };
            if some == 1 {
                count::release(b as *mut u8, None);
            }
        }
    }

    fn cell(d: &Deque, i: usize) -> *mut Cell {
        assert!(i < len(d.ring));
        at(d.ring, ESIZE as usize, i).cast()
    }

    /// A box that holds `n`, with one owner.
    fn boxed(n: i64) -> i64 {
        let b = count::new_obj(16);
        // SAFETY: the box holds a count and a word.
        unsafe { b.cast::<[i64; 2]>().write([1, n]) };
        b as i64
    }

    fn unboxed(b: i64) -> i64 {
        // SAFETY: a box of [`boxed`].
        unsafe { (b as *const i64).add(1).read() }
    }

    /// A `Deque` whose ring has `cap` cells, items 0 to `n - 1` in it from
    /// cell `head` on.
    fn queue(cap: usize, head: usize, n: usize) -> Deque {
        let d = Deque {
            ring: new(cap, ESIZE as usize),
            head: head as i64,
            len: n as i64,
        };
        set_len(d.ring, cap);
        for i in 0..cap {
            // SAFETY: the ring has `cap` cells.
            unsafe { cell(&d, i).write(NONE) };
        }
        for i in 0..n {
            // SAFETY: as above.
            unsafe { cell(&d, wrapped(head, i, cap)).write([1, boxed(i as i64)]) };
        }
        d
    }

    fn put(d: &mut Deque, front: bool, n: i64) {
        let i = agl_rt_deque_push(d, ESIZE, front, none(), Some(retain_cell), Some(drop_ring));
        let c = cell(d, i as usize);
        // SAFETY: `c` is a cell of the ring.
        unsafe {
            assert_eq!(c.read(), NONE);
            c.write([1, boxed(n)]);
        }
    }

    /// The item taken, the owner it had with it.
    fn take(d: &mut Deque, front: bool) -> i64 {
        let i = agl_rt_deque_pop(d, ESIZE, front, none(), Some(retain_cell), Some(drop_ring));
        let c = cell(d, i as usize);
        // SAFETY: `c` is a cell of the ring.
        let [some, b] = unsafe { c.replace(NONE) };
        assert_eq!(some, 1);
        let n = unboxed(b);
        count::release(b as *mut u8, None);
        n
    }

    /// The items front to back, each checked to have `owners`, and every
    /// other cell to be `None`.
    fn items(d: &Deque, owners: i64) -> Vec<i64> {
        let cap = len(d.ring);
        let n = d.len as usize;
        (0..cap)
            .filter_map(|i| {
                // SAFETY: a cell of the ring.
                let c = unsafe { cell(d, wrapped(d.head as usize, i, cap)).read() };
                if i >= n {
                    assert_eq!(c, NONE);
                    return None;
                }
                assert_eq!(c[0], 1);
                assert_eq!(count::owners(c[1] as *mut u8), owners);
                Some(unboxed(c[1]))
            })
            .collect()
    }

    #[test]
    fn a_steady_queue_keeps_its_ring() {
        let _g = count::serial();
        for front in [false, true] {
            let mut d = queue(0, 0, 0);
            for n in 0..3 {
                put(&mut d, front, n);
            }
            let ring = d.ring;
            assert_eq!(len(ring), 4);
            for n in 3..10_000 {
                put(&mut d, front, n);
                assert_eq!(take(&mut d, !front), n - 3);
            }
            assert_eq!((d.ring, len(d.ring)), (ring, 4));
        }
    }

    #[test]
    fn two_threads_that_each_copy_a_shared_ring_leave_nothing_of_it() {
        let g = count::serial();
        let live = count::stats()[0];
        let changes: [fn(&mut Deque); 2] = [|d| put(d, false, 9), |d| assert_eq!(take(d, true), 0)];
        for (change, want) in changes.into_iter().zip([vec![0, 1, 2, 9], vec![1, 2]]) {
            let shared = queue(4, 2, 3);
            count::cross(true, || count::release(shared.ring, Some(drop_ring)));
            count::retain(shared.ring);
            let ring = AtomicPtr::new(shared.ring);
            in_turns(|_| {
                let _held = g.lent();
                let mut d = Deque {
                    ring: ring.load(Relaxed),
                    head: 2,
                    len: 3,
                };
                change(&mut d);
                assert_ne!(d.ring, ring.load(Relaxed));
                let n = d.len as usize;
                let items = (0..n).map(|i| wrapped(d.head as usize, i, len(d.ring)));
                // SAFETY: cells of the ring that hold an item.
                let items = items.map(|i| unboxed(unsafe { (*cell(&d, i))[1] }));
                assert_eq!(items.collect::<Vec<_>>(), want);
                count::release(d.ring, Some(drop_ring));
            });
            assert_eq!(count::stats()[0], live, "a change to {want:?}");
        }
    }

    #[test]
    fn a_ring_is_rebuilt_when_shared_or_full() {
        let _g = count::serial();
        for (cap, shared) in [(6, false), (6, true), (4, false), (4, true)] {
            for (front, marked) in [(false, false), (true, false), (false, true), (true, true)] {
                // The ring wraps: its last item is in cell 1.
                let make = || {
                    let d = queue(cap, cap - 2, 4);
                    if shared {
                        count::retain(d.ring);
                    }
                    let kept = Deque { ..d };
                    if marked {
                        count::cross(true, || count::release(d.ring, None));
                    }
                    (d, kept)
                };
                let owners = if shared { 2 } else { 1 };
                let full = cap == 4;

                let (mut d, kept) = make();
                let copies = count::stats()[1];
                put(&mut d, front, 9);
                assert_eq!(len(d.ring), if shared || full { 8 } else { 6 });
                assert_eq!(count::stats()[1] - copies, i64::from(shared));
                assert_eq!(count::marked(d.ring), marked);
                let got = {
                    // The item pushed has one owner, the others `owners`.
                    let new = if front { 0 } else { 4 };
                    let at = wrapped(d.head as usize, new, len(d.ring));
                    // SAFETY: a cell of the ring.
                    let b = unsafe { (*cell(&d, at))[1] };
                    if shared {
                        count::retain(b as *mut u8);
                    }
                    items(&d, owners)
                };
                assert_eq!(
                    got,
                    if front {
                        [9, 0, 1, 2, 3]
                    } else {
                        [0, 1, 2, 3, 9]
                    }
                );
                if shared {
                    assert_eq!(count::owners(kept.ring), 1);
                    assert_eq!(items(&kept, 2), [0, 1, 2, 3]);
                }

                let (mut d, kept) = make();
                let copies = count::stats()[1];
                let (want, left) = if front {
                    (0, [1, 2, 3])
                } else {
                    (3, [0, 1, 2])
                };
                assert_eq!(take(&mut d, front), want);
                assert_eq!(len(d.ring), if shared { 4 } else { cap });
                assert_eq!(count::stats()[1] - copies, i64::from(shared));
                assert_eq!(count::marked(d.ring), marked);
                assert_eq!(items(&d, owners), left);
                if shared {
                    assert_eq!(count::owners(kept.ring), 1);
                }
            }
        }
    }
}
