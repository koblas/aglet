//! `List`, `Map` and `Set` members and `std.list` (DOC-SPEC 13,
//! "Collections"). A `mut self` member changes `args[0]` through
//! [`owned`]: in place when the caller's value has one owner.

use super::order::{dedup, search, sort};
use super::{Entry, arg, bound, index, list, receiver, size};
use crate::counted::{Counted, Stored};
use crate::eval::{Eval, Interp, internal};
use crate::ordered::Ordered;
use crate::table::HashTable;
use crate::value::{Value, equal};
use agl_ir::Loc;
use std::sync::Arc;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["List", "Map", "Set"], "len", |_, _, a, _| {
        Ok(Value::int(match arg(a, 0)? {
            Value::List(xs) => xs.len(),
            Value::Set(xs) => xs.len(),
            Value::Map(es) => es.len(),
            _ => return internal("`len` of a value that is no collection"),
        }))
    }),
    Entry(&["List", "Map", "Set"], "is_empty", |_, _, a, _| {
        Ok(Value::Bool(match arg(a, 0)? {
            Value::List(xs) => xs.is_empty(),
            Value::Set(xs) => xs.is_empty(),
            Value::Map(es) => es.is_empty(),
            _ => return internal("`is_empty` of a value that is no collection"),
        }))
    }),
    Entry(&["List"], "get", |i, _, a, _| {
        let xs = list(a, 0)?;
        let x = index(a, 1)?.and_then(|n| xs.get(n).cloned());
        Ok(i.option(x))
    }),
    Entry(&["List"], "first", |i, _, a, _| {
        Ok(i.option(list(a, 0)?.first().cloned()))
    }),
    Entry(&["List"], "last", |i, _, a, _| {
        Ok(i.option(list(a, 0)?.last().cloned()))
    }),
    Entry(&["List"], "push", |_, _, a, _| {
        let item = arg(a, 1)?.clone();
        items_mut(a)?.push(item);
        Ok(Value::Unit)
    }),
    Entry(&["List"], "pop", |i, _, a, _| {
        let v = items_mut(a)?.pop();
        Ok(i.option(v))
    }),
    Entry(&["List"], "replace", list_replace),
    Entry(&["List"], "update", list_update),
    Entry(&["List"], "update_all", list_update_all),
    Entry(&["List"], "remove", list_remove),
    Entry(&["List"], "append", |i, _, a, loc| {
        let more = list(a, 1)?.clone();
        // The new buffer may hold the receiver's items too: a shared
        // receiver is copied before it grows.
        let len = list(a, 0)?.len().saturating_add(more.len());
        i.reserve(len, std::mem::size_of::<Value>(), loc)?;
        items_mut(a)?.extend(more.iter().cloned());
        Ok(Value::Unit)
    }),
    Entry(&["List"], "slice", |_, _, a, _| {
        let (from, to) = (bound(a, 1)?, bound(a, 2)?);
        let xs = list(a, 0)?;
        let from = from.min(xs.len());
        let to = to.clamp(from, xs.len());
        Ok(Value::list(xs.get(from..to).unwrap_or_default().to_vec()))
    }),
    Entry(&["List"], "contains", |i, _, a, _| {
        let item = arg(a, 1)?;
        let found = list(a, 0)?.iter().any(|x| equal(x, item, i.linked));
        Ok(Value::Bool(found))
    }),
    Entry(&["List"], "map", map),
    // Sequential: the functions it takes are pure, so the order of the
    // calls cannot be observed.
    Entry(&["List"], "par_map", map),
    Entry(&["List"], "filter", |i, _, a, loc| {
        let (xs, f) = (list(a, 0)?.clone(), arg(a, 1)?.clone());
        let mut out = Vec::new();
        for x in xs.iter() {
            if truth(i.call_value(&f, vec![x.clone()], loc)?)? {
                out.push(x.clone());
            }
        }
        Ok(Value::list(out))
    }),
    Entry(&["List"], "fold", |i, _, a, loc| {
        let (xs, mut acc, f) = (list(a, 0)?.clone(), arg(a, 1)?.clone(), arg(a, 2)?.clone());
        for x in xs.iter() {
            acc = i.call_value(&f, vec![acc, x.clone()], loc)?;
        }
        Ok(acc)
    }),
    Entry(&["List"], "any", |i, _, a, loc| {
        let (xs, f) = (list(a, 0)?.clone(), arg(a, 1)?.clone());
        for x in xs.iter() {
            if truth(i.call_value(&f, vec![x.clone()], loc)?)? {
                return Ok(Value::Bool(true));
            }
        }
        Ok(Value::Bool(false))
    }),
    Entry(&["List"], "all", |i, _, a, loc| {
        let (xs, f) = (list(a, 0)?.clone(), arg(a, 1)?.clone());
        for x in xs.iter() {
            if !truth(i.call_value(&f, vec![x.clone()], loc)?)? {
                return Ok(Value::Bool(false));
            }
        }
        Ok(Value::Bool(true))
    }),
    Entry(&["List"], "find", |i, _, a, loc| {
        let (xs, f) = (list(a, 0)?.clone(), arg(a, 1)?.clone());
        for x in xs.iter() {
            if truth(i.call_value(&f, vec![x.clone()], loc)?)? {
                return Ok(i.option(Some(x.clone())));
            }
        }
        Ok(i.option(None))
    }),
    Entry(&["List"], "reverse", |_, _, a, _| {
        Ok(Value::list(list(a, 0)?.iter().rev().cloned().collect()))
    }),
    Entry(&["List"], "enumerate", |_, _, a, _| {
        let xs = list(a, 0)?;
        Ok(Value::list(
            xs.iter()
                .enumerate()
                .map(|(n, x)| pair(Value::int(n), x.clone()))
                .collect(),
        ))
    }),
    Entry(&["List"], "zip", |_, _, a, _| {
        let (xs, ys) = (list(a, 0)?, list(a, 1)?);
        Ok(Value::list(
            xs.iter()
                .zip(ys.iter())
                .map(|(x, y)| pair(x.clone(), y.clone()))
                .collect(),
        ))
    }),
    Entry(&["Map"], "keys", |_, _, a, _| {
        Ok(map_keys(entries(a)?.iter()))
    }),
    Entry(&["Map"], "values", |_, _, a, _| {
        Ok(map_values(entries(a)?.iter()))
    }),
    Entry(&["Map"], "entries", |_, _, a, _| {
        Ok(map_pairs(entries(a)?.iter()))
    }),
    Entry(&["Set"], "to_list", |_, _, a, _| {
        Ok(set_items(set(a, 0)?.iter()))
    }),
    Entry(&["list"], "repeat", |i, _, a, loc| {
        let n = size(i, a, 1, std::mem::size_of::<Value>(), loc)?;
        let item = arg(a, 0)?;
        Ok(Value::list(std::iter::repeat_n(item.clone(), n).collect()))
    }),
    Entry(&["list"], "concat", |i, _, a, loc| {
        let mut out = Vec::new();
        for xs in list(a, 0)?.iter() {
            match xs {
                Value::List(xs) => {
                    i.reserve(
                        out.len().saturating_add(xs.len()),
                        std::mem::size_of::<Value>(),
                        loc,
                    )?;
                    out.extend(xs.iter().cloned());
                }
                _ => return internal("a `List<List<T>>` holding a value that is no List"),
            }
        }
        Ok(Value::list(out))
    }),
    Entry(&["list"], "unzip", |_, _, a, _| {
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        for p in list(a, 0)?.iter() {
            let (x, y) = unpair(p)?;
            xs.push(x);
            ys.push(y);
        }
        Ok(pair(Value::list(xs), Value::list(ys)))
    }),
    Entry(&["Map"], "from", |i, _, a, _| {
        let es = list(a, 0)?.iter().map(unpair).collect::<Eval<Vec<_>>>()?;
        Ok(Value::Map(Counted::new(i.keys().table(es))))
    }),
    Entry(&["Map"], "get", |i, _, a, _| {
        let e = entries(a)?.get(arg(a, 1)?, i.linked);
        Ok(i.option(e.map(|e| e.1.clone())))
    }),
    Entry(&["Map"], "has", |i, _, a, _| {
        let e = entries(a)?.get(arg(a, 1)?, i.linked);
        Ok(Value::Bool(e.is_some()))
    }),
    Entry(&["Map"], "insert", |i, _, a, _| {
        let e = (arg(a, 1)?.clone(), arg(a, 2)?.clone());
        i.keys().insert(map_mut(a)?, e);
        Ok(Value::Unit)
    }),
    Entry(&["Map"], "update", map_update),
    Entry(&["Map"], "update_all", map_update_all),
    Entry(&["Map"], "remove", |i, _, a, _| {
        let k = arg(a, 1)?.clone();
        let e = i.keys().remove(map_mut(a)?, &k);
        Ok(i.option(e.map(|e| e.1)))
    }),
    Entry(&["Map"], "pop", |i, _, a, _| {
        let e = i.keys().pop(map_mut(a)?);
        Ok(i.option(e.map(|(k, v)| pair(k, v))))
    }),
    Entry(&["Set"], "from", |i, _, a, _| {
        let xs = i.keys().table(list(a, 0)?.iter().cloned());
        Ok(Value::Set(Counted::new(xs)))
    }),
    Entry(&["Set"], "has", |i, _, a, _| {
        let x = set(a, 0)?.get(arg(a, 1)?, i.linked);
        Ok(Value::Bool(x.is_some()))
    }),
    Entry(&["Set"], "insert", |i, _, a, _| {
        let x = arg(a, 1)?.clone();
        i.keys().insert(set_mut(a)?, x);
        Ok(Value::Unit)
    }),
    Entry(&["Set"], "remove", |i, _, a, _| {
        let x = arg(a, 1)?.clone();
        i.keys().remove(set_mut(a)?, &x);
        Ok(Value::Unit)
    }),
    Entry(&["Set"], "pop", |i, _, a, _| {
        let x = i.keys().pop(set_mut(a)?);
        Ok(i.option(x))
    }),
    // The receiver, then each item of the other it lacks: with none to add
    // it is the receiver itself.
    Entry(&["Set"], "union", |i, _, a, _| {
        let mut out = set(a, 0)?.clone();
        for x in set(a, 1)?.iter() {
            i.keys().insert(&mut out, x.clone());
        }
        Ok(Value::Set(out))
    }),
    Entry(&["Set"], "intersect", |i, _, a, _| set_filter(i, a, true)),
    Entry(&["Set"], "minus", |i, _, a, _| set_filter(i, a, false)),
];

/// The members that order their items or keys through `Interp::order`:
/// lowering gives each call its order, from `ORDERS` in agl-check
/// (decision DI-F1). A native that orders belongs here, not in
/// [`ENTRIES`].
pub(super) const ORDERED: &[Entry] = &[
    Entry(&["List"], "sort", |i, _, a, loc| {
        let xs = list(a, 0)?.to_vec();
        // Stable (DOC-SPEC 13).
        Ok(Value::list(sort(i, xs, itself, loc)?))
    }),
    Entry(&["List"], "sort_by", sort_by),
];

fn truth(v: Value) -> Eval<bool> {
    match v {
        Value::Bool(b) => Ok(b),
        _ => internal("a predicate that returned no Bool"),
    }
}

pub(super) fn pair(a: Value, b: Value) -> Value {
    Value::Tuple(Arc::new(vec![a, b]))
}

fn unpair(p: &Value) -> Eval<(Value, Value)> {
    match p {
        Value::Tuple(xs) => match (xs.first(), xs.get(1)) {
            (Some(a), Some(b)) => Ok((a.clone(), b.clone())),
            _ => internal("a pair with fewer than two items"),
        },
        _ => internal("a pair that is no tuple"),
    }
}

/// The items of the `List` receiver, to change.
fn items_mut(a: &mut [Value]) -> Eval<&mut Vec<Value>> {
    match receiver(a)? {
        Value::List(xs) => Ok(owned(xs)),
        _ => internal("a `List` member of a value that is no List"),
    }
}

/// The entries of the `Map` receiver, for [`crate::table::Keys`] to change.
fn map_mut(a: &mut [Value]) -> Eval<&mut Counted<HashTable<(Value, Value)>>> {
    match receiver(a)? {
        Value::Map(es) => Ok(es),
        _ => internal("a `Map` member of a value that is no Map"),
    }
}

/// The items of the `Set` receiver, as [`map_mut`].
fn set_mut(a: &mut [Value]) -> Eval<&mut Counted<HashTable<Value>>> {
    match receiver(a)? {
        Value::Set(xs) => Ok(xs),
        _ => internal("a `Set` member of a value that is no Set"),
    }
}

/// The receiver's buffer, to change: in place when the caller's value is
/// its only owner, else a copy, which the work probe counts.
pub(super) fn owned<T: Stored>(buf: &mut Counted<T>) -> &mut T {
    if !buf.sole() {
        crate::probe::copied();
    }
    buf.write()
}

/// The old item, or `None` and no change when the index is negative or
/// past the end (SR-13, D-52).
fn list_replace(i: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let len = list(a, 0)?.len();
    let Some(n) = index(a, 1)?.filter(|&n| n < len) else {
        return Ok(i.option(None));
    };
    let item = arg(a, 2)?.clone();
    let old = items_mut(a)?
        .get_mut(n)
        .map(|slot| std::mem::replace(slot, item));
    Ok(i.option(old))
}

/// `List.update` (design 999): the body's result, or `None` and no change
/// when the index is negative or past the end.
fn list_update(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let len = list(a, 0)?.len();
    let Some(n) = index(a, 1)?.filter(|&n| n < len) else {
        return Ok(i.option(None));
    };
    let body = arg(a, 2)?.clone();
    let item = items_mut(a)?.get_mut(n);
    update_item(i, item, &body, loc)
}

/// `Map.update`, as [`list_update`], of the value of a key.
fn map_update(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let (k, body) = (arg(a, 1)?.clone(), arg(a, 2)?.clone());
    let value = i.keys().change(map_mut(a)?, &k);
    let value = value.and_then(|(t, at)| t.at_mut(at)).map(|e| &mut e.1);
    update_item(i, value, &body, loc)
}

/// `List.update_all` (design 1019): `body` run on each item, first to last,
/// up to one that it stops on. An empty list is not copied.
fn list_update_all(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    if list(a, 0)?.is_empty() {
        return Ok(Value::Unit);
    }
    let body = arg(a, 1)?.clone();
    for item in items_mut(a)? {
        change_item(i, Vec::new(), item, &body, loc)?;
    }
    Ok(Value::Unit)
}

/// `Map.update_all`, as [`list_update_all`], of each value in walk order,
/// its key given to `body` first.
fn map_update_all(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let body = arg(a, 1)?.clone();
    let keys = i.keys();
    let Some(t) = keys.change_all(map_mut(a)?) else {
        return Ok(Value::Unit);
    };
    for (k, v) in t.iter_mut() {
        change_item(i, vec![k.clone()], v, &body, loc)?;
    }
    Ok(Value::Unit)
}

/// Runs `body`, whose last parameter alone is `mut`, on `args` and `item`:
/// its result. The item is out of its collection while the body runs, which
/// cannot see that, and goes back however the body ends, as the value of a
/// `Locked` cell does.
fn change_item(
    i: &mut Interp<'_>,
    mut args: Vec<Value>,
    item: &mut Value,
    body: &Value,
    loc: Loc,
) -> Eval<Value> {
    args.push(std::mem::take(item));
    let (out, last) = i.call_mut(body, args, loc);
    *item = last;
    out
}

/// Runs `body`, whose one parameter is `mut`, on `item`: `Some` of its
/// result, or `None` with no item.
pub(super) fn update_item(
    i: &mut Interp<'_>,
    item: Option<&mut Value>,
    body: &Value,
    loc: Loc,
) -> Eval<Value> {
    let Some(item) = item else {
        return Ok(i.option(None));
    };
    let out = change_item(i, Vec::new(), item, body, loc)?;
    Ok(i.option(Some(out)))
}

/// The item in `option`, the `Some` a collection stores it in, to change.
pub(super) fn some_mut(option: &mut Value) -> Eval<&mut Value> {
    if let Value::Data(d) = option
        && let Some(item) = d.write().fields.first_mut()
    {
        return Ok(item);
    }
    internal("an item of a collection that is no `Some`")
}

/// The removed item, or `None` and no change when the index is negative
/// or past the end (SR-13, D-52).
fn list_remove(i: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let len = list(a, 0)?.len();
    let Some(n) = index(a, 1)?.filter(|&n| n < len) else {
        return Ok(i.option(None));
    };
    let old = items_mut(a)?.remove(n);
    Ok(i.option(Some(old)))
}

fn map(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let (xs, f) = (list(a, 0)?.clone(), arg(a, 1)?.clone());
    let mut out = Vec::with_capacity(xs.len());
    for x in xs.iter() {
        out.push(i.call_value(&f, vec![x.clone()], loc)?);
    }
    Ok(Value::list(out))
}

/// Stable, by the keys `key` gives, each computed once, in order.
fn sort_by(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let (xs, f) = (list(a, 0)?.clone(), arg(a, 1)?.clone());
    let mut keyed = Vec::with_capacity(xs.len());
    for x in xs.iter() {
        keyed.push((i.call_value(&f, vec![x.clone()], loc)?, x.clone()));
    }
    let keyed = sort(i, keyed, by_key, loc)?;
    Ok(Value::list(keyed.into_iter().map(|(_, x)| x).collect()))
}

fn entries(a: &[Value]) -> Eval<&HashTable<(Value, Value)>> {
    match arg(a, 0)? {
        Value::Map(es) => Ok(es),
        _ => internal("a `Map` member of a value that is no Map"),
    }
}

fn set(a: &[Value], i: usize) -> Eval<&Counted<HashTable<Value>>> {
    match arg(a, i)? {
        Value::Set(xs) => Ok(xs),
        _ => internal("a `Set` member of a value that is no Set"),
    }
}

pub(super) fn by_key(e: &(Value, Value)) -> &Value {
    &e.0
}

pub(super) fn itself(v: &Value) -> &Value {
    v
}

// ---- bodies `natives/sorted.rs` shares: over the tree, not the type ----

/// The entries of the list of pairs `ps`: of equal keys the first stays
/// and a later pair's value wins (DOC-SPEC 13, SR-13).
pub(super) fn map_from(
    i: &mut Interp<'_>,
    ps: &[Value],
    loc: Loc,
) -> Eval<Ordered<(Value, Value)>> {
    let es = ps.iter().map(unpair).collect::<Eval<Vec<_>>>()?;
    let es = sort(i, es, by_key, loc)?;
    let es = dedup(i, es, by_key, |kept, e| kept.1 = e.1, loc)?;
    Ok(Ordered::from_sorted(es))
}

/// The items `xs`: of equal ones the first stays (SR-13).
pub(super) fn set_from(i: &mut Interp<'_>, xs: Vec<Value>, loc: Loc) -> Eval<Ordered<Value>> {
    let xs = sort(i, xs, itself, loc)?;
    Ok(Ordered::from_sorted(dedup(i, xs, itself, |_, _| (), loc)?))
}

/// The value of key `k`, as an `Option`.
pub(super) fn map_get(
    i: &mut Interp<'_>,
    es: &Ordered<(Value, Value)>,
    k: &Value,
    loc: Loc,
) -> Eval<Value> {
    let at = search(i, es, by_key, k, loc)?.ok();
    Ok(i.option(at.and_then(|at| es.get(at)).map(|e| e.1.clone())))
}

/// Puts `v` at key `k`, which a search `found` in `es` or found the place
/// of: of an equal key the stored one stays (DOC-SPEC 13). The search is
/// the caller's, made before it takes the entries to change (LNK-15).
pub(super) fn map_put(
    es: &mut Ordered<(Value, Value)>,
    found: Result<usize, usize>,
    k: Value,
    v: Value,
) {
    match found {
        Ok(at) => {
            if let Some(e) = es.get_mut(at) {
                e.1 = v;
            }
        }
        Err(at) => es.insert_at(at, (k, v)),
    }
}

pub(super) fn map_keys<'a>(es: impl Iterator<Item = &'a (Value, Value)>) -> Value {
    Value::list(es.map(|e| e.0.clone()).collect())
}

pub(super) fn map_values<'a>(es: impl Iterator<Item = &'a (Value, Value)>) -> Value {
    Value::list(es.map(|e| e.1.clone()).collect())
}

pub(super) fn map_pairs<'a>(es: impl Iterator<Item = &'a (Value, Value)>) -> Value {
    Value::list(es.map(|(k, v)| pair(k.clone(), v.clone())).collect())
}

pub(super) fn set_items<'a>(xs: impl Iterator<Item = &'a Value>) -> Value {
    Value::list(xs.cloned().collect())
}

/// The items of the receiver that are (`keep`) or are not in the other.
fn set_filter(i: &Interp<'_>, a: &[Value], keep: bool) -> Eval<Value> {
    let (xs, ys) = (set(a, 0)?, set(a, 1)?);
    let kept = xs.iter().filter(|x| ys.get(x, i.linked).is_some() == keep);
    Ok(Value::Set(Counted::new(i.keys().table(kept.cloned()))))
}
