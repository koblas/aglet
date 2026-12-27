//! `std.collections`: `Lru` (DOC-SPEC 13, "Linked structures"; design 939).
//! It is a record of the program that no source can name a field of:
//! `(entries, index, first, last, free, len, capacity, seed)`, an entry
//! `(hash, same, prev, next, item)`, its item the `Option` of a key and a
//! value; `seed` is what the keys are hashed under.
//!
//! `prev` and `next` chain the live entries from the one used longest ago
//! to the latest; `next` chains the free ones, the last freed first.
//! `index` is a tree from the hash of a key to the first entry that has
//! it, and `same` gives the next one. A member looks its key up before it
//! takes the value to change, so a call that finds nothing copies nothing.

use super::coll::{owned, some_mut, update_item};
use super::collections::{int, read};
use super::{Entry, arg, int_arg, receiver, unchecked};
use crate::counted::Counted;
use crate::eval::{Eval, Interp, internal};
use crate::ordered::Ordered;
use crate::value::{Data, Linked, Value, equal, hash};
use agl_ir::Loc;
use std::convert::Infallible;
use std::sync::Arc;

/// The type's name in `Program::std_types`.
pub(crate) const LRU: &str = "collections.Lru";

/// The end of a chain.
const END: i128 = -1;

/// Where an entry holds each of its parts.
const HASH: usize = 0;
const SAME: usize = 1;
const PREV: usize = 2;
const NEXT: usize = 3;
const ITEM: usize = 4;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Lru"], "sized", |i, _, a, loc| {
        let (capacity, _) = int_arg(a, 0)?;
        if capacity < 1 {
            return unchecked("Positive", capacity, loc);
        }
        let Some(ty) = i.linked.lru else {
            return internal("a program without `collections.Lru`");
        };
        Ok(Value::built(
            ty,
            i.made_targs(),
            None,
            empty(capacity, i.keys().seed),
        ))
    }),
    Entry(&["Lru"], "get", |i, _, a, _| {
        let Some(slot) = find(i, a)?.1 else {
            return Ok(i.option(None));
        };
        // The entry used last stays where it is, and nothing is copied.
        if cache(a)?.last != slot {
            cache_mut(a)?.touch(slot)?;
        }
        value_at(i, a, slot)
    }),
    Entry(&["Lru"], "peek", |i, _, a, _| match find(i, a)?.1 {
        Some(slot) => value_at(i, a, slot),
        None => Ok(i.option(None)),
    }),
    Entry(&["Lru"], "has", |i, _, a, _| {
        Ok(Value::Bool(find(i, a)?.1.is_some()))
    }),
    Entry(&["Lru"], "len", |_, _, a, _| Ok(int(cache(a)?.len))),
    Entry(&["Lru"], "insert", insert),
    Entry(&["Lru"], "update", update),
    Entry(&["Lru"], "remove", remove),
];

/// The fields of an `Lru` with no entry; it reserves nothing for its
/// capacity.
fn empty(capacity: i128, seed: u64) -> Vec<Value> {
    let index = Value::TreeMap(Counted::new(Ordered::default()));
    [Value::list(Vec::new()), index]
        .into_iter()
        .chain([END, END, END, 0, capacity, i128::from(seed.cast_signed())].map(int))
        .collect()
}

/// The hash of key `a[1]`, and the slot of its entry in receiver `a[0]`.
fn find(i: &Interp<'_>, a: &[Value]) -> Eval<(i128, Option<i128>)> {
    let key = arg(a, 1)?;
    let c = cache(a)?;
    let h = i128::from(hash(key, c.seed, i.linked).cast_signed());
    Ok((h, c.find(h, key, i.linked)))
}

/// The value of the live entry of `slot`, as `Some`.
fn value_at(i: &Interp<'_>, a: &[Value], slot: i128) -> Eval<Value> {
    match cache(a)?.entry(slot).and_then(|e| e.item()) {
        Some((_, v)) => Ok(i.option(Some(v.clone()))),
        None => internal("a live entry of an `Lru` with no item"),
    }
}

/// A key it holds keeps its stored key and gets the new value; a new one
/// takes the place of the entry used longest ago when there is no room
/// (LNK-19).
fn insert(i: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let (h, found) = find(i, a)?;
    let (key, value) = (arg(a, 1)?.clone(), arg(a, 2)?.clone());
    let some = |k, v| i.option(Some(Value::Tuple(Arc::new(vec![k, v]))));
    let none = i.option(None);
    if let Some(slot) = found {
        let stored = cache(a)?.entry(slot).and_then(|e| e.item());
        let key = stored.map_or(key, |(k, _)| k.clone());
        let mut c = cache_mut(a)?;
        c.touch(slot)?;
        c.swap(slot, some(key, value))?;
        return Ok(none);
    }
    let c = cache(a)?;
    let (first, full) = (c.first, c.len >= c.capacity);
    let mut c = cache_mut(a)?;
    let dropped = if full { c.take(first, none)? } else { none };
    c.add(h, some(key, value))?;
    Ok(dropped)
}

/// The entry it finds is used before the body runs, so also when the body
/// traps (decision UP-6).
fn update(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let body = arg(a, 2)?.clone();
    let Some(slot) = find(i, a)?.1 else {
        return Ok(i.option(None));
    };
    let mut c = cache_mut(a)?;
    c.touch(slot)?;
    let Value::Tuple(pair) = some_mut(c.part(slot, ITEM)?)? else {
        return internal("an entry of an `Lru` that holds no pair");
    };
    update_item(i, Arc::make_mut(pair).get_mut(1), &body, loc)
}

fn remove(i: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let none = i.option(None);
    let Some(slot) = find(i, a)?.1 else {
        return Ok(none);
    };
    let value = value_at(i, a, slot)?;
    cache_mut(a)?.take(slot, none)?;
    Ok(value)
}

// ---- reading ----

/// An `Lru`, to read.
#[derive(Clone, Copy)]
pub(crate) struct Cache<'a> {
    entries: &'a [Value],
    index: &'a Ordered<(Value, Value)>,
    first: i128,
    last: i128,
    len: i128,
    capacity: i128,
    /// What its keys are hashed under.
    seed: u64,
}

/// One entry of a [`Cache`].
#[derive(Clone, Copy)]
struct Used<'a> {
    same: i128,
    next: i128,
    /// The key and the value as the `Option` they are stored as.
    option: &'a Value,
}

impl<'a> Used<'a> {
    /// The key and the value, when the entry is live.
    fn item(&self) -> Option<(&'a Value, &'a Value)> {
        let Value::Data(d) = self.option else {
            return None;
        };
        match d.fields.first()? {
            Value::Tuple(kv) => Some((kv.first()?, kv.get(1)?)),
            _ => None,
        }
    }
}

impl<'a> Cache<'a> {
    /// The parts of `d`, which is an `Lru` by its type.
    pub(crate) fn of(d: &'a Data) -> Option<Self> {
        let [
            Value::List(entries),
            Value::TreeMap(index),
            first,
            last,
            _,
            len,
            capacity,
            seed,
        ] = d.fields.as_slice()
        else {
            return None;
        };
        Some(Cache {
            entries: entries.as_slice(),
            index,
            first: read(Some(first))?,
            last: read(Some(last))?,
            len: read(Some(len))?,
            capacity: read(Some(capacity))?,
            seed: read(Some(seed))? as u64,
        })
    }

    pub(crate) fn len(&self) -> i128 {
        self.len
    }

    pub(crate) fn capacity(&self) -> i128 {
        self.capacity
    }

    /// The slot of the entry used longest ago, where a walk starts.
    pub(crate) fn first(&self) -> i128 {
        self.first
    }

    /// The key and the value of the live entry of `slot`, and the slot of
    /// the one used next after it; `None` past the last.
    pub(crate) fn used(&self, slot: i128) -> Option<((&'a Value, &'a Value), i128)> {
        let e = self.entry(slot)?;
        Some((e.item()?, e.next))
    }

    fn entry(&self, slot: i128) -> Option<Used<'a>> {
        let Value::Tuple(e) = self.entries.get(usize::try_from(slot).ok()?)? else {
            return None;
        };
        Some(Used {
            same: read(e.get(SAME))?,
            next: read(e.get(NEXT))?,
            option: e.get(ITEM)?,
        })
    }

    /// The slot of the entry whose key equals `key`, of hash `h`.
    fn find(&self, h: i128, key: &Value, linked: Linked) -> Option<i128> {
        let first = place(self.index, h).ok().and_then(|i| self.index.get(i));
        let mut slot = first.and_then(|(_, s)| read(Some(s)))?;
        while let Some(e) = self.entry(slot) {
            if e.item().is_some_and(|(k, _)| equal(k, key, linked)) {
                return Some(slot);
            }
            slot = e.same;
        }
        None
    }

    /// Each key with its value, from the one used longest ago.
    pub(crate) fn items(self) -> impl Iterator<Item = (&'a Value, &'a Value)> {
        std::iter::successors(self.entry(self.first), move |e| self.entry(e.next))
            .filter_map(|e| e.item())
    }
}

/// Where hash `h` is in `index`, or where it goes.
fn place(index: &Ordered<(Value, Value)>, h: i128) -> Result<usize, usize> {
    let by_hash = |(k, _): &(Value, Value), h: &i128| {
        // Every key is a hash; one that is not goes before them all.
        Ok::<_, Infallible>(read(Some(k)).cmp(&Some(*h)))
    };
    match index.find(&h, by_hash) {
        Ok(at) => at,
        Err(never) => match never {},
    }
}

/// The `Lru` receiver `a[0]`, to read.
fn cache(a: &[Value]) -> Eval<Cache<'_>> {
    if let Value::Data(d) = arg(a, 0)?
        && let Some(c) = Cache::of(d)
    {
        return Ok(c);
    }
    internal("an `Lru` member of a value that is no `Lru`")
}

// ---- writing ----

/// An `Lru`, to change.
struct CacheMut<'a> {
    entries: &'a mut Vec<Value>,
    /// Taken to change only where an entry comes or goes.
    index: &'a mut Counted<Ordered<(Value, Value)>>,
    first: &'a mut Value,
    last: &'a mut Value,
    free: &'a mut Value,
    len: &'a mut Value,
}

/// The receiver `a[0]`, to change: its entries copied first when shared.
fn cache_mut(a: &mut [Value]) -> Eval<CacheMut<'_>> {
    if let Value::Data(d) = receiver(a)?
        && let [
            Value::List(entries),
            Value::TreeMap(index),
            first,
            last,
            free,
            len,
            _,
            _,
        ] = d.write().fields.as_mut_slice()
    {
        return Ok(CacheMut {
            entries: owned(entries),
            index,
            first,
            last,
            free,
            len,
        });
    }
    internal("an `Lru` member of a value that is no `Lru`")
}

/// The number at `v`.
fn number(v: &Value) -> Eval<i128> {
    match read(Some(v)) {
        Some(n) => Ok(n),
        None => internal("an `Lru` with a part that is no number"),
    }
}

impl CacheMut<'_> {
    /// The part `part` of the entry of `slot`, which exists.
    fn part(&mut self, slot: i128, part: usize) -> Eval<&mut Value> {
        let entry = usize::try_from(slot)
            .ok()
            .and_then(|n| self.entries.get_mut(n));
        if let Some(Value::Tuple(e)) = entry
            && let Some(v) = Arc::make_mut(e).get_mut(part)
        {
            return Ok(v);
        }
        internal("a slot of an `Lru` that has no entry")
    }

    fn get(&mut self, slot: i128, part: usize) -> Eval<i128> {
        number(self.part(slot, part)?)
    }

    fn set(&mut self, slot: i128, part: usize, n: i128) -> Eval<()> {
        *self.part(slot, part)? = int(n);
        Ok(())
    }

    /// Puts `option` in the entry of `slot`, and gives what was there.
    fn swap(&mut self, slot: i128, option: Value) -> Eval<Value> {
        Ok(std::mem::replace(self.part(slot, ITEM)?, option))
    }

    fn add_len(&mut self, by: i128) -> Eval<()> {
        *self.len = int(number(self.len)? + by);
        Ok(())
    }

    /// Puts the entry of `slot`, on no chain, at the end of the order.
    fn link(&mut self, slot: i128) -> Eval<()> {
        let last = number(self.last)?;
        self.set(slot, PREV, last)?;
        self.set(slot, NEXT, END)?;
        if last == END {
            *self.first = int(slot);
        } else {
            self.set(last, NEXT, slot)?;
        }
        *self.last = int(slot);
        Ok(())
    }

    /// Takes the live entry of `slot` off the order.
    fn unlink(&mut self, slot: i128) -> Eval<()> {
        let (prev, next) = (self.get(slot, PREV)?, self.get(slot, NEXT)?);
        if prev == END {
            *self.first = int(next);
        } else {
            self.set(prev, NEXT, next)?;
        }
        if next == END {
            *self.last = int(prev);
        } else {
            self.set(next, PREV, prev)?;
        }
        Ok(())
    }

    /// Makes the live entry of `slot` the one used last.
    fn touch(&mut self, slot: i128) -> Eval<()> {
        self.unlink(slot)?;
        self.link(slot)
    }

    /// Adds an entry of hash `h` that holds `option`, used last, in the slot
    /// last freed or else a new one. No entry has its key.
    fn add(&mut self, h: i128, option: Value) -> Eval<()> {
        let free = number(self.free)?;
        let slot = if free == END {
            let slot = i128::try_from(self.entries.len()).unwrap_or(i128::MAX);
            let entry = [h, END, END, END].map(int).into_iter().chain([option]);
            self.entries.push(Value::Tuple(Arc::new(entry.collect())));
            slot
        } else {
            *self.free = int(self.get(free, NEXT)?);
            self.set(free, HASH, h)?;
            self.swap(free, option)?;
            free
        };
        self.link(slot)?;
        let index = owned(self.index);
        let same = match place(index, h) {
            Ok(at) => index
                .get_mut(at)
                .map(|(_, first)| std::mem::replace(first, int(slot))),
            Err(at) => {
                index.insert_at(at, (int(h), int(slot)));
                None
            }
        };
        *self.part(slot, SAME)? = same.unwrap_or(int(END));
        self.add_len(1)
    }

    /// Takes the live entry of `slot` out, leaving `none` in it, and gives
    /// its item. The entry is the first to be used again.
    fn take(&mut self, slot: i128, none: Value) -> Eval<Value> {
        let item = self.swap(slot, none)?;
        self.unlink(slot)?;
        let (h, same) = (self.get(slot, HASH)?, self.get(slot, SAME)?);
        let index = owned(self.index);
        let first = place(index, h)
            .ok()
            .and_then(|at| Some((at, read(index.get(at).map(|(_, first)| first))?)));
        let Some((at, mut before)) = first else {
            return internal("an entry of an `Lru` that its index lacks");
        };
        if before != slot {
            loop {
                let next = self.get(before, SAME)?;
                if next == slot {
                    break;
                }
                before = next;
            }
            self.set(before, SAME, same)?;
        } else if same == END {
            index.remove_at(at);
        } else if let Some((_, first)) = index.get_mut(at) {
            *first = int(same);
        }
        let free = number(self.free)?;
        self.set(slot, NEXT, free)?;
        *self.free = int(slot);
        self.add_len(-1)?;
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::counted::tests::always_copying;

    fn some(k: i128, v: i128) -> Value {
        let pair = Value::Tuple(Arc::new(vec![int(k), int(v)]));
        Value::data(1, Some(0), vec![pair])
    }

    fn none() -> Value {
        Value::data(1, Some(1), Vec::new())
    }

    fn ok<T>(r: Eval<T>) -> T {
        r.ok().expect("a well-formed `Lru`")
    }

    fn sized(capacity: i128) -> [Value; 1] {
        [Value::data(0, None, empty(capacity, 0))]
    }

    fn slot(a: &[Value], h: i128, k: i128) -> Option<i128> {
        ok(cache(a)).find(h, &int(k), Linked::default())
    }

    fn pair(v: &Value) -> Option<(i128, i128)> {
        let Value::Data(d) = v else {
            panic!("no option")
        };
        match d.fields.first()? {
            Value::Tuple(kv) => Some((ok(number(&kv[0])), ok(number(&kv[1])))),
            _ => panic!("no pair"),
        }
    }

    fn numbers(entry: &Value) -> [i128; 4] {
        match entry {
            Value::Tuple(e) => [HASH, SAME, PREV, NEXT].map(|p| ok(number(&e[p]))),
            _ => panic!("no entry"),
        }
    }

    /// The entries from the one used longest ago, the chains, the index and
    /// the free slots checked against them.
    fn items(a: &[Value]) -> Vec<(i128, i128)> {
        let c = ok(cache(a));
        let Value::Data(d) = &a[0] else {
            panic!("no `Lru`")
        };
        let (mut live, mut before, mut at) = (Vec::new(), END, c.first);
        while at != END {
            let [.., prev, next] = numbers(&c.entries[at as usize]);
            assert_eq!(prev, before);
            live.push(at);
            (before, at) = (at, next);
        }
        assert_eq!(c.last, before);
        assert_eq!(c.len, live.len() as i128);
        // Each hash of the index starts a chain of entries of that hash, and
        // every live entry is on one, once.
        let mut chained = Vec::new();
        for (h, first) in c.index.iter() {
            let mut at = ok(number(first));
            assert_ne!(at, END, "a hash with no entry");
            while at != END {
                let [hash, same, ..] = numbers(&c.entries[at as usize]);
                assert_eq!(hash, ok(number(h)));
                chained.push(at);
                at = same;
            }
        }
        let mut free = Vec::new();
        let mut at = ok(number(&d.fields[4]));
        while at != END {
            free.push(at);
            assert!(c.entry(at).is_some_and(|e| e.item().is_none()));
            at = numbers(&c.entries[at as usize])[NEXT];
        }
        let mut sorted = live.clone();
        sorted.sort_unstable();
        chained.sort_unstable();
        assert_eq!(chained, sorted);
        sorted.extend(free);
        sorted.sort_unstable();
        let all: Vec<i128> = (0..c.entries.len() as i128).collect();
        assert_eq!(sorted, all);
        let out: Vec<_> = c
            .items()
            .map(|(k, v)| (ok(number(k)), ok(number(v))))
            .collect();
        assert_eq!(out.len(), live.len());
        out
    }

    /// Keys 1, 2 and 3 of one hash, among two of others.
    fn one_hash() -> [Value; 1] {
        let mut a = sized(9);
        for (h, k) in [(5, 1), (4, 8), (5, 2), (6, 9), (5, 3)] {
            ok(ok(cache_mut(&mut a)).add(h, some(k, k * 10)));
        }
        a
    }

    #[test]
    fn keys_of_one_hash_are_told_apart() {
        let a = one_hash();
        assert_eq!(items(&a), [(1, 10), (8, 80), (2, 20), (9, 90), (3, 30)]);
        for k in [1, 2, 3] {
            let at = slot(&a, 5, k).expect("a key it holds");
            let c = ok(cache(&a));
            let item = c.entry(at).and_then(|e| e.item());
            assert_eq!(item.map(|(_, v)| ok(number(v))), Some(k * 10));
        }
        for (h, k) in [(5, 8), (5, 4), (4, 1), (7, 1)] {
            assert_eq!(slot(&a, h, k), None);
        }
    }

    #[test]
    fn an_entry_leaves_its_chain_from_either_end_and_the_middle() {
        let check = || {
            let start = one_hash();
            for order in [[1, 2, 3], [3, 2, 1], [2, 1, 3], [2, 3, 1]] {
                let mut a = start.clone();
                for (n, k) in order.into_iter().enumerate() {
                    let at = slot(&a, 5, k).expect("a key it holds");
                    let gone = ok(ok(cache_mut(&mut a)).take(at, none()));
                    assert_eq!(pair(&gone), Some((k, k * 10)));
                    assert_eq!(items(&a).len(), 4 - n);
                    for (m, k) in order.into_iter().enumerate() {
                        assert_eq!(slot(&a, 5, k).is_some(), m > n);
                    }
                }
                // The slot last freed is the first used again.
                ok(ok(cache_mut(&mut a)).add(5, some(7, 70)));
                assert_eq!(items(&a), [(8, 80), (9, 90), (7, 70)]);
                assert_eq!(ok(cache(&a)).entries.len(), 5);
            }
            assert_eq!(items(&start).len(), 5);
        };
        check();
        always_copying(check);
    }

    #[test]
    fn random_calls_agree_with_a_plain_list() {
        // Three hashes for eleven keys, so every chain is walked.
        let mut a = sized(5);
        let mut plain: Vec<(i128, i128)> = Vec::new();
        let mut x = 12345u64;
        for n in 0..5000 {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let (k, what) = (i128::from((x >> 33) % 11), (x >> 50) % 4);
            let h = k % 3;
            let at = slot(&a, h, k);
            let was = plain.iter().position(|e| e.0 == k);
            assert_eq!(at.is_some(), was.is_some());
            match (what, at, was) {
                (0, Some(at), Some(was)) => {
                    ok(ok(cache_mut(&mut a)).take(at, none()));
                    plain.remove(was);
                }
                (_, Some(at), Some(was)) => {
                    let mut c = ok(cache_mut(&mut a));
                    ok(c.touch(at));
                    ok(c.swap(at, some(k, n)));
                    plain.remove(was);
                    plain.push((k, n));
                }
                (0, ..) => {}
                _ => {
                    if plain.len() == 5 {
                        let first = ok(cache(&a)).first;
                        let gone = ok(ok(cache_mut(&mut a)).take(first, none()));
                        assert_eq!(pair(&gone), Some(plain.remove(0)));
                    }
                    ok(ok(cache_mut(&mut a)).add(h, some(k, n)));
                    plain.push((k, n));
                }
            }
            assert_eq!(items(&a), plain);
        }
        assert_eq!(ok(cache(&a)).entries.len(), 5);
    }
}
