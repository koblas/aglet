//! The pure std as natives (DOC-SPEC 13; design note 031). Each native is
//! keyed by the owner and name of its signature line in the checker's std
//! text (`crates/agl-check/std/*.agli`), so the checker and the
//! interpreter read one listing: `crates/agl/tests/std_natives.rs` checks
//! the two agree.
//!
//! A native gets the receiver (if any) and the arguments in order, and
//! may change `args[0]` when the member takes `mut self`: the caller
//! writes it back. Nothing here panics on a program.

mod coll;
mod num;
mod opt;
mod seq;
mod text;

use crate::eval::{Eval, Interp, Stop, fail, internal};
use crate::value::{Text, Value};
use agl_ir::{FloatTy, IntTy, Loc};
use std::rc::Rc;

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

const TABLES: &[&[Entry]] = &[
    num::ENTRIES,
    text::ENTRIES,
    coll::ENTRIES,
    opt::ENTRIES,
    seq::ENTRIES,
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

// ---- arguments ----

fn wrong<T>() -> Eval<T> {
    internal("a std call with an argument of the wrong type")
}

pub(crate) fn arg(args: &[Value], i: usize) -> Eval<&Value> {
    match args.get(i) {
        Some(v) => Ok(v),
        None => internal("a std call with too few arguments"),
    }
}

pub(crate) fn int(args: &[Value], i: usize) -> Eval<(i128, IntTy)> {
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

pub(crate) fn list(args: &[Value], i: usize) -> Eval<&Rc<Vec<Value>>> {
    match arg(args, i)? {
        Value::List(xs) => Ok(xs),
        _ => wrong(),
    }
}

/// A `Natural` argument. Refinements are not checked at run time yet
/// (IN-13), so one below zero ends the test rather than running on.
pub(crate) fn natural(args: &[Value], i: usize, loc: Loc) -> Eval<usize> {
    let (n, _) = int(args, i)?;
    if n < 0 {
        return fail(
            Stop::Unsupported(format!(
                "not built yet in the bootstrap interpreter: refinement checks at run time; a `Natural` argument is {n} (#106)"
            )),
            loc,
        );
    }
    Ok(usize::try_from(n).unwrap_or(usize::MAX))
}

/// The most items or bytes one call may make. Memory limits are #96's;
/// until then a larger size ends the test instead of the process.
pub(crate) const MAX_SIZE: usize = 1 << 28;

/// A `Natural` count of items or bytes to allocate, at most [`MAX_SIZE`].
pub(crate) fn size(args: &[Value], i: usize, loc: Loc) -> Eval<usize> {
    let n = natural(args, i, loc)?;
    fits(n, loc)?;
    Ok(n)
}

/// Ends the test when `n` items or bytes would pass [`MAX_SIZE`].
pub(crate) fn fits(n: usize, loc: Loc) -> Eval<()> {
    if n > MAX_SIZE {
        return fail(
            Stop::Unsupported(format!(
                "not built yet in the bootstrap interpreter: memory limits; a size of {n} (#96)"
            )),
            loc,
        );
    }
    Ok(())
}

/// Whether `v` has the built-in `Ord`; a value whose `Ord` is a package
/// `impl` ends the test as not built yet.
pub(crate) fn need_ord(v: &Value, loc: Loc) -> Eval<()> {
    if crate::value::compare(v, v).is_some() {
        return Ok(());
    }
    fail(
        Stop::Unsupported(
            "not built yet in the bootstrap interpreter: `Ord` through an `impl` (#127)".into(),
        ),
        loc,
    )
}

/// The receiver a `mut self` native changes.
pub(crate) fn receiver(args: &mut [Value]) -> Eval<&mut Value> {
    match args.first_mut() {
        Some(v) => Ok(v),
        None => internal("a std call with no receiver"),
    }
}
