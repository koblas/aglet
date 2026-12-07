//! Sorting and searching by the order a std member uses (design 034): the
//! built-in one, or a package `cmp`, which may trap and need not be a
//! total order. Every step goes through [`Interp::order`], so a trap ends
//! the test, and nothing here assumes the order is consistent: a sort
//! gives a permutation of its input whatever `cmp` answers.

use crate::eval::{Eval, Interp};
use crate::value::Value;
use agl_ir::Loc;
use std::cmp::Ordering;

/// A stable merge sort of `xs` by `key`, bottom up. Of two items `cmp`
/// does not put in order, the earlier stays first.
pub(super) fn sort<T: Clone>(
    i: &mut Interp<'_>,
    xs: Vec<T>,
    key: impl Fn(&T) -> &Value,
    loc: Loc,
) -> Eval<Vec<T>> {
    let n = xs.len();
    let mut src = xs;
    let mut width = 1usize;
    while width < n {
        let mut dst = Vec::with_capacity(n);
        let mut lo = 0;
        while lo < n {
            let mid = lo.saturating_add(width).min(n);
            let hi = mid.saturating_add(width).min(n);
            let (mut a, mut b) = (lo, mid);
            while a < mid && b < hi {
                let (Some(x), Some(y)) = (src.get(a), src.get(b)) else {
                    break;
                };
                // The right item goes first only when it is strictly less.
                if i.order(key(y), key(x), loc)? == Ordering::Less {
                    dst.push(y.clone());
                    b += 1;
                } else {
                    dst.push(x.clone());
                    a += 1;
                }
            }
            dst.extend(src.get(a..mid).unwrap_or_default().iter().cloned());
            dst.extend(src.get(b..hi).unwrap_or_default().iter().cloned());
            lo = hi;
        }
        src = dst;
        width = width.saturating_mul(2);
    }
    Ok(src)
}

/// Binary search of `xs`, sorted by `key`, for `k`: its index, or where
/// it goes. `Ok(i)` has `i < xs.len()` and `Err(i)` has `i <= xs.len()`,
/// so either is safe to `remove` or `insert` at.
pub(super) fn search<T>(
    i: &mut Interp<'_>,
    xs: &[T],
    key: impl Fn(&T) -> &Value,
    k: &Value,
    loc: Loc,
) -> Eval<Result<usize, usize>> {
    let (mut lo, mut hi) = (0, xs.len());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let Some(x) = xs.get(mid) else {
            break;
        };
        match i.order(key(x), k, loc)? {
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
            Ordering::Equal => return Ok(Ok(mid)),
        }
    }
    Ok(Err(lo))
}

/// The sorted `xs` with each run of items `cmp` calls equal cut to its
/// first (DOC-SPEC 13, SR-13).
pub(super) fn dedup(i: &mut Interp<'_>, xs: Vec<Value>, loc: Loc) -> Eval<Vec<Value>> {
    let mut out: Vec<Value> = Vec::with_capacity(xs.len());
    for x in xs {
        let same = match out.last() {
            Some(kept) => i.order(kept, &x, loc)? == Ordering::Equal,
            None => false,
        };
        if !same {
            out.push(x);
        }
    }
    Ok(out)
}
