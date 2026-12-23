//! Sorting and searching by the order a std member uses (design 034): the
//! built-in one, or a package `cmp`, which may trap and need not be a
//! total order. Every step goes through [`Interp::order`], so a trap ends
//! the test, and nothing here assumes the order is consistent: a sort
//! gives a permutation of its input whatever `cmp` answers.

use crate::eval::{Eval, Interp};
use crate::ordered::Ordered;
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
    merge(xs, |y, x| {
        Ok(i.order(key(y), key(x), loc)? == Ordering::Less)
    })
}

/// [`sort`] by `first(y, x)`: whether `y`, the later of the two, goes first.
fn merge<T: Clone, E>(
    xs: Vec<T>,
    mut first: impl FnMut(&T, &T) -> Result<bool, E>,
) -> Result<Vec<T>, E> {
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
                if first(y, x)? {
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
/// it goes ([`Ordered::find`], each step `cmp(stored, k)`). `Ok(i)` has
/// `i < xs.len()` and `Err(i)` has `i <= xs.len()`, so either is safe to
/// `remove_at` or `insert_at`.
pub(super) fn search<T>(
    i: &mut Interp<'_>,
    xs: &Ordered<T>,
    key: impl Fn(&T) -> &Value,
    k: &Value,
    loc: Loc,
) -> Eval<Result<usize, usize>> {
    xs.find(k, |x, k| i.order(key(x), k, loc))
}

/// Where `k` goes in `xs`, the items of a `Heap`: after its equals
/// ([`Ordered::upper`], each step `cmp(stored, k)`).
pub(super) fn upper(i: &mut Interp<'_>, xs: &Ordered<Value>, k: &Value, loc: Loc) -> Eval<usize> {
    xs.upper(k, |x, k| i.order(x, k, loc))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `agl-rt`'s `tree.rs` has the same two lists: a `cmp` sees the same
    /// pairs in the same order in both.
    #[test]
    fn a_heap_compares_the_pairs_the_build_compares() {
        let mut seen = Vec::new();
        let xs = merge(vec![5, 3, 5, 1, 4, 5], |y: &i64, x| {
            seen.push((*y, *x));
            Ok::<_, ()>(y < x)
        });
        let mut heap = Ordered::from_sorted(xs.unwrap());
        assert_eq!(
            seen,
            [
                (3, 5),
                (1, 5),
                (5, 4),
                (1, 3),
                (5, 3),
                (5, 5),
                (4, 1),
                (4, 3),
                (4, 5),
                (5, 5),
                (5, 5),
            ]
        );
        seen.clear();
        for (k, want) in [(5, 6), (4, 3), (0, 0)] {
            let at = heap.upper(&k, |x, k| {
                seen.push((*x, *k));
                Ok::<_, ()>(x.cmp(k))
            });
            assert_eq!(at, Ok(want));
            heap.insert_at(want, k);
        }
        assert_eq!(
            seen,
            [
                (5, 5),
                (5, 5),
                (5, 4),
                (3, 4),
                (4, 4),
                (5, 0),
                (4, 0),
                (3, 0),
                (1, 0),
            ]
        );
    }
}
