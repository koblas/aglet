//! The pure std as natives (DOC-SPEC 13; design note 031). Each native is
//! keyed by the owner and name of its signature line in the checker's std
//! text (`crates/agl-check/std/*.agli`), so the checker and the
//! interpreter read one listing: `crates/agl/tests/std_natives.rs` checks
//! the two agree.
//!
//! A native gets the receiver (if any) and the arguments in order, and
//! may change `args[0]` when the member takes `mut self`: the caller
//! writes it back. Nothing here panics on a program.

mod chars;
mod coll;
pub(crate) mod collections;
mod fs;
mod http_real;
mod json;
pub(crate) mod lru;
pub(crate) mod net;
mod num;
mod opt;
mod order;
pub(crate) mod queues;
mod rand;
mod seq;
pub(crate) mod sorted;
pub(crate) mod stream;
mod sys;
mod task;
mod text;
pub(crate) mod time;

pub(crate) use net::{Served, served};
pub(crate) use task::{Pump, pump};

use crate::counted::Counted;
use crate::eval::{Eval, Interp, fail, internal};
use crate::value::{Cap, Text, Value};
use agl_ir::{FloatTy, IntTy, Loc};
use std::sync::Arc;

/// A native: the interpreter, the owner it was called through (`Int8` for
/// `Int8.of`), the arguments, and the call's place.
pub(crate) type Native = fn(&mut Interp<'_>, &str, &mut [Value], Loc) -> Eval<Value>;

/// One row of the table: the owners that share the native, its name.
pub(crate) struct Entry(
    pub(crate) &'static [&'static str],
    pub(crate) &'static str,
    pub(crate) Native,
);

/// Every integer type, each with the members DOC-SPEC 4 gives "every
/// integer type T".
pub(crate) const INTS: &[&str] = &[
    "Int", "Int8", "Int16", "Int32", "UInt8", "UInt16", "UInt32", "UInt64",
];

/// The natives that order through `Interp::order`; being here is the
/// tag [`ordering_members`] reads.
const ORDERED: &[&[Entry]] = &[
    coll::ORDERED,
    queues::ORDERED,
    seq::ORDERED,
    sorted::ORDERED,
];

const TABLES: &[&[Entry]] = &[
    num::ENTRIES,
    text::ENTRIES,
    chars::ENTRIES,
    coll::ENTRIES,
    coll::ORDERED,
    collections::ENTRIES,
    queues::ENTRIES,
    queues::ORDERED,
    lru::ENTRIES,
    opt::ENTRIES,
    seq::ENTRIES,
    seq::ORDERED,
    sorted::ENTRIES,
    sorted::ORDERED,
    time::ENTRIES,
    fs::ENTRIES,
    sys::ENTRIES,
    json::ENTRIES,
    net::ENTRIES,
    rand::ENTRIES,
    stream::ENTRIES,
    task::ENTRIES,
];

/// The native for member `name` of `owner`, when one is built.
pub(crate) fn lookup(owner: &str, name: &str) -> Option<Native> {
    TABLES
        .iter()
        .flat_map(|t| t.iter())
        .find(|e| e.1 == name && e.0.contains(&owner))
        .map(|e| e.2)
}

/// Every `(owner, name)` the natives serve.
pub fn members() -> Vec<(&'static str, &'static str)> {
    TABLES
        .iter()
        .flat_map(|t| t.iter())
        .flat_map(|e| e.0.iter().map(|o| (*o, e.1)))
        .collect()
}

/// Every `(owner, name)` whose native orders its items or keys through
/// `Interp::order`, directly or through `order`'s `sort`, `search` and
/// `dedup` (decision DI-F1).
pub fn ordering_members() -> Vec<(&'static str, &'static str)> {
    ORDERED
        .iter()
        .flat_map(|t| t.iter())
        .flat_map(|e| e.0.iter().map(|o| (*o, e.1)))
        .collect()
}

// ---- arguments ----

pub(super) fn wrong<T>() -> Eval<T> {
    internal("a std call with an argument of the wrong type")
}

/// An argument of refinement `ty` that is out of its range. E0700 proves
/// every typed value in range; this stands for one that reached the native
/// untyped, through a std constructor's field (decision IV-13, #149).
pub(super) fn unchecked<T>(ty: &'static str, n: i128, loc: Loc) -> Eval<T> {
    let (low, high) = match ty {
        "Positive" => (1, None),
        "Byte" => (0, Some(255)),
        "net.Port" => (0, Some(65_535)),
        "http.Status" => (100, Some(599)),
        _ => (0, None),
    };
    let check = agl_ir::Refine::Int {
        low: Some(low),
        high,
    };
    fail(
        crate::eval::unproved(ty, check, &Value::Int(n, IntTy::Int)),
        loc,
    )
}

pub(crate) fn arg(args: &[Value], i: usize) -> Eval<&Value> {
    match args.get(i) {
        Some(v) => Ok(v),
        None => internal("a std call with too few arguments"),
    }
}

pub(crate) fn int_arg(args: &[Value], i: usize) -> Eval<(i128, IntTy)> {
    match arg(args, i)? {
        Value::Int(n, ty) => Ok((*n, *ty)),
        _ => wrong(),
    }
}

pub(crate) fn float(args: &[Value], i: usize) -> Eval<(f64, FloatTy)> {
    match arg(args, i)? {
        Value::Float(f, ty) => Ok((*f, *ty)),
        _ => wrong(),
    }
}

pub(crate) fn text(args: &[Value], i: usize) -> Eval<&Text> {
    match arg(args, i)? {
        Value::Str(t) => Ok(t),
        _ => wrong(),
    }
}

pub(crate) fn bytes(args: &[Value], i: usize) -> Eval<&Text> {
    match arg(args, i)? {
        Value::Bytes(t) => Ok(t),
        _ => wrong(),
    }
}

pub(crate) fn list(args: &[Value], i: usize) -> Eval<&Counted<Vec<Value>>> {
    match arg(args, i)? {
        Value::List(xs) => Ok(xs),
        _ => wrong(),
    }
}

/// A `Natural` argument; one below zero ends the test (decision RC-1).
pub(crate) fn natural(args: &[Value], i: usize, loc: Loc) -> Eval<usize> {
    let (n, _) = int_arg(args, i)?;
    if n < 0 {
        return unchecked("Natural", n, loc);
    }
    Ok(usize::try_from(n).unwrap_or(usize::MAX))
}

/// An `Int` index argument (D-52): `None` when negative or past what a
/// `usize` holds, so the native answers `None` as for any index past the end.
pub(crate) fn index(args: &[Value], i: usize) -> Eval<Option<usize>> {
    let (n, _) = int_arg(args, i)?;
    Ok(usize::try_from(n).ok())
}

/// An `Int` slice bound (D-52): a negative one is the start, one past what
/// a `usize` holds is `usize::MAX`; the native then clamps it to the end.
pub(crate) fn bound(args: &[Value], i: usize) -> Eval<usize> {
    let (n, _) = int_arg(args, i)?;
    Ok(usize::try_from(n.max(0)).unwrap_or(usize::MAX))
}

/// A `Natural` count of items of `item` bytes each that a native is about
/// to allocate: `OutOfMemory` when they would pass the heap limit.
pub(crate) fn size(
    i: &Interp<'_>,
    args: &[Value],
    at: usize,
    item: usize,
    loc: Loc,
) -> Eval<usize> {
    let n = natural(args, at, loc)?;
    i.reserve(n, item, loc)?;
    Ok(n)
}

/// The receiver a `mut self` native changes.
pub(crate) fn receiver(args: &mut [Value]) -> Eval<&mut Value> {
    match args.first_mut() {
        Some(v) => Ok(v),
        None => internal("a std call with no receiver"),
    }
}

/// The capability argument `i`.
pub(crate) fn cap(args: &[Value], i: usize) -> Eval<&Cap> {
    match arg(args, i)? {
        Value::Cap(c) => Ok(c),
        _ => wrong(),
    }
}

/// The scope of the capability argument `i`.
pub(crate) fn scope(args: &[Value], i: usize) -> Eval<u32> {
    cap(args, i).map(|c| c.scope)
}

/// `only` of a `Net` or a `Proc` (DOC-SPEC 8 "Narrowing"): the receiver
/// limited to the names of the list after it, each as `key` writes it. A
/// nested `only` keeps what both lists allow (NH-4, NC-4).
fn only(args: &[Value], key: fn(&str) -> String) -> Eval<Value> {
    let c = cap(args, 0)?;
    let mut keep: Vec<String> = Vec::new();
    for v in list(args, 1)?.iter() {
        let Value::Str(t) = v else {
            return wrong();
        };
        let name = key(t.str());
        if c.allows(&name) && !keep.contains(&name) {
            keep.push(name);
        }
    }
    Ok(Value::Cap(Arc::new(Cap {
        only: Some(Arc::from(keep)),
        ..c.clone()
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(n: i128) -> Vec<Value> {
        vec![Value::Unit, Value::Int(n, IntTy::Int)]
    }

    #[test]
    fn index_is_none_below_zero_and_past_usize() {
        assert_eq!(index(&ints(-1), 1).ok(), Some(None));
        assert_eq!(index(&ints(3), 1).ok(), Some(Some(3)));
        assert_eq!(index(&ints(i128::from(u64::MAX) + 1), 1).ok(), Some(None));
    }

    #[test]
    fn bound_clamps_below_zero_and_past_usize() {
        assert_eq!(bound(&ints(-5), 1).ok(), Some(0));
        assert_eq!(bound(&ints(3), 1).ok(), Some(3));
        assert_eq!(bound(&ints(i128::MAX), 1).ok(), Some(usize::MAX));
    }
}
