//! The hash table behind `Map` and `Set` (DOC-SPEC 13, "Order in `Map` and
//! `Set`"; design 962): one buffer of exactly as many slots as its
//! capacity, so the heap a value holds says only how much it has held
//! (decision SR-F2). `agl-rt`'s `table.rs` is the other back end's; both
//! place entries by [`crate::hash`], and both change a table by the rules
//! of [`Keys`], so one seed gives one walk order in both.

use crate::counted::{self, Counted, Stored};
use crate::hash::{self, after, full, probe};
use crate::value::{Linked, Value, equal, hash};

/// An entry: a `Set`'s item, or a `Map`'s key and value.
pub(crate) trait Entry: Clone {
    /// Whether an insert replaces what an entry of its key has.
    const VALUED: bool;

    fn key(&self) -> &Value;

    /// Takes the value of `other`, of an equal key: the stored key stays
    /// (DOC-SPEC 13).
    fn replace(&mut self, other: Self);
}

impl Entry for Value {
    const VALUED: bool = false;

    fn key(&self) -> &Value {
        self
    }

    fn replace(&mut self, _: Self) {}
}

impl Entry for (Value, Value) {
    const VALUED: bool = true;

    fn key(&self) -> &Value {
        &self.0
    }

    fn replace(&mut self, other: Self) {
        self.1 = other.1;
    }
}

/// A slot: the hash of its entry's key, 0 with no entry.
#[derive(Clone, Debug)]
struct Slot<T> {
    hash: u64,
    entry: Option<T>,
}

/// A hash table of 2^`log2` slots, none when `log2` is 0. No two entries
/// have equal keys.
#[derive(Clone, Debug)]
pub(crate) struct HashTable<T> {
    seed: u64,
    log2: u32,
    len: usize,
    /// How many slots the pops of a table of this shape looked at
    /// ([`hash::pick`]). A clone has it too, so which entry a `pop` takes
    /// never tells how many owners there were.
    looks: u32,
    slots: Vec<Slot<T>>,
}

impl<T> Default for HashTable<T> {
    fn default() -> Self {
        HashTable::empty(0, 0)
    }
}

impl<T> HashTable<T> {
    fn empty(seed: u64, log2: u32) -> Self {
        let mut slots = Vec::new();
        slots.reserve_exact(hash::slots(log2));
        slots.extend((0..hash::slots(log2)).map(|_| Slot {
            hash: 0,
            entry: None,
        }));
        HashTable {
            seed,
            log2,
            len: 0,
            looks: 0,
            slots,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn seed(&self) -> u64 {
        self.seed
    }

    /// The hash of each entry's key and the entry, in walk order.
    pub(crate) fn hashed(&self) -> impl DoubleEndedIterator<Item = (u64, &T)> {
        self.slots
            .iter()
            .filter_map(|s| Some((s.hash, s.entry.as_ref()?)))
    }

    /// The entries in walk order.
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = &T> {
        self.slots.iter().filter_map(|s| s.entry.as_ref())
    }

    /// The entries in walk order, whose keys may not change.
    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.slots.iter_mut().filter_map(|s| s.entry.as_mut())
    }

    /// The entries in walk order.
    pub(crate) fn into_items(self) -> impl Iterator<Item = T> {
        self.slots.into_iter().filter_map(|s| s.entry)
    }

    /// The number of the first slot from `at` on that has an entry.
    pub(crate) fn next_slot(&self, at: usize) -> Option<usize> {
        let rest = self.slots.get(at..)?;
        Some(at + rest.iter().position(|s| s.entry.is_some())?)
    }

    /// The entry in slot `at`.
    pub(crate) fn at(&self, at: usize) -> Option<&T> {
        self.slots.get(at)?.entry.as_ref()
    }

    /// The entry in slot `at`. Its key may change only when the table is
    /// read no more.
    pub(crate) fn at_mut(&mut self, at: usize) -> Option<&mut T> {
        self.slots.get_mut(at)?.entry.as_mut()
    }

    fn hash_at(&self, i: usize) -> u64 {
        self.slots.get(i).map_or(0, |s| s.hash)
    }

    /// The entries of hash `x` that `same` accepts have a slot, or where
    /// one goes.
    fn probe(&self, x: u64, mut same: impl FnMut(&T) -> bool) -> Result<usize, usize> {
        probe(
            self.log2,
            x,
            |i| self.hash_at(i),
            |i| self.at(i).is_some_and(&mut same),
        )
    }

    /// The entries of hash `x`, which lie together.
    pub(crate) fn of_hash(&self, x: u64) -> Vec<&T> {
        let mut found = Vec::new();
        // Asked of every entry of the hash, and content with none.
        let _ = probe(
            self.log2,
            x,
            |i| self.hash_at(i),
            |i| {
                found.extend(self.at(i));
                false
            },
        );
        found
    }

    /// Puts an entry of hash `x` in slot `p`, where [`Self::probe`] says it
    /// goes; the table has room for it.
    fn put_at(&mut self, p: usize, x: u64, entry: T) {
        let mut to = hash::gap(self.log2, p, |i| self.hash_at(i));
        let mut moved = 0;
        while to != p {
            let from = to.wrapping_sub(1) & (self.slots.len() - 1);
            self.slots.swap(from, to);
            to = from;
            moved += 1;
        }
        crate::probe::shifted(moved);
        if let Some(s) = self.slots.get_mut(p) {
            *s = Slot {
                hash: x,
                entry: Some(entry),
            };
            self.len += 1;
        }
    }

    /// Takes the entry out of slot `i`: the rest of its run moves back.
    fn take_at(&mut self, mut i: usize) -> Option<T> {
        let s = self.slots.get_mut(i)?;
        s.hash = 0;
        let out = s.entry.take()?;
        self.len -= 1;
        let mut moved = 0;
        loop {
            let next = after(i, self.log2);
            if !hash::moves_back(next, self.hash_at(next), self.log2) {
                break;
            }
            self.slots.swap(i, next);
            i = next;
            moved += 1;
        }
        crate::probe::shifted(moved);
        Some(out)
    }
}

impl<T: Entry> HashTable<T> {
    /// The hash of `key` here, and the slot of its entry or where it goes.
    fn find(&self, key: &Value, linked: Linked) -> (u64, Result<usize, usize>) {
        let x = full(hash(key, self.seed, linked), self.seed);
        (x, self.probe(x, |e| equal(e.key(), key, linked)))
    }

    /// The entry whose key equals `key`.
    pub(crate) fn get(&self, key: &Value, linked: Linked) -> Option<&T> {
        self.at(self.find(key, linked).1.ok()?)
    }
}

/// How a `Map` or `Set` made or changed now places its keys: under the
/// running program's seed, or a constant's.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Keys {
    pub(crate) seed: u64,
    pub(crate) linked: Linked,
}

impl Keys {
    /// A table of `items`, put in one by one: of equal keys the first
    /// stays and the last value wins (SR-13).
    pub(crate) fn table<T: Entry>(self, items: impl IntoIterator<Item = T>) -> HashTable<T> {
        let mut t = HashTable::empty(self.seed, 0);
        for e in items {
            self.add(&mut t, e);
        }
        t
    }

    /// [`Keys::table`], or the index of the first of `items` whose key an
    /// earlier one has.
    pub(crate) fn distinct<T: Entry>(self, items: Vec<T>) -> Result<HashTable<T>, usize> {
        let mut t = HashTable::empty(self.seed, 0);
        for (n, e) in items.into_iter().enumerate() {
            if !self.add(&mut t, e) {
                return Err(n);
            }
        }
        Ok(t)
    }

    /// Puts `e` in a table under this seed. Whether it is a new key.
    pub(crate) fn add<T: Entry>(self, t: &mut HashTable<T>, e: T) -> bool {
        let (mut x, mut found) = t.find(e.key(), self.linked);
        if found.is_err() {
            let log2 = hash::room(t.len, t.log2);
            if log2 != t.log2 {
                *t = self.moved(std::mem::take(t), log2);
                (x, found) = t.find(e.key(), self.linked);
            }
        }
        put(t, x, found, e)
    }

    /// `Map.insert` and `Set.insert`: `e` put in the table, copied first
    /// when it has another owner. One that changes nothing copies nothing.
    pub(crate) fn insert<T: Entry>(self, slot: &mut Counted<HashTable<T>>, e: T)
    where
        HashTable<T>: Stored,
    {
        let (x, found) = slot.find(e.key(), self.linked);
        let log2 = match found {
            Ok(_) if !T::VALUED => return,
            Ok(_) => slot.log2,
            Err(_) => hash::room(slot.len, slot.log2),
        };
        if self.writable(slot, log2) {
            put(slot.write(), x, found, e);
        } else if let Some(t) = slot.get_mut() {
            let (x, found) = t.find(e.key(), self.linked);
            put(t, x, found, e);
        }
    }

    /// `Map.remove` and `Set.remove`: the entry of `key` taken out of the
    /// table, copied first when it has another owner; `None`, and no
    /// change, when there is none.
    pub(crate) fn remove<T: Entry>(self, slot: &mut Counted<HashTable<T>>, key: &Value) -> Option<T>
    where
        HashTable<T>: Stored,
    {
        let (t, at) = self.change(slot, key)?;
        t.take_at(at)
    }

    /// `Map.pop` and `Set.pop`: the entry [`hash::pick`] names taken out of
    /// the table, copied first when it has another owner; `None`, and no
    /// change, when it has none.
    pub(crate) fn pop<T: Entry>(self, slot: &mut Counted<HashTable<T>>) -> Option<T>
    where
        HashTable<T>: Stored,
    {
        if slot.is_empty() {
            return None;
        }
        let log2 = hash::fewer(slot.len, slot.log2);
        let t = if self.writable(slot, log2) {
            slot.write()
        } else {
            slot.get_mut()?
        };
        let mut looks = t.looks;
        let at = hash::pick(log2, &mut looks, |i| t.hash_at(i));
        t.looks = looks;
        t.take_at(at)
    }

    /// The table in `slot` to change, copied first when it has another
    /// owner, and the slot of `key`'s entry in it; `None`, and no copy,
    /// when there is none.
    pub(crate) fn change<'t, T: Entry>(
        self,
        slot: &'t mut Counted<HashTable<T>>,
        key: &Value,
    ) -> Option<(&'t mut HashTable<T>, usize)>
    where
        HashTable<T>: Stored,
    {
        let at = slot.find(key, self.linked).1.ok()?;
        let log2 = slot.log2;
        if self.writable(slot, log2) {
            return Some((slot.write(), at));
        }
        let t = slot.get_mut()?;
        let at = t.find(key, self.linked).1.ok()?;
        Some((t, at))
    }

    /// The table in `slot`, to change each of its values, copied first when
    /// it has another owner; `None`, and no copy, when it has no entry.
    pub(crate) fn change_all<T: Entry>(
        self,
        slot: &mut Counted<HashTable<T>>,
    ) -> Option<&mut HashTable<T>>
    where
        HashTable<T>: Stored,
    {
        if slot.is_empty() {
            return None;
        }
        let log2 = slot.log2;
        if self.writable(slot, log2) {
            Some(slot.write())
        } else {
            slot.get_mut()
        }
    }

    /// Gets the table in `slot` ready for a change to one of `log2` under
    /// this seed. `true` when it is one, with every slot as it was: a
    /// [`Counted::write`] is left to do. Else a table of this owner alone
    /// takes its place, whoever owned the old one, so that a walk never
    /// tells how many owners there were.
    fn writable<T: Entry>(self, slot: &mut Counted<HashTable<T>>, log2: u32) -> bool {
        let sole = slot.sole();
        if !sole {
            crate::probe::copied();
        }
        if slot.seed == self.seed && slot.log2 == log2 {
            return true;
        }
        let copying = counted::copying();
        if copying {
            counted::copied();
            if !sole {
                counted::missed();
            }
        }
        let old = match slot.get_mut() {
            Some(t) if !copying => std::mem::take(t),
            _ => HashTable::clone(slot),
        };
        *slot = Counted::new(self.moved(old, log2));
        false
    }

    /// The entries of `t`, put in walk order in a table of `log2` under
    /// this seed.
    fn moved<T: Entry>(self, t: HashTable<T>, log2: u32) -> HashTable<T> {
        let mut to = HashTable::empty(self.seed, log2);
        let reseeded = t.seed != self.seed;
        for s in t.slots {
            let Some(e) = s.entry else { continue };
            let x = if reseeded {
                full(hash(e.key(), self.seed, self.linked), self.seed)
            } else {
                s.hash
            };
            // No entry's key equals another's.
            let (Ok(p) | Err(p)) = to.probe(x, |_| false);
            to.put_at(p, x, e);
        }
        to
    }
}

/// Puts `e`, of hash `x`, in `t` where a find found it or its place.
/// Whether it is a new key.
fn put<T: Entry>(t: &mut HashTable<T>, x: u64, found: Result<usize, usize>, e: T) -> bool {
    match found {
        Ok(at) => {
            if let Some(old) = t.at_mut(at) {
                old.replace(e);
            }
            false
        }
        Err(at) => {
            t.put_at(at, x, e);
            true
        }
    }
}

impl<T: Entry> HashTable<T> {
    /// A table with every slot as here, its entries `items` in walk order.
    fn with_items(&self, mut items: impl Iterator<Item = T>) -> Self {
        HashTable {
            slots: {
                let mut slots = Vec::new();
                slots.reserve_exact(self.slots.len());
                slots.extend(self.slots.iter().map(|s| Slot {
                    hash: s.hash,
                    entry: s.entry.as_ref().and_then(|_| items.next()),
                }));
                slots
            },
            ..*self
        }
    }
}

impl Stored for HashTable<Value> {
    fn values(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.iter()
    }

    fn with_values(&self, values: Vec<Value>) -> Self {
        self.with_items(values.into_iter())
    }
}

impl Stored for HashTable<(Value, Value)> {
    fn values(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.iter().flat_map(|(k, v)| [k, v])
    }

    fn with_values(&self, values: Vec<Value>) -> Self {
        let mut values = values.into_iter();
        self.with_items(std::iter::from_fn(|| {
            Some((values.next()?, values.next()?))
        }))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use agl_ir::IntTy;

    pub(crate) fn keys(seed: u64) -> Keys {
        Keys {
            seed,
            linked: Linked::default(),
        }
    }

    fn int(n: i128) -> Value {
        Value::Int(n, IntTy::Int)
    }

    fn num(v: &Value) -> i128 {
        match v {
            Value::Int(n, _) => *n,
            _ => panic!("not an Int: {v:?}"),
        }
    }

    type Map = Counted<HashTable<(Value, Value)>>;

    fn pairs(t: &HashTable<(Value, Value)>) -> Vec<(i128, i128)> {
        t.iter().map(|(k, v)| (num(k), num(v))).collect()
    }

    /// Every slot: its hash and its entry.
    fn layout(t: &HashTable<(Value, Value)>) -> Vec<(u64, Option<(i128, i128)>)> {
        t.slots
            .iter()
            .map(|s| (s.hash, s.entry.as_ref().map(|(k, v)| (num(k), num(v)))))
            .collect()
    }

    #[test]
    fn inserts_and_removes_match_a_vec_and_leave_snapshots() {
        let mut maps: Vec<Map> = vec![Counted::new(HashTable::empty(1, 0))];
        let mut models: Vec<Vec<(i128, i128)>> = vec![Vec::new()];
        let mut x = 0x2545_f491_4f6c_dd1d_u64;
        let mut below = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for step in 0..20_000 {
            let i = below(maps.len() as u64) as usize;
            let k = i128::from(below(200));
            // Two seeds in turn, so tables are re-seeded too.
            let keys = keys(step / 5_000 % 2);
            let at = models[i].iter().position(|e| e.0 == k);
            match below(20) {
                0 if maps.len() < 8 => {
                    maps.push(maps[i].clone());
                    models.push(models[i].clone());
                }
                0..=11 => {
                    keys.insert(&mut maps[i], (int(k), int(i128::from(step))));
                    match at {
                        Some(at) => models[i][at].1 = i128::from(step),
                        None => models[i].push((k, i128::from(step))),
                    }
                }
                12 | 13 => {
                    let got = keys.pop(&mut maps[i]);
                    assert_eq!(got.is_some(), !models[i].is_empty());
                    if let Some((k, v)) = got {
                        let at = models[i].iter().position(|e| e.0 == num(&k));
                        assert_eq!(models[i].swap_remove(at.unwrap()).1, num(&v));
                    }
                }
                _ => {
                    let got = keys.remove(&mut maps[i], &int(k)).map(|e| num(&e.1));
                    assert_eq!(got, at.map(|at| models[i].swap_remove(at).1));
                }
            }
            if step % 100 > 0 {
                continue;
            }
            for (t, model) in maps.iter().zip(&models) {
                let mut got = pairs(t);
                got.sort_unstable();
                let mut want = model.clone();
                want.sort_unstable();
                assert_eq!(got, want);
                assert_eq!(t.len(), model.len());
                assert!(t.len() * 4 <= t.slots.len() * 3);
                for (k, v) in model {
                    let e = t.get(&int(*k), Linked::default());
                    assert_eq!(e.map(|e| num(&e.1)), Some(*v));
                }
            }
        }
    }

    #[test]
    fn the_layout_does_not_tell_how_the_table_was_built() {
        for seed in 0..200 {
            let n = 1 + i128::from(seed) % 30;
            let up = keys(seed).table((0..n).map(|k| (int(k), int(k))));
            let mut down: Map = Counted::new(keys(seed).table([]));
            for k in (0..n).rev() {
                keys(seed).insert(&mut down, (int(k), int(k)));
            }
            assert_eq!(layout(&up), layout(&down));
            // A copy keeps every slot, and so does one that shares nothing.
            assert_eq!(layout(&up), layout(&up.clone()));
            let values = up.values().cloned().collect();
            assert_eq!(layout(&up), layout(&up.with_values(values)));
        }
    }

    #[test]
    fn a_table_has_exactly_its_capacity() {
        let mut t: Map = Counted::new(keys(3).table([]));
        let mut sizes = vec![t.slots.capacity()];
        for k in 0..13 {
            keys(3).insert(&mut t, (int(k), int(0)));
            sizes.push(t.slots.capacity());
        }
        assert_eq!(sizes, [0, 4, 4, 4, 8, 8, 8, 16, 16, 16, 16, 16, 16, 32]);
        for k in 0..13 {
            keys(3).remove(&mut t, &int(k));
        }
        assert_eq!((t.slots.capacity(), t.len()), (32, 0));
        // A `pop` moves it to the smallest it fills to 3/8 at most.
        for k in 0..3 {
            keys(3).insert(&mut t, (int(k), int(0)));
        }
        assert!(keys(3).pop(&mut t).is_some());
        assert_eq!((t.slots.capacity(), t.len()), (8, 2));
    }

    /// As `agl-rt`'s table, by the same rule: the bounds it holds in a drain
    /// and with inserts between, and the entry it takes with two owners.
    #[test]
    fn a_pop_visits_few_slots_and_takes_what_it_would_with_one_owner() {
        let table = || Counted::new(keys(5).table((0..768).map(|k| (int(k), int(k)))));
        let mut visited = 0;
        let mut pop = |t: &mut Map| {
            let (log2, looks) = (t.log2, t.looks);
            let e = keys(5).pop(t);
            assert!(t.log2 != log2 || t.looks > looks, "each pop goes on");
            visited += if t.log2 == log2 {
                (t.looks - looks) as usize
            } else {
                hash::slots(log2) + t.looks as usize
            };
            e.map(|e| num(&e.0))
        };
        let (mut alone, mut shared) = (table(), table());
        for n in 0..4_000 {
            for t in [&mut alone, &mut shared] {
                keys(5).insert(t, (int(1_000 + n), int(n)));
            }
            let kept = shared.clone();
            let had = layout(&kept);
            assert_eq!(pop(&mut alone), pop(&mut shared));
            assert_eq!(layout(&kept), had);
        }
        for left in (0..768).rev() {
            let kept = shared.clone();
            let got = pop(&mut alone);
            assert!(got.is_some() && got == pop(&mut shared));
            assert_eq!((shared.len(), kept.len()), (left, left + 1));
            assert_eq!((shared.log2, shared.looks), (alone.log2, alone.looks));
        }
        assert!(visited < 2 * 4_768 * 20, "{visited} slots");
        // An empty one is not copied, whatever the seed.
        let kept = shared.clone();
        assert!(keys(6).pop(&mut shared).is_none() && shared.ptr_eq(&kept));
    }

    #[test]
    fn a_change_that_changes_nothing_keeps_a_shared_table() {
        let mut set = Counted::new(keys(1).table([int(1), int(2)]));
        let other = set.clone();
        keys(2).insert(&mut set, int(2));
        assert!(keys(2).remove(&mut set, &int(3)).is_none());
        assert!(set.ptr_eq(&other));
        keys(2).insert(&mut set, int(3));
        assert_eq!((set.seed(), other.seed()), (2, 1));
        assert_eq!((set.len(), other.len()), (3, 2));
        // With one owner too, the first change takes the current seed.
        drop(other);
        assert_eq!(keys(4).remove(&mut set, &int(3)).map(|v| num(&v)), Some(3));
        assert_eq!(set.seed(), 4);
    }

    #[test]
    fn a_repeat_is_named_where_the_list_has_it() {
        let items = |ns: &[i128]| ns.iter().map(|n| int(*n)).collect::<Vec<_>>();
        assert_eq!(keys(1).distinct(items(&[3, 1, 2, 1, 3])).err(), Some(3));
        assert_eq!(keys(1).distinct(items(&[3, 1, 2])).map(|t| t.len()), Ok(3));
    }
}
