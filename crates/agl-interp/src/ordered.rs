//! The sorted buffer behind `SortedMap` and `SortedSet` (DOC-SPEC 13,
//! "Collections"; design 377): items in order, cut into chunks of at most [`B`]. Each
//! insert or remove costs O(log n) compares (in [`Ordered::find`]), moves
//! O(B) items, and does O(n/B) directory work: chunk headers shifted when
//! a chunk is added or dropped, and the start indices after the changed
//! chunk rewritten. Readers see only the flattened order; the chunk layout
//! depends on the insert history and is never observable, except through
//! the heap a value holds (decision SR-F2).
//!
//! Nothing here compares: [`Ordered::find`] takes the comparison, and the
//! index calls that change the buffer never fail.

use std::cmp::Ordering;

/// A chunk's cap, on its items and its buffer's capacity alike. A full
/// chunk splits before it takes another item; one under `B / 4` joins or
/// evens out with a neighbour.
pub(crate) const B: usize = 64;

/// Items in sorted order, in chunks. Invariants: no chunk is empty; each
/// holds, and has room for, at most [`B`]; `starts[c]` is the flat index
/// of chunk `c`'s first item; `len` is the total. Every chunk but the
/// first and the last holds at least `B / 4`.
#[derive(Clone, Debug)]
pub(crate) struct Ordered<T> {
    chunks: Vec<Vec<T>>,
    starts: Vec<usize>,
    len: usize,
}

/// Where one item sits: its chunk and its offset in that chunk. A
/// position past the last item reads as nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pos {
    chunk: usize,
    off: usize,
}

impl Pos {
    /// The first item's position.
    pub(crate) const START: Pos = Pos { chunk: 0, off: 0 };
}

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Ordered {
            chunks: Vec::new(),
            starts: Vec::new(),
            len: 0,
        }
    }
}

impl<T> Ordered<T> {
    /// `xs`, which must be sorted, and for a map or set with no two
    /// equal, cut into chunks of [`B`].
    pub(crate) fn from_sorted(xs: Vec<T>) -> Self {
        let mut out = Ordered {
            chunks: Vec::with_capacity(xs.len().div_ceil(B)),
            starts: Vec::new(),
            len: xs.len(),
        };
        let mut items = xs.into_iter().peekable();
        while items.peek().is_some() {
            out.chunks.push(items.by_ref().take(B).collect());
        }
        out.restart(0);
        out
    }

    /// `items`, as many as this has and in its order, cut into chunks as
    /// this is: a [`Pos`] of this one is the same item's in the result.
    pub(crate) fn with_items(&self, mut items: impl Iterator<Item = T>) -> Self {
        Ordered {
            chunks: self
                .chunks
                .iter()
                .map(|c| items.by_ref().take(c.len()).collect())
                .collect(),
            starts: self.starts.clone(),
            len: self.len,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The items in order.
    pub(crate) fn iter(&self) -> Iter<'_, T> {
        Iter {
            chunks: &self.chunks,
            front: Pos::START,
            back: Pos {
                chunk: self.chunks.len(),
                off: 0,
            },
            left: self.len,
        }
    }

    /// The items in order, by value.
    pub(crate) fn into_items(self) -> impl Iterator<Item = T> {
        self.chunks.into_iter().flatten()
    }

    /// The item at flat index `index`.
    pub(crate) fn get(&self, index: usize) -> Option<&T> {
        self.at(self.pos(index)?)
    }

    /// The item at flat index `index`, to change in place. The caller
    /// must keep the order: this is for replacing a map entry's value.
    pub(crate) fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.at_mut(self.pos(index)?)
    }

    /// The item at position `p`.
    pub(crate) fn at(&self, p: Pos) -> Option<&T> {
        self.chunks.get(p.chunk)?.get(p.off)
    }

    /// The item at position `p`, to change in place. The caller must keep
    /// the order: this is for replacing a value or blanking a taken item.
    pub(crate) fn at_mut(&mut self, p: Pos) -> Option<&mut T> {
        self.chunks.get_mut(p.chunk)?.get_mut(p.off)
    }

    /// The position after `p`. Past the last item it stays past.
    pub(crate) fn next_pos(&self, p: Pos) -> Pos {
        match self.chunks.get(p.chunk) {
            Some(c) if p.off.saturating_add(1) < c.len() => Pos {
                chunk: p.chunk,
                off: p.off + 1,
            },
            Some(_) => Pos {
                chunk: p.chunk + 1,
                off: 0,
            },
            None => p,
        }
    }

    /// The position of flat index `index`, found through `starts` with no
    /// comparison of items; `None` when `index >= len`.
    pub(crate) fn pos(&self, index: usize) -> Option<Pos> {
        if index >= self.len {
            return None;
        }
        let chunk = self
            .starts
            .partition_point(|&s| s <= index)
            .checked_sub(1)?;
        let off = index - self.starts.get(chunk)?;
        Some(Pos { chunk, off })
    }

    /// Binary search for `k` over flat indices `0..len`, calling
    /// `cmp(stored, k)` at each midpoint: `Ok(index)` of an item `cmp`
    /// calls equal, or `Err(index)` where `k` goes. The midpoints, and so
    /// the pairs `cmp` sees, depend only on `len` and the answers, never
    /// on the chunk layout. `Ok(i)` has `i < len` and `Err(i)` has
    /// `i <= len`.
    pub(crate) fn find<K: ?Sized, E>(
        &self,
        k: &K,
        mut cmp: impl FnMut(&T, &K) -> Result<Ordering, E>,
    ) -> Result<Result<usize, usize>, E> {
        let (mut lo, mut hi) = (0, self.len);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let Some(x) = self.get(mid) else {
                break;
            };
            match cmp(x, k)? {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => return Ok(Ok(mid)),
            }
        }
        Ok(Err(lo))
    }

    /// The flat index after every item that goes before `k` or that `cmp`
    /// calls equal to it, where a `Heap` puts a later equal: the bisection
    /// of [`Ordered::find`], but an equal item goes the way of a lesser
    /// one. At most `len`.
    pub(crate) fn upper<K: ?Sized, E>(
        &self,
        k: &K,
        mut cmp: impl FnMut(&T, &K) -> Result<Ordering, E>,
    ) -> Result<usize, E> {
        let (mut lo, mut hi) = (0, self.len);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let Some(x) = self.get(mid) else {
                break;
            };
            match cmp(x, k)? {
                Ordering::Less | Ordering::Equal => lo = mid + 1,
                Ordering::Greater => hi = mid,
            }
        }
        Ok(lo)
    }

    /// Puts `x` at flat index `index`; past `len`, no change. Into a full
    /// chunk: past the last item, or before the first, `x` starts a chunk
    /// of its own, so a run in order leaves full chunks behind it;
    /// anywhere else the chunk splits in half first.
    pub(crate) fn insert_at(&mut self, index: usize, x: T) {
        if index > self.len {
            return;
        }
        let at = match self.pos(index) {
            Some(p) => p,
            // At the end: after the last chunk's last item.
            None => match self.chunks.len().checked_sub(1) {
                Some(last) => Pos {
                    chunk: last,
                    off: self.chunks.get(last).map_or(0, Vec::len),
                },
                None => {
                    self.chunks.push(vec![x]);
                    self.len = 1;
                    self.restart(0);
                    return;
                }
            },
        };
        let (c, count) = (at.chunk, self.chunks.len());
        let Some(chunk) = self.chunks.get_mut(c) else {
            return;
        };
        let off = at.off.min(chunk.len());
        self.len += 1;
        if chunk.len() < B {
            room_for_one(chunk);
            crate::probe::shifted(chunk.len() - off);
            chunk.insert(off, x);
        } else if c + 1 == count && off == B {
            // A run in order past the end leaves this chunk full.
            self.chunks.push(vec![x]);
        } else if c == 0 && off == 0 {
            // As does a run in order before the start.
            crate::probe::shifted(count);
            self.chunks.insert(0, vec![x]);
        } else {
            let mut back = chunk.split_off(B / 2);
            crate::probe::shifted(back.len() + (count - c - 1));
            if off <= B / 2 {
                crate::probe::shifted(chunk.len() - off);
                chunk.insert(off, x);
            } else {
                let off = (off - B / 2).min(back.len());
                room_for_one(&mut back);
                crate::probe::shifted(back.len() - off);
                back.insert(off, x);
            }
            self.chunks.insert(c + 1, back);
        }
        self.restart(c);
    }

    /// Takes the item at flat index `index` out; `None` and no change out
    /// of range.
    pub(crate) fn remove_at(&mut self, index: usize) -> Option<T> {
        let at = self.pos(index)?;
        let chunk = self.chunks.get_mut(at.chunk)?;
        if at.off >= chunk.len() {
            return None;
        }
        crate::probe::shifted(chunk.len() - at.off - 1);
        let x = chunk.remove(at.off);
        self.len -= 1;
        let left = chunk.len();
        if left == 0 {
            crate::probe::shifted(self.chunks.len() - at.chunk - 1);
            self.chunks.remove(at.chunk);
            self.restart(at.chunk);
        } else if left < B / 4 && self.chunks.len() > 1 {
            // Into the next chunk's front, or the last into its previous.
            let into = if at.chunk + 1 < self.chunks.len() {
                at.chunk
            } else {
                at.chunk - 1
            };
            self.merge(into);
            self.restart(into);
        } else {
            self.restart(at.chunk);
        }
        Some(x)
    }

    /// Joins chunks `c` and `c + 1` when they fit in one; else moves items
    /// between them until each holds half.
    fn merge(&mut self, c: usize) {
        let count = self.chunks.len();
        let Some(mut right) = self.chunks.get_mut(c + 1).map(std::mem::take) else {
            return;
        };
        let Some(left) = self.chunks.get_mut(c) else {
            return;
        };
        let total = left.len() + right.len();
        if total <= B {
            crate::probe::shifted(right.len() + (count - c - 2));
            left.reserve_exact(right.len());
            left.extend(right);
            self.chunks.remove(c + 1);
            return;
        }
        let half = total / 2;
        if left.len() < half {
            let k = (half - left.len()).min(right.len());
            crate::probe::shifted(right.len());
            left.reserve_exact(k);
            left.extend(right.drain(..k));
        } else {
            let tail: Vec<T> = left.drain(half.min(left.len())..).collect();
            crate::probe::shifted(tail.len() + right.len());
            right.reserve_exact(tail.len());
            right.splice(0..0, tail);
        }
        if let Some(slot) = self.chunks.get_mut(c + 1) {
            *slot = right;
        }
    }

    /// Recomputes `starts` from chunk `c` on, from the chunk lengths.
    fn restart(&mut self, c: usize) {
        let c = c.min(self.starts.len());
        let mut at = match c.checked_sub(1) {
            Some(prev) => {
                self.starts.get(prev).copied().unwrap_or(0)
                    + self.chunks.get(prev).map_or(0, Vec::len)
            }
            None => 0,
        };
        self.starts.truncate(c);
        for chunk in self.chunks.get(c..).unwrap_or_default() {
            self.starts.push(at);
            at += chunk.len();
        }
    }
}

/// Makes room in `chunk`, which holds under [`B`], for one more item:
/// its capacity doubles when full, but never past `B`, so no chunk's
/// buffer outgrows the cap whatever order the inserts came in.
fn room_for_one<T>(chunk: &mut Vec<T>) {
    if chunk.len() == chunk.capacity() {
        let want = chunk.capacity().saturating_mul(2).clamp(4, B);
        chunk.reserve_exact(want.saturating_sub(chunk.len()).max(1));
    }
}

/// The items of an [`Ordered`] in order, from either end.
#[derive(Clone, Debug)]
pub(crate) struct Iter<'a, T> {
    chunks: &'a [Vec<T>],
    /// The next item from the front.
    front: Pos,
    /// One past the next item from the back.
    back: Pos,
    left: usize,
}

impl<'a, T> Iterator for Iter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<&'a T> {
        if self.left == 0 {
            return None;
        }
        let chunk = self.chunks.get(self.front.chunk)?;
        let x = chunk.get(self.front.off)?;
        self.front = if self.front.off + 1 < chunk.len() {
            Pos {
                chunk: self.front.chunk,
                off: self.front.off + 1,
            }
        } else {
            Pos {
                chunk: self.front.chunk + 1,
                off: 0,
            }
        };
        self.left -= 1;
        Some(x)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl<T> DoubleEndedIterator for Iter<'_, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.left == 0 {
            return None;
        }
        let back = match self.back.off.checked_sub(1) {
            Some(off) => Pos {
                chunk: self.back.chunk,
                off,
            },
            None => {
                let chunk = self.back.chunk.checked_sub(1)?;
                let off = self.chunks.get(chunk)?.len().checked_sub(1)?;
                Pos { chunk, off }
            }
        };
        let x = self.chunks.get(back.chunk)?.get(back.off)?;
        self.back = back;
        self.left -= 1;
        Some(x)
    }
}

impl<T> ExactSizeIterator for Iter<'_, T> {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small xorshift, so the tests need no `rand`.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    fn check<T: Clone + PartialEq + std::fmt::Debug>(o: &Ordered<T>, model: &[T]) {
        assert_eq!(o.len(), model.len());
        assert_eq!(o.iter().len(), model.len());
        assert_eq!(o.iter().cloned().collect::<Vec<_>>(), model);
        assert_eq!(
            o.iter().rev().cloned().collect::<Vec<_>>(),
            model.iter().rev().cloned().collect::<Vec<_>>()
        );
        assert_eq!(o.starts.len(), o.chunks.len());
        let mut at = 0;
        for (c, chunk) in o.chunks.iter().enumerate() {
            assert!(!chunk.is_empty() && chunk.capacity() <= B, "chunk {c}");
            let inner = c > 0 && c + 1 < o.chunks.len();
            assert!(!inner || chunk.len() >= B / 4, "inner chunk {c} is thin");
            assert_eq!(o.starts[c], at, "start of chunk {c}");
            at += chunk.len();
        }
        assert!(
            o.chunks.len() <= 4 * o.len() / B + 2,
            "{} chunks hold {}",
            o.chunks.len(),
            o.len()
        );
        for (n, x) in model.iter().enumerate() {
            assert_eq!(o.get(n), Some(x));
        }
        assert_eq!(o.get(model.len()), None);
    }

    /// The flat binary search `find` must match, over a plain slice: its
    /// answer and the stored items it compared `k` with.
    fn flat(xs: &[i64], k: i64) -> (Result<usize, usize>, Vec<i64>) {
        let (mut lo, mut hi, mut seen) = (0, xs.len(), Vec::new());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            seen.push(xs[mid]);
            match xs[mid].cmp(&k) {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => return (Ok(mid), seen),
            }
        }
        (Err(lo), seen)
    }

    fn find(o: &Ordered<i64>, k: i64) -> (Result<usize, usize>, Vec<i64>) {
        let mut seen = Vec::new();
        let r = o
            .find(&k, |x, k| {
                seen.push(*x);
                Ok::<_, ()>(x.cmp(k))
            })
            .unwrap();
        (r, seen)
    }

    #[test]
    fn upper_is_past_every_equal_item() {
        // Runs of 0 to 80 equal items, so some fill whole chunks.
        let xs: Vec<i64> = (0..9).flat_map(|k| vec![k * 2; k as usize * 10]).collect();
        let o = Ordered::from_sorted(xs.clone());
        for k in -1..18 {
            let want = xs.iter().filter(|x| **x <= k).count();
            assert_eq!(o.upper(&k, |x, k| Ok::<_, ()>(x.cmp(k))), Ok(want));
        }
        assert_eq!(o.upper(&4, |_, _| Err("trap")), Err("trap"));
    }

    /// A cursor copied in the middle of a walk goes on from its position in
    /// the copy, so the copy's chunks must be the original's.
    #[test]
    fn with_items_keeps_every_position() {
        let mut o = Ordered::default();
        // Front inserts leave chunks `from_sorted` would not cut.
        for x in (0..500).rev() {
            o.insert_at(0, x);
        }
        let c = o.with_items((1000..1500).collect::<Vec<_>>().into_iter());
        check(&c, &(1000..1500).collect::<Vec<_>>());
        assert_ne!(o.chunks[0].len(), B, "a layout of its own");
        let mut p = Pos::START;
        while let Some(x) = o.at(p) {
            assert_eq!(c.at(p), Some(&(x + 1000)));
            assert_eq!(c.next_pos(p), o.next_pos(p));
            p = o.next_pos(p);
        }
        assert_eq!(c.at(p), None);
    }

    /// A `between` starts its walk at any rank, in any chunk.
    #[test]
    fn a_walk_from_a_rank_gives_every_item_from_it() {
        let xs: Vec<usize> = (0..B * 3 + 5).collect();
        let o = Ordered::from_sorted(xs.clone());
        for from in 0..xs.len() {
            let mut p = o.pos(from).unwrap();
            for x in &xs[from..] {
                assert_eq!(o.at(p), Some(x));
                p = o.next_pos(p);
            }
            assert_eq!(o.at(p), None);
        }
        assert_eq!(o.pos(xs.len()), None);
    }

    #[test]
    fn random_inserts_and_removes_match_a_sorted_vec() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let mut o = Ordered::default();
        let mut model: Vec<i64> = Vec::new();
        for step in 0..20_000 {
            let k = rng.below(3_000) as i64;
            let grow = step < 12_000 || rng.below(3) == 0;
            let found = find(&o, k);
            assert_eq!(found, flat(&model, k));
            match (found.0, grow) {
                (Err(at), true) => {
                    o.insert_at(at, k);
                    model.insert(at, k);
                }
                (Ok(at), false) => {
                    assert_eq!(o.remove_at(at), Some(model.remove(at)));
                }
                _ => {}
            }
            if step % 997 == 0 {
                check(&o, &model);
            }
        }
        check(&o, &model);
        // Thin to nothing.
        while !model.is_empty() {
            let at = rng.below(model.len());
            assert_eq!(o.remove_at(at), Some(model.remove(at)));
        }
        check(&o, &model);
        assert!(o.chunks.is_empty() && o.is_empty());
    }

    #[test]
    fn the_search_path_ignores_the_layout() {
        let xs: Vec<i64> = (0..700).map(|x| 2 * x).collect();
        let built = Ordered::from_sorted(xs.clone());
        let mut rng = Rng(7);
        let mut inserted = Ordered::default();
        let mut order = xs.clone();
        for n in (1..order.len()).rev() {
            order.swap(n, rng.below(n + 1));
        }
        for x in order {
            let at = find(&inserted, x).0.unwrap_err();
            inserted.insert_at(at, x);
        }
        // With extra items in, then taken out again.
        let mut thinned = Ordered::from_sorted((0..1_400).collect());
        for x in (0..700).rev().map(|x| 2 * x + 1) {
            let at = find(&thinned, x).0.unwrap();
            thinned.remove_at(at);
        }
        check(&built, &xs);
        check(&inserted, &xs);
        check(&thinned, &xs);
        assert!(built.starts != inserted.starts && inserted.starts != thinned.starts);
        for k in -1..1_401 {
            let want = flat(&xs, k);
            for o in [&built, &inserted, &thinned] {
                assert_eq!(find(o, k), want, "path to {k}");
            }
        }
    }

    #[test]
    fn runs_in_order_fill_their_chunks() {
        let n = 1_000;
        let mut up = Ordered::default();
        let mut down = Ordered::default();
        for x in 0..n {
            up.insert_at(x, x);
            down.insert_at(0, n - 1 - x);
        }
        let want: Vec<_> = (0..n).collect();
        for o in [&up, &down] {
            check(o, &want);
            assert_eq!(o.chunks.len(), n.div_ceil(B));
            let full = o.chunks.iter().filter(|c| c.len() == B).count();
            assert_eq!(full, n / B);
        }
    }

    #[test]
    fn a_lone_item_chunk_goes_when_its_item_does() {
        // The last chunk holds one item, with one or two full ones before.
        for n in [65, 129] {
            let mut o = Ordered::from_sorted((0..n).collect::<Vec<i64>>());
            assert_eq!(o.chunks.last().map(Vec::len), Some(1));
            assert_eq!(o.remove_at(n as usize - 1), Some(n - 1));
            check(&o, &(0..n - 1).collect::<Vec<_>>());
        }
        // The first chunk holds one item, a full one after it.
        let mut o = Ordered::from_sorted((1..65).collect::<Vec<i64>>());
        o.insert_at(0, 0);
        assert_eq!(o.chunks.first().map(Vec::len), Some(1));
        check(&o, &(0..65).collect::<Vec<_>>());
        assert_eq!(o.remove_at(0), Some(0));
        check(&o, &(1..65).collect::<Vec<_>>());
        // A thin chunk beside a full one evens out rather than overfill.
        let mut o = Ordered::from_sorted((0..80).collect::<Vec<i64>>());
        o.remove_at(79);
        check(&o, &(0..79).collect::<Vec<_>>());
        assert_eq!(o.chunks.iter().map(Vec::len).collect::<Vec<_>>(), [39, 40]);
    }

    #[test]
    fn a_failing_compare_stops_the_search() {
        let o = Ordered::from_sorted((0..300).collect::<Vec<i64>>());
        let mut calls = 0;
        let r = o.find(&5, |_, _| {
            calls += 1;
            Err::<Ordering, _>("trap")
        });
        assert_eq!((r, calls), (Err("trap"), 1));
    }

    #[test]
    fn out_of_range_changes_nothing() {
        let mut o = Ordered::from_sorted(vec![1, 2, 3]);
        o.insert_at(9, 4);
        assert_eq!(o.remove_at(3), None);
        check(&o, &[1, 2, 3]);
        assert_eq!(o.at(Pos { chunk: 0, off: 3 }), None);
        let mut e: Ordered<i64> = Ordered::default();
        assert_eq!(e.remove_at(0), None);
        assert_eq!(e.iter().next_back(), None);
        e.insert_at(0, 5);
        check(&e, &[5]);
    }

    #[test]
    fn positions_walk_every_item_and_stop() {
        let o = Ordered::from_sorted((0..200).collect::<Vec<i64>>());
        let mut p = Pos::START;
        let mut seen = Vec::new();
        while let Some(x) = o.at(p) {
            seen.push(*x);
            p = o.next_pos(p);
        }
        assert_eq!(seen, (0..200).collect::<Vec<_>>());
        assert_eq!(o.next_pos(p), p);
    }

    #[test]
    fn the_iterator_counts_from_both_ends() {
        let o = Ordered::from_sorted((0..150).collect::<Vec<i64>>());
        let mut it = o.iter();
        let mut front = Vec::new();
        let mut back = Vec::new();
        for n in 0..150 {
            assert_eq!(it.len(), 150 - n);
            if n % 3 == 0 {
                back.push(*it.next_back().unwrap());
            } else {
                front.push(*it.next().unwrap());
            }
        }
        assert_eq!((it.len(), it.next(), it.next_back()), (0, None, None));
        back.reverse();
        front.extend(back);
        assert_eq!(front, (0..150).collect::<Vec<_>>());
    }
}
