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

/// The sorted `xs` with each run of items whose keys `cmp` calls equal cut
/// to its first, which `join` gives each of the others (DOC-SPEC 13,
/// SR-13).
pub(super) fn dedup<T>(
    i: &mut Interp<'_>,
    xs: Vec<T>,
    key: impl Fn(&T) -> &Value,
    join: impl FnMut(&mut T, T),
    loc: Loc,
) -> Eval<Vec<T>> {
    let same = |kept: &T, x: &T| Ok(i.order(key(kept), key(x), loc)? == Ordering::Equal);
    collapse(xs, same, join)
}

/// [`dedup`] by `same(kept, x)`: whether `x` is equal to the item kept
/// last.
fn collapse<T, E>(
    xs: Vec<T>,
    mut same: impl FnMut(&T, &T) -> Result<bool, E>,
    mut join: impl FnMut(&mut T, T),
) -> Result<Vec<T>, E> {
    let mut out: Vec<T> = Vec::with_capacity(xs.len());
    for x in xs {
        match out.last_mut() {
            Some(kept) if same(kept, &x)? => join(kept, x),
            _ => out.push(x),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `agl-rt`'s `tree.rs` has the same list: the merge of the `Heap` test
    /// below, then each item against the one kept last.
    #[test]
    fn a_sorted_type_compares_the_pairs_the_build_compares() {
        let xs = [(5, 'a'), (3, 'b'), (5, 'c'), (1, 'd'), (4, 'e'), (5, 'f')];
        let xs = merge(xs.to_vec(), |y: &(i64, char), x| Ok::<_, ()>(y.0 < x.0));
        let mut seen = Vec::new();
        let out = collapse(
            xs.unwrap(),
            |kept, x| {
                seen.push((kept.0, x.0));
                Ok::<_, ()>(kept.0 == x.0)
            },
            |kept, x| kept.1 = x.1,
        );
        assert_eq!(out, Ok(vec![(1, 'd'), (3, 'b'), (4, 'e'), (5, 'f')]));
        assert_eq!(seen, [(1, 3), (3, 4), (4, 5), (5, 5), (5, 5)]);
    }

    /// `agl-rt`'s `tree.rs` has the same first list: `from` compares the same
    /// pairs in the same order in both. A push here is a binary search.
    #[test]
    fn a_heap_compares_the_pairs_of_a_sort_then_those_of_a_search() {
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
