//! The chains of a `collections.Lru` (DOC-SPEC 13, "Linked structures";
//! design 939). The record is `{ entries, index, first, last, free, len,
//! capacity, seed }`, and `entries` a [`crate::list`] buffer whose elements start
//! with [`Entry`] and end with the item, an `Option` of a key and a value.
//! The calls are type-erased: the emitted code passes the element size and
//! the key's hash and `==`, and reads and writes the item.
//!
//! `prev` and `next` chain the live entries from the one used longest ago
//! to the latest; `next` chains the free ones, the last freed first.
//! `index`, a tree of `Int`s ([`crate::tree`]), gives the first entry of
//! each hash, and `same` the next one of that hash.

use crate::count::Drop;
use crate::list::{Retain, agl_rt_list_reserve, agl_rt_list_unique, at, len, set_len};
use crate::tree::{index_get, index_put, index_remove};

/// The end of a chain.
const END: i64 = -1;

/// An `Lru` value, as the emitted code lays it out.
#[repr(C)]
pub struct Lru {
    entries: *mut u8,
    index: *mut u8,
    first: i64,
    last: i64,
    free: i64,
    len: i64,
    capacity: i64,
    /// What the emitted code hashes a key under.
    seed: u64,
}

/// What an element of `entries` starts with.
#[repr(C)]
struct Entry {
    hash: i64,
    same: i64,
    prev: i64,
    next: i64,
}

/// Whether the key in the entry at the first pointer, which is live, equals
/// the key at the second.
type SameKey = extern "C" fn(*const u8, *const u8) -> bool;

/// The address of the entry of `slot` in the buffer `l`; `None` past the
/// end of a chain.
fn address(l: *mut u8, esize: i64, slot: i64) -> Option<*mut Entry> {
    let i = usize::try_from(slot).ok().filter(|&i| i < len(l))?;
    Some(at(l, esize.max(0) as usize, i).cast())
}

/// The entry of `slot` in the buffer `l`, which has one owner.
fn entry<'a>(l: *mut u8, esize: i64, slot: i64) -> Option<&'a mut Entry> {
    // SAFETY: each element of `l` starts with an `Entry`, and no other owner
    // reads it.
    address(l, esize, slot).map(|e| unsafe { &mut *e })
}

/// The slot of the entry whose key equals the key at `key`, of hash `hash`,
/// or -1. It changes and allocates nothing.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_lru_find(
    entries: *mut u8,
    index: *mut u8,
    esize: i64,
    hash: i64,
    key: *const u8,
    eq: SameKey,
) -> i64 {
    let mut slot = index_get(index, hash).unwrap_or(END);
    while let Some(e) = address(entries, esize, slot) {
        if eq(e.cast(), key) {
            return slot;
        }
        // SAFETY: `e` is an entry, which other owners may read too.
        slot = unsafe { (*e).same };
    }
    END
}

/// Puts the entry of `slot`, on no chain, at the end of the order.
fn link(t: &mut Lru, esize: i64, slot: i64) {
    if let Some(e) = entry(t.entries, esize, slot) {
        e.prev = t.last;
        e.next = END;
    }
    match entry(t.entries, esize, t.last) {
        Some(last) => last.next = slot,
        None => t.first = slot,
    }
    t.last = slot;
}

/// Takes the live entry of `slot` off the order.
fn unlink(t: &mut Lru, esize: i64, slot: i64) {
    let Some(e) = entry(t.entries, esize, slot) else {
        return;
    };
    let (prev, next) = (e.prev, e.next);
    match entry(t.entries, esize, prev) {
        Some(p) => p.next = next,
        None => t.first = next,
    }
    match entry(t.entries, esize, next) {
        Some(n) => n.prev = prev,
        None => t.last = prev,
    }
}

/// Makes the live entry of `slot` of the `Lru` at `t` the one used last;
/// nothing is copied when it is already.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_lru_touch(t: *mut Lru, esize: i64, slot: i64, retain: Retain, drop: Drop) {
    // SAFETY: the emitted code passes the address of a live `Lru`.
    let t = unsafe { &mut *t };
    if t.last == slot {
        return;
    }
    agl_rt_list_unique(&mut t.entries, esize, retain, drop);
    unlink(t, esize, slot);
    link(t, esize, slot);
}

/// The slot of a new entry of the `Lru` at `t`, of hash `hash` and used
/// last: the one last freed, else a new one. `entries` is this owner's alone
/// after it, and the caller, who found no entry with the key, writes the
/// item before anything reads it.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_lru_add(
    t: *mut Lru,
    esize: i64,
    hash: i64,
    retain: Retain,
    drop: Drop,
) -> i64 {
    // SAFETY: as in `agl_rt_lru_touch`.
    let t = unsafe { &mut *t };
    let slot = if t.free == END {
        agl_rt_list_reserve(&mut t.entries, esize, 1, retain, drop);
        let n = len(t.entries);
        set_len(t.entries, n + 1);
        n as i64
    } else {
        agl_rt_list_unique(&mut t.entries, esize, retain, drop);
        let slot = t.free;
        t.free = entry(t.entries, esize, slot).map_or(END, |e| e.next);
        slot
    };
    link(t, esize, slot);
    if let Some(e) = entry(t.entries, esize, slot) {
        e.hash = hash;
        e.same = index_get(t.index, hash).unwrap_or(END);
    }
    index_put(&mut t.index, hash, slot);
    t.len += 1;
    slot
}

/// Takes the live entry of `slot`, whose item the caller moved out, out of
/// the `Lru` at `t`, whose `entries` have this one owner. It is the first to
/// be used again.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_lru_unlink(t: *mut Lru, esize: i64, slot: i64) {
    // SAFETY: as in `agl_rt_lru_touch`.
    let t = unsafe { &mut *t };
    unlink(t, esize, slot);
    let Some(e) = entry(t.entries, esize, slot) else {
        return;
    };
    let (hash, same) = (e.hash, e.same);
    e.next = t.free;
    t.free = slot;
    t.len -= 1;
    let mut before = index_get(t.index, hash).unwrap_or(END);
    if before != slot {
        while let Some(b) = entry(t.entries, esize, before) {
            if b.same == slot {
                b.same = same;
                return;
            }
            before = b.same;
        }
    } else if same == END {
        index_remove(&mut t.index, hash);
    } else {
        index_put(&mut t.index, hash, same);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::count;
    use crate::tree::{agl_rt_tree_len, agl_rt_tree_new, index_release};

    /// An element: the entry, then a key and a value of one word each.
    const ESIZE: i64 = 48;

    fn sized(capacity: i64) -> Lru {
        Lru {
            entries: crate::list::new(0, ESIZE as usize),
            index: agl_rt_tree_new(),
            first: END,
            last: END,
            free: END,
            len: 0,
            capacity,
            seed: 0,
        }
    }

    extern "C" fn same_key(e: *const u8, key: *const u8) -> bool {
        // SAFETY: the key follows the four words of the entry.
        unsafe { *e.cast::<i64>().add(4) == *key.cast::<i64>() }
    }

    fn item(t: &Lru, slot: i64) -> *mut (i64, i64) {
        // SAFETY: the item follows the four words of the entry.
        unsafe {
            at(t.entries, ESIZE as usize, slot as usize)
                .cast::<i64>()
                .add(4)
                .cast()
        }
    }

    fn slot(t: &Lru, hash: i64, k: i64) -> Option<i64> {
        let key = (&raw const k).cast();
        let slot = agl_rt_lru_find(t.entries, t.index, ESIZE, hash, key, same_key);
        (slot != END).then_some(slot)
    }

    fn add(t: &mut Lru, hash: i64, k: i64, v: i64) -> i64 {
        let slot = agl_rt_lru_add(t, ESIZE, hash, None, None);
        // SAFETY: the entry of `slot` was just made or reused.
        unsafe { item(t, slot).write((k, v)) };
        slot
    }

    /// The entries from the one used longest ago, the chains, the index and
    /// the free slots checked against them.
    fn items(t: &Lru) -> Vec<(i64, i64)> {
        let (mut live, mut before, mut i) = (Vec::new(), END, t.first);
        while let Some(e) = entry(t.entries, ESIZE, i) {
            assert_eq!(e.prev, before);
            live.push(i);
            (before, i) = (i, e.next);
        }
        assert_eq!((t.last, t.len), (before, live.len() as i64));
        // Every live entry is on the chain of its hash, once.
        let mut hashes = Vec::new();
        for &i in &live {
            let hash = entry(t.entries, ESIZE, i).map_or(0, |e| e.hash);
            hashes.push(hash);
            let (mut met, mut at) = (0, index_get(t.index, hash).unwrap_or(END));
            while let Some(e) = entry(t.entries, ESIZE, at) {
                assert_eq!(e.hash, hash);
                met += i32::from(at == i);
                at = e.same;
            }
            assert_eq!(met, 1);
        }
        hashes.sort_unstable();
        hashes.dedup();
        assert_eq!(agl_rt_tree_len(t.index), hashes.len() as i64);
        let mut all = live.clone();
        let mut i = t.free;
        while let Some(e) = entry(t.entries, ESIZE, i) {
            all.push(i);
            i = e.next;
        }
        all.sort_unstable();
        assert_eq!(all, (0..len(t.entries) as i64).collect::<Vec<_>>());
        // SAFETY: a live entry's item is written.
        live.iter().map(|&i| unsafe { item(t, i).read() }).collect()
    }

    /// Keys 1, 2 and 3 of one hash, among two of others.
    fn one_hash() -> Lru {
        let mut t = sized(9);
        for (h, k) in [(5, 1), (4, 8), (5, 2), (6, 9), (5, 3)] {
            add(&mut t, h, k, k * 10);
        }
        t
    }

    #[test]
    fn keys_of_one_hash_are_told_apart() {
        let _g = count::serial();
        let live = count::stats()[0];
        let t = one_hash();
        assert_eq!(items(&t), [(1, 10), (8, 80), (2, 20), (9, 90), (3, 30)]);
        for k in [1, 2, 3] {
            let at = slot(&t, 5, k).expect("a key it holds");
            // SAFETY: a live entry's item is written.
            assert_eq!(unsafe { item(&t, at).read() }, (k, k * 10));
        }
        for (h, k) in [(5, 8), (5, 4), (4, 1), (7, 1)] {
            assert_eq!(slot(&t, h, k), None);
        }
        count::release(t.entries, None);
        index_release(t.index);
        assert_eq!(count::stats()[0], live);
    }

    #[test]
    fn an_entry_leaves_its_chain_from_either_end_and_the_middle() {
        let _g = count::serial();
        let live = count::stats()[0];
        for order in [[1, 2, 3], [3, 2, 1], [2, 1, 3], [2, 3, 1]] {
            let mut t = one_hash();
            for (n, k) in order.into_iter().enumerate() {
                let at = slot(&t, 5, k).expect("a key it holds");
                agl_rt_lru_unlink(&mut t, ESIZE, at);
                assert_eq!(items(&t).len(), 4 - n);
                for (m, k) in order.into_iter().enumerate() {
                    assert_eq!(slot(&t, 5, k).is_some(), m > n);
                }
            }
            // The slot last freed is the first used again.
            add(&mut t, 5, 7, 70);
            assert_eq!(items(&t), [(8, 80), (9, 90), (7, 70)]);
            assert_eq!(len(t.entries), 5);
            count::release(t.entries, None);
            index_release(t.index);
        }
        assert_eq!(count::stats()[0], live);
    }

    #[test]
    fn a_change_of_a_shared_value_copies_it_and_a_touch_of_the_last_does_not() {
        let _g = count::serial();
        let live = count::stats()[0];
        let before = [(1, 10), (8, 80), (2, 20), (9, 90), (3, 30)];
        type Change = fn(&mut Lru);
        let changes: [(Change, &[i64]); 3] = [
            (
                |t| agl_rt_lru_touch(t, ESIZE, 0, None, None),
                &[8, 2, 9, 3, 1],
            ),
            (
                |t| {
                    add(t, 5, 7, 70);
                },
                &[1, 8, 2, 9, 3, 7],
            ),
            (
                |t| {
                    agl_rt_list_unique(&mut t.entries, ESIZE, None, None);
                    agl_rt_lru_unlink(t, ESIZE, 2);
                },
                &[1, 8, 9, 3],
            ),
        ];
        for (change, after) in changes {
            let kept = one_hash();
            count::agl_rt_retain(kept.entries);
            count::agl_rt_retain(kept.index);
            let mut t = Lru { ..kept };
            agl_rt_lru_touch(&mut t, ESIZE, t.last, None, None);
            assert_eq!(t.entries, kept.entries);
            change(&mut t);
            assert_ne!(t.entries, kept.entries);
            assert_eq!(items(&kept), before);
            let keys: Vec<i64> = items(&t).into_iter().map(|(k, _)| k).collect();
            assert_eq!(keys, after);
            count::release(t.entries, None);
            index_release(t.index);
            count::release(kept.entries, None);
            index_release(kept.index);
        }
        assert_eq!(count::stats()[0], live);
    }

    #[test]
    fn random_calls_agree_with_a_plain_list() {
        let _g = count::serial();
        let live = count::stats()[0];
        // Three hashes for eleven keys, so every chain is walked.
        let mut t = sized(5);
        let mut plain: Vec<(i64, i64)> = Vec::new();
        let mut x = 12345u64;
        for n in 0..5000 {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let (k, what) = (((x >> 33) % 11) as i64, (x >> 50) % 4);
            let hash = k % 3;
            let at = slot(&t, hash, k);
            let was = plain.iter().position(|e| e.0 == k);
            assert_eq!(at.is_some(), was.is_some());
            match (what, at, was) {
                (0, Some(at), Some(was)) => {
                    agl_rt_lru_unlink(&mut t, ESIZE, at);
                    plain.remove(was);
                }
                (_, Some(at), Some(was)) => {
                    agl_rt_lru_touch(&mut t, ESIZE, at, None, None);
                    // SAFETY: the entry of `at` is live.
                    unsafe { item(&t, at).write((k, n)) };
                    plain.remove(was);
                    plain.push((k, n));
                }
                (0, ..) => {}
                _ => {
                    if t.len == t.capacity {
                        let first = t.first;
                        agl_rt_lru_unlink(&mut t, ESIZE, first);
                        plain.remove(0);
                    }
                    add(&mut t, hash, k, n);
                    plain.push((k, n));
                }
            }
            assert_eq!(items(&t), plain);
        }
        assert_eq!(len(t.entries), 5);
        count::release(t.entries, None);
        index_release(t.index);
        assert_eq!(count::stats()[0], live);
    }
}
