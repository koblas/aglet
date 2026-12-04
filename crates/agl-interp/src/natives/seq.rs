//! `Seq` and `seq()` (DOC-SPEC 13, "Sequences"; design note 032). A
//! builder or an adapter makes a node and runs nothing; a consumer builds
//! a cursor and pulls only what it needs, so a bounded consumer ends on
//! an unbounded source.

use super::{Entry, arg, fits, int, natural, need_ord};
use crate::eval::{Eval, Interp, Stop, fail};
use crate::seq::{Cursor, SeqNode, seq};
use crate::value::{Value, compare};
use agl_ir::Loc;
use std::cmp::Ordering;
use std::rc::Rc;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["List", "Map", "Set"], "seq", |_, _, a, _| {
        Ok(seq(SeqNode::Items(arg(a, 0)?.clone())))
    }),
    Entry(&["Seq"], "empty", |_, _, _, _| Ok(seq(SeqNode::Empty))),
    Entry(&["Seq"], "range", |_, _, a, _| {
        let (from, to) = (int(a, 0)?.0, int(a, 1)?.0);
        Ok(seq(SeqNode::Range { from, to }))
    }),
    Entry(&["Seq"], "count_from", |_, _, a, _| {
        Ok(seq(SeqNode::CountFrom(int(a, 0)?.0)))
    }),
    Entry(&["Seq"], "repeat", |_, _, a, _| {
        Ok(seq(SeqNode::Repeat(arg(a, 0)?.clone())))
    }),
    Entry(&["Seq"], "unfold", |_, _, a, _| {
        let (start, step) = (arg(a, 0)?.clone(), arg(a, 1)?.clone());
        Ok(seq(SeqNode::Unfold { start, step }))
    }),
    // ---- adapters: each builds a node ----
    Entry(&["Seq"], "map", |_, _, a, _| {
        let (src, f) = src_f(a)?;
        Ok(seq(SeqNode::Map { src, f }))
    }),
    Entry(&["Seq"], "filter", |_, _, a, _| {
        let (src, f) = src_f(a)?;
        Ok(seq(SeqNode::Filter { src, f }))
    }),
    Entry(&["Seq"], "filter_map", |_, _, a, _| {
        let (src, f) = src_f(a)?;
        Ok(seq(SeqNode::FilterMap { src, f }))
    }),
    Entry(&["Seq"], "flat_map", |_, _, a, _| {
        let (src, f) = src_f(a)?;
        Ok(seq(SeqNode::FlatMap { src, f }))
    }),
    Entry(&["Seq"], "limit", |_, _, a, loc| {
        let count = natural(a, 1, loc)?;
        Ok(seq(SeqNode::Limit {
            src: arg(a, 0)?.clone(),
            count,
        }))
    }),
    Entry(&["Seq"], "skip", |_, _, a, loc| {
        let count = natural(a, 1, loc)?;
        Ok(seq(SeqNode::Skip {
            src: arg(a, 0)?.clone(),
            count,
        }))
    }),
    Entry(&["Seq"], "keep_while", |_, _, a, _| {
        let (src, f) = src_f(a)?;
        Ok(seq(SeqNode::KeepWhile { src, f }))
    }),
    Entry(&["Seq"], "skip_while", |_, _, a, _| {
        let (src, f) = src_f(a)?;
        Ok(seq(SeqNode::SkipWhile { src, f }))
    }),
    Entry(&["Seq"], "chain", |_, _, a, _| {
        let (src, more) = src_f(a)?;
        Ok(seq(SeqNode::Chain { src, more }))
    }),
    Entry(&["Seq"], "zip", |_, _, a, _| {
        let (src, other) = src_f(a)?;
        Ok(seq(SeqNode::Zip { src, other }))
    }),
    Entry(&["Seq"], "enumerate", |_, _, a, _| {
        Ok(seq(SeqNode::Enumerate {
            src: arg(a, 0)?.clone(),
        }))
    }),
    Entry(&["Seq"], "chunks", |_, _, a, loc| {
        let size = natural(a, 1, loc)?;
        if size == 0 {
            return fail(
                Stop::Unsupported(
                    "not built yet in the bootstrap interpreter: refinement checks at run time; a `Positive` argument is 0 (#106)".into(),
                ),
                loc,
            );
        }
        Ok(seq(SeqNode::Chunks {
            src: arg(a, 0)?.clone(),
            size,
        }))
    }),
    // ---- consumers: each traverses ----
    Entry(&["Seq"], "to_list", |i, _, a, loc| {
        Ok(Value::list(all(i, a, loc)?))
    }),
    Entry(&["Seq"], "to_set", |i, _, a, loc| {
        let mut xs = all(i, a, loc)?;
        for x in &xs {
            need_ord(x, loc)?;
        }
        // Stable, so of equal items the first stays (decision SE-3).
        xs.sort_by(order);
        xs.dedup_by(|later, kept| order(kept, later) == Ordering::Equal);
        Ok(Value::Set(Rc::new(xs)))
    }),
    Entry(&["Seq"], "fold", |i, _, a, loc| {
        let (mut acc, f) = (arg(a, 1)?.clone(), arg(a, 2)?.clone());
        let mut c = start(i, a, loc)?;
        while let Some(x) = i.next(&mut c, loc)? {
            acc = i.call_value(&f, vec![acc, x], loc)?;
        }
        Ok(acc)
    }),
    Entry(&["Seq"], "count", |i, _, a, loc| {
        let mut c = start(i, a, loc)?;
        let mut n = 0usize;
        while i.next(&mut c, loc)?.is_some() {
            n = n.saturating_add(1);
        }
        Ok(Value::int(n))
    }),
    Entry(&["Seq"], "first", |i, _, a, loc| {
        let mut c = start(i, a, loc)?;
        let x = i.next(&mut c, loc)?;
        Ok(i.option(x))
    }),
    Entry(&["Seq"], "last", |i, _, a, loc| {
        let mut c = start(i, a, loc)?;
        let mut last = None;
        while let Some(x) = i.next(&mut c, loc)? {
            last = Some(x);
        }
        Ok(i.option(last))
    }),
    Entry(&["Seq"], "find", |i, _, a, loc| {
        let f = arg(a, 1)?.clone();
        let mut c = start(i, a, loc)?;
        while let Some(x) = i.next(&mut c, loc)? {
            if i.truth_of(&f, &x, loc)? {
                return Ok(i.option(Some(x)));
            }
        }
        Ok(i.option(None))
    }),
    Entry(&["Seq"], "any", |i, _, a, loc| {
        let f = arg(a, 1)?.clone();
        let mut c = start(i, a, loc)?;
        while let Some(x) = i.next(&mut c, loc)? {
            if i.truth_of(&f, &x, loc)? {
                return Ok(Value::Bool(true));
            }
        }
        Ok(Value::Bool(false))
    }),
    Entry(&["Seq"], "all", |i, _, a, loc| {
        let f = arg(a, 1)?.clone();
        let mut c = start(i, a, loc)?;
        while let Some(x) = i.next(&mut c, loc)? {
            if !i.truth_of(&f, &x, loc)? {
                return Ok(Value::Bool(false));
            }
        }
        Ok(Value::Bool(true))
    }),
    Entry(&["Seq"], "min", |i, _, a, loc| {
        extreme(i, a, Ordering::Less, loc)
    }),
    Entry(&["Seq"], "max", |i, _, a, loc| {
        extreme(i, a, Ordering::Greater, loc)
    }),
    Entry(&["Seq"], "split_first", |i, _, a, loc| {
        let mut c = start(i, a, loc)?;
        let Some(x) = i.next(&mut c, loc)? else {
            return Ok(i.option(None));
        };
        let rest = seq(SeqNode::Resume(Box::new(c)));
        Ok(i.option(Some(Value::Tuple(Rc::new(vec![x, rest])))))
    }),
];

/// The receiver and the one argument of an adapter.
fn src_f(a: &[Value]) -> Eval<(Value, Value)> {
    Ok((arg(a, 0)?.clone(), arg(a, 1)?.clone()))
}

/// A traversal of the receiver.
fn start(i: &mut Interp<'_>, a: &[Value], loc: Loc) -> Eval<Cursor> {
    let s = arg(a, 0)?.clone();
    i.cursor(&s, loc)
}

/// Every item of the receiver, in order.
fn all(i: &mut Interp<'_>, a: &[Value], loc: Loc) -> Eval<Vec<Value>> {
    let mut c = start(i, a, loc)?;
    let mut out = Vec::new();
    while let Some(x) = i.next(&mut c, loc)? {
        out.push(x);
        fits(out.len(), loc)?;
    }
    Ok(out)
}

/// `min` (`want` Less) or `max`: the first of equal extremes, as
/// `List.min` and `List.max` keep it (decision SE-3).
fn extreme(i: &mut Interp<'_>, a: &[Value], want: Ordering, loc: Loc) -> Eval<Value> {
    let mut c = start(i, a, loc)?;
    let mut best: Option<Value> = None;
    while let Some(x) = i.next(&mut c, loc)? {
        need_ord(&x, loc)?;
        let better = match &best {
            None => true,
            Some(b) => order(&x, b) == want,
        };
        if better {
            best = Some(x);
        }
    }
    Ok(i.option(best))
}

/// The built-in order of two values that both have it (`need_ord`).
fn order(x: &Value, y: &Value) -> Ordering {
    compare(x, y).unwrap_or(Ordering::Equal)
}
