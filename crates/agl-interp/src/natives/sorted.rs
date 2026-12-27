//! `std.collections`: `SortedMap` and `SortedSet` (DOC-SPEC 13, "Linked
//! structures"; design 961). Each is a record of the program that no
//! source can name a field of, whose one field is the tree: a
//! [`Value::TreeMap`] or a [`Value::TreeSet`]. The bodies are those of
//! `coll.rs`, over [`Ordered`].
//!
//! A member that changes the value searches before it takes it to change,
//! so a `cmp` that traps leaves it as it was (LNK-15), and a `remove` that
//! finds nothing copies nothing.

use super::coll::{
    by_key, itself, map_from, map_get, map_keys, map_pairs, map_put, map_values, owned, pair,
    set_from, set_items, update_item,
};
use super::order::search;
use super::{Entry, arg, list, receiver};
use crate::counted::Counted;
use crate::eval::{Eval, Interp, internal};
use crate::ordered::Ordered;
use crate::seq::{SeqNode, seq};
use crate::value::Value;
use agl_ir::Loc;

/// The two types' names in `Program::std_types`.
pub(crate) const SORTED_MAP: &str = "collections.SortedMap";
pub(crate) const SORTED_SET: &str = "collections.SortedSet";

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["SortedMap"], "empty", |i, _, _, _| {
        new_map(i, Ordered::default())
    }),
    Entry(&["SortedSet"], "empty", |i, _, _, _| {
        new_set(i, Ordered::default())
    }),
    Entry(&["SortedMap", "SortedSet"], "len", |_, _, a, _| {
        Ok(Value::int(len(a)?))
    }),
    Entry(&["SortedMap", "SortedSet"], "is_empty", |_, _, a, _| {
        Ok(Value::Bool(len(a)? == 0))
    }),
    Entry(&["SortedMap", "SortedSet"], "first", |i, _, a, _| {
        nth(i, a, 0)
    }),
    Entry(&["SortedMap", "SortedSet"], "last", |i, _, a, _| {
        nth(i, a, len(a)?.saturating_sub(1))
    }),
    Entry(&["SortedMap", "SortedSet"], "seq", |_, _, a, _| {
        Ok(seq(SeqNode::Items(tree(a)?.clone())))
    }),
    Entry(&["SortedMap"], "keys", |_, _, a, _| {
        Ok(map_keys(map(a)?.iter()))
    }),
    Entry(&["SortedMap"], "values", |_, _, a, _| {
        Ok(map_values(map(a)?.iter()))
    }),
    Entry(&["SortedMap"], "entries", |_, _, a, _| {
        Ok(map_pairs(map(a)?.iter()))
    }),
    Entry(&["SortedSet"], "to_list", |_, _, a, _| {
        Ok(set_items(set(a)?.iter()))
    }),
];

/// The members that order their keys or items (see `coll::ORDERED`).
/// `between` compares nothing itself: it keeps the order for the first
/// pull of a walk.
pub(super) const ORDERED: &[Entry] = &[
    Entry(&["SortedMap"], "from", |i, _, a, loc| {
        let es = map_from(i, list(a, 0)?, loc)?;
        new_map(i, es)
    }),
    Entry(&["SortedSet"], "from", |i, _, a, loc| {
        let xs = set_from(i, list(a, 0)?.to_vec(), loc)?;
        new_set(i, xs)
    }),
    Entry(&["SortedMap"], "get", |i, _, a, loc| {
        map_get(i, map(a)?, arg(a, 1)?, loc)
    }),
    Entry(&["SortedMap"], "has", |i, _, a, loc| {
        let found = search(i, map(a)?, by_key, arg(a, 1)?, loc)?;
        Ok(Value::Bool(found.is_ok()))
    }),
    Entry(&["SortedSet"], "has", |i, _, a, loc| {
        let found = search(i, set(a)?, itself, arg(a, 1)?, loc)?;
        Ok(Value::Bool(found.is_ok()))
    }),
    Entry(&["SortedMap"], "insert", |i, _, a, loc| {
        let (k, v) = (arg(a, 1)?.clone(), arg(a, 2)?.clone());
        let found = search(i, map(a)?, by_key, &k, loc)?;
        map_put(map_mut(a)?, found, k, v);
        Ok(Value::Unit)
    }),
    Entry(&["SortedMap"], "update", |i, _, a, loc| {
        let (k, body) = (arg(a, 1)?.clone(), arg(a, 2)?.clone());
        let value = match search(i, map(a)?, by_key, &k, loc)? {
            Ok(at) => map_mut(a)?.get_mut(at).map(|e| &mut e.1),
            Err(_) => None,
        };
        update_item(i, value, &body, loc)
    }),
    Entry(&["SortedSet"], "insert", |i, _, a, loc| {
        let x = arg(a, 1)?.clone();
        if let Err(at) = search(i, set(a)?, itself, &x, loc)? {
            set_mut(a)?.insert_at(at, x);
        }
        Ok(Value::Unit)
    }),
    Entry(&["SortedMap"], "remove", |i, _, a, loc| {
        let v = match search(i, map(a)?, by_key, arg(a, 1)?, loc)? {
            Ok(at) => map_mut(a)?.remove_at(at).map(|e| e.1),
            Err(_) => None,
        };
        Ok(i.option(v))
    }),
    Entry(&["SortedSet"], "remove", |i, _, a, loc| {
        if let Ok(at) = search(i, set(a)?, itself, arg(a, 1)?, loc)? {
            set_mut(a)?.remove_at(at);
        }
        Ok(Value::Unit)
    }),
    Entry(&["SortedMap", "SortedSet"], "between", |i, _, a, _| {
        let Some(ord) = i.ord else {
            return internal("a `between` with no order");
        };
        Ok(seq(SeqNode::Between {
            tree: tree(a)?.clone(),
            low: arg(a, 1)?.clone(),
            high: arg(a, 2)?.clone(),
            ord,
        }))
    }),
];

/// The ranks `between` walks in `tree`, by the running order: from the
/// first entry not less than `low` to the first not less than `high`, and
/// none when `high` comes first (LNK-30). `low` is searched for first
/// (LNK-31).
pub(crate) fn ranks(
    i: &mut Interp<'_>,
    tree: &Value,
    low: &Value,
    high: &Value,
    loc: Loc,
) -> Eval<(usize, usize)> {
    let mut rank = |k: &Value| {
        // No two keys are equal, so an equal one is the first not less.
        let (Ok(at) | Err(at)) = match tree {
            Value::TreeMap(es) => search(i, es, by_key, k, loc)?,
            Value::TreeSet(xs) => search(i, xs, itself, k, loc)?,
            _ => return internal("a `between` of a value that is no tree"),
        };
        Ok(at)
    };
    let from = rank(low)?;
    let to = rank(high)?;
    Ok((from, to.max(from)))
}

fn new_map(i: &Interp<'_>, es: Ordered<(Value, Value)>) -> Eval<Value> {
    built(i, SORTED_MAP, Value::TreeMap(Counted::new(es)))
}

fn new_set(i: &Interp<'_>, xs: Ordered<Value>) -> Eval<Value> {
    built(i, SORTED_SET, Value::TreeSet(Counted::new(xs)))
}

/// The value of type `name` that holds `tree`.
fn built(i: &Interp<'_>, name: &str, tree: Value) -> Eval<Value> {
    let Some(ty) = i.prog().std_type(name) else {
        return internal("a program without the sorted types of `collections`");
    };
    Ok(Value::built(ty, i.made_targs(), None, vec![tree]))
}

fn wrong<T>() -> Eval<T> {
    internal("a sorted type's member of a value that is none")
}

/// The tree of the receiver `a[0]`, to read.
fn tree(a: &[Value]) -> Eval<&Value> {
    match arg(a, 0)? {
        Value::Data(d) => d.fields.first().map_or_else(wrong, Ok),
        _ => wrong(),
    }
}

fn map(a: &[Value]) -> Eval<&Ordered<(Value, Value)>> {
    match tree(a)? {
        Value::TreeMap(es) => Ok(es),
        _ => wrong(),
    }
}

fn set(a: &[Value]) -> Eval<&Ordered<Value>> {
    match tree(a)? {
        Value::TreeSet(xs) => Ok(xs),
        _ => wrong(),
    }
}

/// The entries of the `SortedMap` receiver, to change: copied first when
/// shared.
fn map_mut(a: &mut [Value]) -> Eval<&mut Ordered<(Value, Value)>> {
    if let Value::Data(d) = receiver(a)?
        && let Some(Value::TreeMap(es)) = d.write().fields.first_mut()
    {
        return Ok(owned(es));
    }
    wrong()
}

/// The items of the `SortedSet` receiver, to change: copied first when
/// shared.
fn set_mut(a: &mut [Value]) -> Eval<&mut Ordered<Value>> {
    if let Value::Data(d) = receiver(a)?
        && let Some(Value::TreeSet(xs)) = d.write().fields.first_mut()
    {
        return Ok(owned(xs));
    }
    wrong()
}

fn len(a: &[Value]) -> Eval<usize> {
    match tree(a)? {
        Value::TreeMap(es) => Ok(es.len()),
        Value::TreeSet(xs) => Ok(xs.len()),
        _ => wrong(),
    }
}

/// The entry or item of rank `at`, as an `Option`.
fn nth(i: &Interp<'_>, a: &[Value], at: usize) -> Eval<Value> {
    let x = match tree(a)? {
        Value::TreeMap(es) => es.get(at).map(|(k, v)| pair(k.clone(), v.clone())),
        Value::TreeSet(xs) => xs.get(at).cloned(),
        _ => return wrong(),
    };
    Ok(i.option(x))
}
