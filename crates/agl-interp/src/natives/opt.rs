//! `Option` and `Result` members (DOC-SPEC 13, "Collections"), and
//! `Ordering`'s.

use super::{Entry, arg};
use crate::eval::{Eval, Interp, internal};
use crate::value::Value;
use agl_ir::Loc;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Ordering"], "reverse", |i, _, a, _| {
        let o = i.ordering_of(arg(a, 0)?)?;
        Ok(i.ordering(o.reverse()))
    }),
    Entry(&["Option"], "is_some", |_, _, a, _| {
        Ok(Value::Bool(variant(a)?.0 == 0))
    }),
    Entry(&["Option"], "is_none", |_, _, a, _| {
        Ok(Value::Bool(variant(a)?.0 != 0))
    }),
    Entry(&["Result"], "is_ok", |_, _, a, _| {
        Ok(Value::Bool(variant(a)?.0 == 0))
    }),
    Entry(&["Result"], "is_err", |_, _, a, _| {
        Ok(Value::Bool(variant(a)?.0 != 0))
    }),
    Entry(&["Option", "Result"], "or", |_, _, a, _| {
        let (v, inner) = variant(a)?;
        if v == 0 {
            Ok(inner)
        } else {
            Ok(arg(a, 1)?.clone())
        }
    }),
    Entry(&["Result"], "ok", |i, _, a, _| {
        let (v, inner) = variant(a)?;
        Ok(i.option((v == 0).then_some(inner)))
    }),
    Entry(&["Option"], "ok_or", |i, _, a, _| {
        let (v, inner) = variant(a)?;
        let r = if v == 0 {
            Ok(inner)
        } else {
            Err(arg(a, 1)?.clone())
        };
        Ok(i.result(r))
    }),
    Entry(&["Option", "Result"], "map", |i, owner, a, loc| {
        map_arm(i, owner, a, loc, 0, true)
    }),
    Entry(&["Result"], "map_err", |i, owner, a, loc| {
        map_arm(i, owner, a, loc, 1, true)
    }),
    Entry(&["Option", "Result"], "and_then", |i, owner, a, loc| {
        map_arm(i, owner, a, loc, 0, false)
    }),
];

/// The receiver's variant (0 for `Some` and `Ok`) and the value it holds,
/// `()` for `None`.
fn variant(a: &[Value]) -> Eval<(u32, Value)> {
    match arg(a, 0)? {
        Value::Data(d) => Ok((
            d.variant.unwrap_or(0),
            d.fields.first().cloned().unwrap_or(Value::Unit),
        )),
        _ => internal("an `Option` or `Result` member of another value"),
    }
}

/// Applies the function to the value of variant `on`, wrapping the result
/// back in that variant when `wrap`; any other variant passes through.
fn map_arm(
    i: &mut Interp<'_>,
    owner: &str,
    a: &mut [Value],
    loc: Loc,
    on: u32,
    wrap: bool,
) -> Eval<Value> {
    let (v, inner) = variant(a)?;
    if v != on {
        return Ok(arg(a, 0)?.clone());
    }
    let f = arg(a, 1)?.clone();
    let out = i.call_value(&f, vec![inner], loc)?;
    if !wrap {
        return Ok(out);
    }
    Ok(match (owner, on) {
        ("Option", _) => i.option(Some(out)),
        (_, 0) => i.result(Ok(out)),
        _ => i.result(Err(out)),
    })
}
