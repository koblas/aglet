//! The chains of a `collections.Slots` (DOC-SPEC 13, "Linked structures";
//! design 939). The record is `{ entries, first, last, free, len }`, and
//! `entries` a [`crate::list`] buffer whose elements start with [`Entry`]
//! and end with the item, an `Option`. The calls are type-erased: the
//! emitted code passes the element size, and reads and writes the item.
//!
//! `prev` and `next` chain the live entries in order of insertion; `next`
//! chains the free ones, the last freed first.

use crate::count::Drop;
use crate::list::{Retain, agl_rt_list_reserve, agl_rt_list_unique, at, len, set_len};

/// The end of a chain.
const END: i64 = -1;
/// The `prev` of a free entry.
const FREED: i64 = -2;

/// A `Slots` value, as the emitted code lays it out.
#[repr(C)]
pub struct Slots {
    entries: *mut u8,
    first: i64,
    last: i64,
    free: i64,
    len: i64,
}

/// What an element of `entries` starts with.
#[repr(C)]
struct Entry {
    generation: i64,
    prev: i64,
    next: i64,
}

/// The address of the entry of `slot` in the buffer `l`, free or not; `None`
/// where none was ever made, as for an id of an unrelated table.
fn address(l: *mut u8, esize: i64, slot: i64) -> Option<*mut Entry> {
    let i = usize::try_from(slot).ok().filter(|&i| i < len(l))?;
    Some(at(l, esize.max(0) as usize, i).cast())
}

/// The entry of `slot` in the buffer `l`, which the caller alone owns.
fn entry<'a>(l: *mut u8, esize: i64, slot: i64) -> Option<&'a mut Entry> {
    // SAFETY: each element of `l` starts with an `Entry`, and nobody else
    // reads it.
    address(l, esize, slot).map(|e| unsafe { &mut *e })
}

/// Whether the id of `slot` and `generation` names an item of `entries`.
/// The mark of a free entry is asked too: in a copy that went its own way,
/// a free slot may have the generation the id has.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_slots_live(
    entries: *mut u8,
    esize: i64,
    slot: i64,
    generation: i64,
) -> bool {
    address(entries, esize, slot).is_some_and(|e| {
        // SAFETY: a live element, which starts with an `Entry` and which no
        // owner writes while there are several.
        let e = unsafe { &*e };
        e.prev != FREED && e.generation == generation
    })
}

/// The slot of a new item of the table at `t`, now the last of the order:
/// the one last freed, else a new one. `entries` is this owner's alone
/// after it, and the caller writes the item before anything reads it.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_slots_insert(
    t: *mut Slots,
    esize: i64,
    retain: Retain,
    drop: Drop,
) -> i64 {
    // SAFETY: the emitted code passes the address of a live `Slots`.
    let t = unsafe { &mut *t };
    let slot = if t.free == END {
        agl_rt_list_reserve(&mut t.entries, esize, 1, retain, drop);
        let n = len(t.entries);
        set_len(t.entries, n + 1);
        if let Some(e) = entry(t.entries, esize, n as i64) {
            e.generation = 0;
        }
        n as i64
    } else {
        agl_rt_list_unique(&mut t.entries, esize, retain, drop);
        let slot = t.free;
        t.free = entry(t.entries, esize, slot).map_or(END, |e| e.next);
        slot
    };
    if let Some(e) = entry(t.entries, esize, slot) {
        e.prev = t.last;
        e.next = END;
    }
    match entry(t.entries, esize, t.last) {
        Some(last) => last.next = slot,
        None => t.first = slot,
    }
    t.last = slot;
    t.len += 1;
    slot
}

/// Takes the live entry of `slot`, whose item the caller moved out, off the
/// order of the table at `t`, whose `entries` have this one owner: its ids
/// are dead, and it is the first to be used again, unless its generations
/// have run out, so that no id is ever given twice.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_slots_unlink(t: *mut Slots, esize: i64, slot: i64) {
    // SAFETY: as in `agl_rt_slots_insert`.
    let t = unsafe { &mut *t };
    let Some(e) = entry(t.entries, esize, slot) else {
        return;
    };
    let (prev, next) = (e.prev, e.next);
    e.prev = FREED;
    e.next = END;
    if let Some(generation) = e.generation.checked_add(1) {
        e.generation = generation;
        e.next = t.free;
        t.free = slot;
    }
    match entry(t.entries, esize, prev) {
        Some(p) => p.next = next,
        None => t.first = next,
    }
    match entry(t.entries, esize, next) {
        Some(n) => n.prev = prev,
        None => t.last = prev,
    }
    t.len -= 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::count;

    /// An element: the entry, then an item of one word.
    const ESIZE: i64 = 32;

    fn empty() -> Slots {
        Slots {
            entries: crate::list::new(0, ESIZE as usize),
            first: END,
            last: END,
            free: END,
            len: 0,
        }
    }

    fn item(t: &Slots, slot: i64) -> *mut i64 {
        // SAFETY: the item follows the three words of the entry.
        unsafe {
            at(t.entries, ESIZE as usize, slot as usize)
                .cast::<i64>()
                .add(3)
        }
    }

    fn insert(t: &mut Slots, x: i64) -> i64 {
        let slot = agl_rt_slots_insert(t, ESIZE, None, None);
        // SAFETY: the entry of `slot` was just made or reused.
        unsafe { item(t, slot).write(x) };
        slot
    }

    /// A table of the items 0 to `n - 1`, each in the slot of its number.
    fn filled(n: i64) -> Slots {
        let mut t = empty();
        for k in 0..n {
            assert_eq!(insert(&mut t, k), k);
        }
        t
    }

    /// The items in order, checked to be the same walked from the end.
    fn order(t: &Slots) -> Vec<i64> {
        let walk = |from: i64, step: fn(&Entry) -> i64| {
            let mut out = Vec::new();
            let mut i = from;
            while let Some(e) = entry(t.entries, ESIZE, i) {
                // SAFETY: a live entry's item is written.
                out.push(unsafe { item(t, i).read() });
                i = step(e);
            }
            out
        };
        let items = walk(t.first, |e| e.next);
        let mut back = walk(t.last, |e| e.prev);
        back.reverse();
        assert_eq!(items, back);
        assert_eq!(t.len, items.len() as i64);
        items
    }

    /// The slot and generation of each entry of the free chain.
    fn free(t: &Slots) -> Vec<(i64, i64)> {
        let mut out = Vec::new();
        let mut i = t.free;
        while let Some(e) = entry(t.entries, ESIZE, i) {
            assert_eq!(e.prev, FREED);
            out.push((i, e.generation));
            i = e.next;
        }
        out
    }

    fn live(t: &Slots, slot: i64, generation: i64) -> bool {
        agl_rt_slots_live(t.entries, ESIZE, slot, generation)
    }

    #[test]
    fn an_entry_leaves_the_order_from_either_end_and_the_middle() {
        let _g = count::serial();
        let mut t = filled(5);
        for (slot, left) in [
            (2, vec![0, 1, 3, 4]),
            (0, vec![1, 3, 4]),
            (4, vec![1, 3]),
            (1, vec![3]),
            (3, vec![]),
        ] {
            agl_rt_slots_unlink(&mut t, ESIZE, slot);
            assert_eq!(order(&t), left);
        }
        // The last freed is the first used again, one generation on.
        assert_eq!(free(&t), [(3, 1), (1, 1), (4, 1), (0, 1), (2, 1)]);
        assert_eq!(insert(&mut t, 9), 3);
        assert_eq!(order(&t), [9]);
        assert_eq!((live(&t, 3, 0), live(&t, 3, 1)), (false, true));
        count::release(t.entries, None);
    }

    #[test]
    fn a_slot_whose_generations_ran_out_is_not_used_again() {
        let _g = count::serial();
        let mut t = filled(2);
        if let Some(e) = entry(t.entries, ESIZE, 0) {
            e.generation = i64::MAX;
        }
        assert!(live(&t, 0, i64::MAX));
        agl_rt_slots_unlink(&mut t, ESIZE, 0);
        assert!(!live(&t, 0, i64::MAX));
        assert_eq!(free(&t), []);
        assert_eq!(insert(&mut t, 7), 2);
        assert_eq!(order(&t), [1, 7]);
        count::release(t.entries, None);
    }

    #[test]
    fn an_id_of_a_slot_never_made_or_free_reaches_nothing() {
        let _g = count::serial();
        let mut t = filled(1);
        for slot in [-2, -1, 1, i64::MAX, i64::MIN] {
            assert!(!live(&t, slot, 0));
        }
        agl_rt_slots_unlink(&mut t, ESIZE, 0);
        // The generation the next item gets, while the slot is free.
        assert!(!live(&t, 0, 1));
        count::release(t.entries, None);
    }

    #[test]
    fn an_insert_in_a_shared_table_copies_it_first() {
        let _g = count::serial();
        for freed in [false, true] {
            let mut t = filled(3);
            if freed {
                agl_rt_slots_unlink(&mut t, ESIZE, 1);
            }
            let kept = Slots { ..t };
            count::agl_rt_retain(t.entries);
            insert(&mut t, 9);
            assert_ne!(t.entries, kept.entries);
            let before = if freed { vec![0, 2] } else { vec![0, 1, 2] };
            assert_eq!(order(&kept), before);
            assert_eq!(order(&t), [before.as_slice(), &[9]].concat());
            count::release(t.entries, None);
            count::release(kept.entries, None);
        }
    }
}
