//! `std.collections`: `Slots` and `Id` (DOC-SPEC 13, "Linked structures";
//! design 939). Both are records of the program that no source can name a
//! field of: an `Id` is `(slot, generation)`, and a `Slots` is `(entries,
//! first, last, free, len)`, an entry `(generation, prev, next, item)`.
//!
//! `prev` and `next` chain the live entries in order of insertion; `next`
//! chains the free ones, the last freed first. A by-id member looks the id
//! up before it takes the table to change, so a dead id copies nothing.

use super::coll::{owned, some_mut, update_item};
use super::{Entry, arg, receiver};
use crate::eval::{Eval, Interp, internal};
use crate::value::{Data, Value};
use agl_ir::{IntTy, Loc, TypeArgs, TypeId};
use std::sync::Arc;

/// The two types' names in `Program::std_types`.
pub(crate) const SLOTS: &str = "collections.Slots";
pub(crate) const ID: &str = "collections.Id";

/// The end of a chain.
const END: i128 = -1;
/// The `prev` of a free entry.
const FREED: i128 = -2;
/// The generation past which a slot is not used again: no id is given
/// twice.
const LAST_GENERATION: i128 = i64::MAX as i128;

/// Where an entry holds each of its parts.
const GENERATION: usize = 0;
const PREV: usize = 1;
const NEXT: usize = 2;
const ITEM: usize = 3;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Slots"], "empty", |i, _, _, _| {
        let Some(ty) = i.prog().std_type(SLOTS) else {
            return internal("a program without `collections.Slots`");
        };
        let fields = [Value::list(Vec::new())]
            .into_iter()
            .chain([END, END, END, 0].map(int))
            .collect();
        Ok(Value::built(ty, i.made_targs(), None, fields))
    }),
    Entry(&["Slots"], "insert", |i, _, a, _| {
        let some = i.option(Some(arg(a, 1)?.clone()));
        let (slot, generation) = chains(a)?.insert(some)?;
        let Some(ty) = i.prog().std_type(ID) else {
            return internal("a program without `collections.Id`");
        };
        Ok(id(ty, data(a)?.targs, slot, generation))
    }),
    Entry(&["Slots"], "get", |i, _, a, _| {
        Ok(match live(a)? {
            Some((_, e)) => e.option.clone(),
            None => i.option(None),
        })
    }),
    Entry(&["Slots"], "has", |_, _, a, _| {
        Ok(Value::Bool(live(a)?.is_some()))
    }),
    Entry(&["Slots"], "replace", |i, _, a, _| {
        let Some((slot, _)) = live(a)? else {
            return Ok(i.option(None));
        };
        let some = i.option(Some(arg(a, 2)?.clone()));
        chains(a)?.swap(slot, some)
    }),
    Entry(&["Slots"], "update", |i, _, a, loc| {
        let body = arg(a, 2)?.clone();
        let Some((slot, _)) = live(a)? else {
            return Ok(i.option(None));
        };
        let mut c = chains(a)?;
        let item = some_mut(c.part(slot, ITEM)?)?;
        update_item(i, Some(item), &body, loc)
    }),
    Entry(&["Slots"], "remove", remove),
    Entry(&["Slots"], "len", |_, _, a, _| Ok(int(table(a)?.len()))),
    Entry(&["Slots"], "is_empty", |_, _, a, _| {
        Ok(Value::Bool(table(a)?.len() == 0))
    }),
];

fn remove(i: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let none = i.option(None);
    let Some((slot, _)) = live(a)? else {
        return Ok(none);
    };
    let mut c = chains(a)?;
    let old = c.swap(slot, none)?;
    c.unlink(slot)?;
    Ok(old)
}

pub(super) fn int(n: i128) -> Value {
    Value::Int(n, IntTy::Int)
}

pub(super) fn read(v: Option<&Value>) -> Option<i128> {
    match v {
        Some(Value::Int(n, _)) => Some(*n),
        _ => None,
    }
}

/// The id of `slot` and `generation`, of type `ty` with arguments `targs`.
pub(crate) fn id(ty: TypeId, targs: TypeArgs, slot: i128, generation: i128) -> Value {
    Value::built(ty, targs, None, vec![int(slot), int(generation)])
}

// ---- reading ----

/// A `Slots` value, to read.
#[derive(Clone, Copy)]
pub(crate) struct Table<'a> {
    entries: &'a [Value],
    first: i128,
    free: i128,
    len: i128,
}

/// One entry of a [`Table`].
#[derive(Clone, Copy)]
pub(crate) struct Slot<'a> {
    generation: i128,
    prev: i128,
    next: i128,
    /// The item as the `Option` it is stored as.
    option: &'a Value,
}

impl<'a> Table<'a> {
    /// The table `d` is, when its fields are those of one.
    pub(crate) fn of(d: &'a Data) -> Option<Self> {
        let [Value::List(entries), first, _, free, len] = d.fields.as_slice() else {
            return None;
        };
        Some(Table {
            entries: entries.as_slice(),
            first: read(Some(first))?,
            free: read(Some(free))?,
            len: read(Some(len))?,
        })
    }

    /// The slot of the first item, or one with no entry.
    pub(crate) fn first(&self) -> i128 {
        self.first
    }

    fn len(&self) -> i128 {
        self.len
    }

    /// The entry of `slot`, free or not; `None` where none was ever made.
    pub(crate) fn entry(&self, slot: i128) -> Option<Slot<'a>> {
        let Value::Tuple(e) = self.entries.get(usize::try_from(slot).ok()?)? else {
            return None;
        };
        Some(Slot {
            generation: read(e.get(GENERATION))?,
            prev: read(e.get(PREV))?,
            next: read(e.get(NEXT))?,
            option: e.get(ITEM)?,
        })
    }

    /// The entry an id names, when its item is still there. The mark of a
    /// free entry is asked too: in a copy that went its own way, a free
    /// slot may have the generation the id has.
    fn live(&self, slot: i128, generation: i128) -> Option<Slot<'a>> {
        self.entry(slot)
            .filter(|e| e.prev != FREED && e.generation == generation)
    }

    /// The items in order, each with its slot and generation.
    pub(crate) fn items(self) -> impl Iterator<Item = (i128, i128, &'a Value)> {
        self.chain(self.first)
            .filter_map(|(slot, e)| Some((slot, e.generation, e.item()?)))
    }

    /// The slot and generation of each id the next inserts give, in order.
    pub(crate) fn free(self) -> impl Iterator<Item = (i128, i128)> {
        self.chain(self.free).map(|(slot, e)| (slot, e.generation))
    }

    fn chain(self, from: i128) -> impl Iterator<Item = (i128, Slot<'a>)> {
        let at = move |slot: i128| self.entry(slot).map(|e| (slot, e));
        std::iter::successors(at(from), move |(_, e)| at(e.next))
    }
}

impl<'a> Slot<'a> {
    pub(crate) fn generation(&self) -> i128 {
        self.generation
    }

    /// The slot of the entry after it in its chain.
    pub(crate) fn next(&self) -> i128 {
        self.next
    }

    /// The item, when the entry is live.
    pub(crate) fn item(&self) -> Option<&'a Value> {
        match self.option {
            Value::Data(d) => d.fields.first(),
            _ => None,
        }
    }
}

/// The record receiver `a[0]` is.
fn data(a: &[Value]) -> Eval<&Data> {
    match arg(a, 0)? {
        Value::Data(d) => Ok(d),
        _ => internal("a `Slots` member of a value that is no `Slots`"),
    }
}

fn table(a: &[Value]) -> Eval<Table<'_>> {
    match Table::of(data(a)?) {
        Some(t) => Ok(t),
        None => internal("a `Slots` member of a record that is no `Slots`"),
    }
}

/// The slot id `a[1]` names in receiver `a[0]`, and its entry; `None` for
/// a dead id.
fn live(a: &[Value]) -> Eval<Option<(i128, Slot<'_>)>> {
    let Value::Data(id) = arg(a, 1)? else {
        return internal("a `Slots` member with an id that is none");
    };
    let (Some(slot), Some(generation)) = (read(id.fields.first()), read(id.fields.get(1))) else {
        return internal("an `Id` with a part missing");
    };
    Ok(table(a)?.live(slot, generation).map(|e| (slot, e)))
}

// ---- writing ----

/// A `Slots` value, to change.
struct Chains<'a> {
    entries: &'a mut Vec<Value>,
    first: &'a mut Value,
    last: &'a mut Value,
    free: &'a mut Value,
    len: &'a mut Value,
}

/// The receiver `a[0]`, to change: copied first when it is shared.
fn chains(a: &mut [Value]) -> Eval<Chains<'_>> {
    let Value::Data(d) = receiver(a)? else {
        return internal("a `Slots` member of a value that is no `Slots`");
    };
    let [Value::List(entries), first, last, free, len] = d.write().fields.as_mut_slice() else {
        return internal("a `Slots` member of a record that is no `Slots`");
    };
    Ok(Chains {
        entries: owned(entries),
        first,
        last,
        free,
        len,
    })
}

/// The number at `v`.
fn number(v: &Value) -> Eval<i128> {
    match read(Some(v)) {
        Some(n) => Ok(n),
        None => internal("a `Slots` with a part that is no number"),
    }
}

impl Chains<'_> {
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
        internal("a slot of a `Slots` that has no entry")
    }

    /// Puts `option` in the entry of `slot`, and gives what was there.
    fn swap(&mut self, slot: i128, option: Value) -> Eval<Value> {
        Ok(std::mem::replace(self.part(slot, ITEM)?, option))
    }

    fn add_len(&mut self, by: i128) -> Eval<()> {
        *self.len = int(number(self.len)? + by);
        Ok(())
    }

    /// Stores `option`, an item, in the slot last freed, or else a new
    /// one, as the last of the order: its slot and generation.
    fn insert(&mut self, option: Value) -> Eval<(i128, i128)> {
        let last = number(self.last)?;
        let free = number(self.free)?;
        let (slot, generation) = if free == END {
            let slot = i128::try_from(self.entries.len()).unwrap_or(i128::MAX);
            let entry = vec![int(0), int(last), int(END), option];
            self.entries.push(Value::Tuple(Arc::new(entry)));
            (slot, 0)
        } else {
            *self.free = std::mem::replace(self.part(free, NEXT)?, int(END));
            *self.part(free, PREV)? = int(last);
            self.swap(free, option)?;
            (free, number(self.part(free, GENERATION)?)?)
        };
        if last == END {
            *self.first = int(slot);
        } else {
            *self.part(last, NEXT)? = int(slot);
        }
        *self.last = int(slot);
        self.add_len(1)?;
        Ok((slot, generation))
    }

    /// Takes the live entry of `slot`, its item moved out, off the order:
    /// its ids are dead, and it is the first to be used again, unless its
    /// generations have run out.
    fn unlink(&mut self, slot: i128) -> Eval<()> {
        let prev = number(self.part(slot, PREV)?)?;
        let next = number(self.part(slot, NEXT)?)?;
        if prev == END {
            *self.first = int(next);
        } else {
            *self.part(prev, NEXT)? = int(next);
        }
        if next == END {
            *self.last = int(prev);
        } else {
            *self.part(next, PREV)? = int(prev);
        }
        *self.part(slot, PREV)? = int(FREED);
        let generation = number(self.part(slot, GENERATION)?)?;
        if generation == LAST_GENERATION {
            *self.part(slot, NEXT)? = int(END);
        } else {
            *self.part(slot, GENERATION)? = int(generation + 1);
            *self.part(slot, NEXT)? = std::mem::replace(self.free, int(slot));
        }
        self.add_len(-1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::counted::tests::always_copying;

    const TABLE: TypeId = 0;
    const OPTION: TypeId = 1;

    fn some(n: i128) -> Value {
        Value::data(OPTION, Some(0), vec![int(n)])
    }

    fn none() -> Value {
        Value::data(OPTION, Some(1), Vec::new())
    }

    fn ok<T>(r: Eval<T>) -> T {
        r.ok().expect("a well-formed table")
    }

    fn insert(a: &mut [Value], n: i128) -> (i128, i128) {
        ok(ok(chains(a)).insert(some(n)))
    }

    fn lives(a: &[Value], slot: i128, generation: i128) -> bool {
        ok(table(a)).live(slot, generation).is_some()
    }

    /// A table of the items 0 to `n - 1`, each in the slot of its number.
    fn filled(n: i128) -> [Value; 1] {
        let ends = [END, END, END, 0].map(int);
        let fields = [Value::list(Vec::new())].into_iter().chain(ends).collect();
        let mut a = [Value::data(TABLE, None, fields)];
        for k in 0..n {
            assert_eq!(insert(&mut a, k), (k, 0));
        }
        a
    }

    fn take(a: &mut [Value], slot: i128) {
        let mut c = ok(chains(a));
        ok(c.swap(slot, none()));
        ok(c.unlink(slot));
    }

    /// The items in order, checked to be the same walked from the end.
    fn order(a: &[Value]) -> Vec<i128> {
        let t = ok(table(a));
        let items: Vec<i128> = t.items().map(|(.., v)| ok(number(v))).collect();
        let mut back = Vec::new();
        let mut at = ok(number(&ok(data(a)).fields[2]));
        while let Some(e) = t.entry(at) {
            back.extend(e.item().map(|v| ok(number(v))));
            at = e.prev;
        }
        back.reverse();
        assert_eq!(items, back);
        assert_eq!(usize::try_from(t.len()), Ok(items.len()));
        items
    }

    fn free(a: &[Value]) -> Vec<(i128, i128)> {
        ok(table(a)).free().collect()
    }

    #[test]
    fn an_entry_leaves_the_order_from_either_end_and_the_middle() {
        let mut a = filled(5);
        for (slot, left) in [
            (2, vec![0, 1, 3, 4]),
            (0, vec![1, 3, 4]),
            (4, vec![1, 3]),
            (1, vec![3]),
            (3, vec![]),
        ] {
            take(&mut a, slot);
            assert_eq!(order(&a), left);
        }
        // The last freed is the first used again, one generation on.
        assert_eq!(free(&a), [(3, 1), (1, 1), (4, 1), (0, 1), (2, 1)]);
        assert_eq!(insert(&mut a, 9), (3, 1));
        assert_eq!(order(&a), [9]);
    }

    #[test]
    fn a_slot_whose_generations_ran_out_is_not_used_again() {
        let mut a = filled(2);
        *ok(ok(chains(&mut a)).part(0, GENERATION)) = int(LAST_GENERATION);
        assert!(lives(&a, 0, LAST_GENERATION));
        take(&mut a, 0);
        assert!(!lives(&a, 0, LAST_GENERATION));
        assert_eq!(free(&a), []);
        assert_eq!(insert(&mut a, 7), (2, 0));
        assert_eq!(order(&a), [1, 7]);
    }

    #[test]
    fn a_change_to_a_copy_leaves_the_other_alone() {
        let check = || {
            let mut a = filled(3);
            let kept = a.clone();
            take(&mut a, 1);
            // The slot is free in one and taken in the other, at the
            // generation of the id `b` gives.
            let mut b = a.clone();
            assert_eq!(insert(&mut b, 8), (1, 1));
            assert_eq!((lives(&a, 1, 1), lives(&b, 1, 1)), (false, true));
            assert_eq!(order(&a), [0, 2]);
            assert_eq!(order(&b), [0, 2, 8]);
            assert_eq!(order(&kept), [0, 1, 2]);
        };
        check();
        always_copying(check);
    }
}
