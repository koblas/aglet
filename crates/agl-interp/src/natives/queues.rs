//! `std.collections`: `Deque` and `Heap` (DOC-SPEC 13, "Linked
//! structures"; design 939). Both are records of the program that no source
//! can name a field of: a `Deque` is `(ring, head, len)`, item `i` in cell
//! `head + i` of the ring, less its length when that is past its end, and
//! `None` in every other cell; a `Heap` is a tree that holds equal items
//! too, in the order they leave.
//!
//! A pop looks for an item before it takes the value to change, so one on
//! an empty value copies nothing; so does the search of a push, so a `cmp`
//! that traps leaves the `Heap` as it was (LNK-15).

use super::coll::{itself, owned};
use super::collections::{int, read};
use super::order::{sort, upper};
use super::{Entry, arg, list, receiver};
use crate::counted::Counted;
use crate::eval::{Eval, Interp, internal};
use crate::ordered::Ordered;
use crate::seq::{SeqNode, seq};
use crate::value::{Data, Value};
use agl_ir::Loc;

/// The two types' names in `Program::std_types`.
pub(crate) const DEQUE: &str = "collections.Deque";
pub(crate) const HEAP: &str = "collections.Heap";

/// The fewest cells a ring that grows is given.
const LEAST: usize = 4;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["Deque"], "empty", |i, _, _, _| new_deque(i, Vec::new())),
    Entry(&["Deque"], "from", |i, _, a, _| {
        let cells = list(a, 0)?.iter().map(|x| i.option(Some(x.clone())));
        let cells = cells.collect();
        new_deque(i, cells)
    }),
    Entry(&["Deque"], "push_front", |i, _, a, _| {
        push(i, a, End::Front)
    }),
    Entry(&["Deque"], "push_back", |i, _, a, _| push(i, a, End::Back)),
    Entry(&["Deque"], "pop_front", |i, _, a, _| pop(i, a, End::Front)),
    Entry(&["Deque"], "pop_back", |i, _, a, _| pop(i, a, End::Back)),
    Entry(&["Deque"], "first", |i, _, a, _| {
        Ok(ring(a)?.cell(0).cloned().unwrap_or_else(|| i.option(None)))
    }),
    Entry(&["Deque"], "last", |i, _, a, _| {
        let r = ring(a)?;
        let last = r.len.checked_sub(1).and_then(|at| r.cell(at));
        Ok(last.cloned().unwrap_or_else(|| i.option(None)))
    }),
    Entry(&["Deque"], "len", |_, _, a, _| Ok(size(ring(a)?.len))),
    Entry(&["Deque"], "is_empty", |_, _, a, _| {
        Ok(Value::Bool(ring(a)?.len == 0))
    }),
    Entry(&["Heap"], "empty", |i, _, _, _| {
        new_heap(i, Ordered::default())
    }),
    Entry(&["Heap"], "pop", |i, _, a, _| {
        if heap(a)?.is_empty() {
            return Ok(i.option(None));
        }
        let least = heap_mut(a)?.remove_at(0);
        Ok(i.option(least))
    }),
    Entry(&["Heap"], "peek", |i, _, a, _| {
        Ok(i.option(heap(a)?.get(0).cloned()))
    }),
    Entry(&["Heap"], "len", |_, _, a, _| Ok(size(heap(a)?.len()))),
    Entry(&["Heap"], "is_empty", |_, _, a, _| {
        Ok(Value::Bool(heap(a)?.is_empty()))
    }),
    Entry(&["Heap"], "seq", |_, _, a, _| {
        Ok(seq(SeqNode::Items(tree(a)?.clone())))
    }),
];

/// The members that order their items (see `coll::ORDERED`).
pub(super) const ORDERED: &[Entry] = &[
    Entry(&["Heap"], "from", |i, _, a, loc| {
        // Stable, so equal items stay in the order of the list (LNK-14).
        let xs = sort(i, list(a, 0)?.to_vec(), itself, loc)?;
        new_heap(i, Ordered::from_sorted(xs))
    }),
    Entry(&["Heap"], "push", heap_push),
];

fn size(n: usize) -> Value {
    int(i128::try_from(n).unwrap_or(i128::MAX))
}

fn index(v: &Value) -> Option<usize> {
    usize::try_from(read(Some(v))?).ok()
}

// ---- `Deque` ----

/// An end of a `Deque`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Front,
    Back,
}

/// The `Deque` whose ring is `cells`, every one an item.
fn new_deque(i: &Interp<'_>, cells: Vec<Value>) -> Eval<Value> {
    let Some(ty) = i.linked.deque else {
        return internal("a program without `collections.Deque`");
    };
    let len = size(cells.len());
    let fields = vec![Value::list(cells), int(0), len];
    Ok(Value::built(ty, i.made_targs(), None, fields))
}

/// A `Deque`, to read.
#[derive(Clone, Copy)]
pub(crate) struct Ring<'a> {
    cells: &'a [Value],
    head: usize,
    len: usize,
}

/// The cell `i` after cell `head` in a ring of `cap`.
fn wrapped(head: usize, i: usize, cap: usize) -> usize {
    let at = head.saturating_add(i);
    if at >= cap { at - cap } else { at }
}

impl<'a> Ring<'a> {
    /// The parts of `d`, which is a `Deque` by its type.
    pub(crate) fn of(d: &'a Data) -> Option<Self> {
        let [Value::List(cells), head, len] = d.fields.as_slice() else {
            return None;
        };
        Some(Ring {
            cells: cells.as_slice(),
            head: index(head)?,
            len: index(len)?,
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Item `i` from the front, as the `Option` it is stored as.
    fn cell(&self, i: usize) -> Option<&'a Value> {
        if i >= self.len {
            return None;
        }
        self.cells.get(wrapped(self.head, i, self.cells.len()))
    }

    /// Item `i` from the front.
    pub(crate) fn item(&self, i: usize) -> Option<&'a Value> {
        match self.cell(i)? {
            Value::Data(d) => d.fields.first(),
            _ => None,
        }
    }

    /// The items, front to back.
    pub(crate) fn items(self) -> impl DoubleEndedIterator<Item = &'a Value> {
        (0..self.len).filter_map(move |i| self.item(i))
    }
}

/// The `Deque` receiver `a[0]`, to read.
fn ring(a: &[Value]) -> Eval<Ring<'_>> {
    if let Value::Data(d) = arg(a, 0)?
        && let Some(r) = Ring::of(d)
    {
        return Ok(r);
    }
    internal("a `Deque` member of a value that is no `Deque`")
}

/// The parts of a `Deque`, to change.
struct RingMut<'a> {
    ring: &'a mut Counted<Vec<Value>>,
    head: usize,
    len: usize,
    /// Where `head` and `len` are written back.
    ends: [&'a mut Value; 2],
}

/// The receiver `a[0]`, its record this owner's alone; its ring may still
/// be shared.
fn ring_mut(a: &mut [Value]) -> Eval<RingMut<'_>> {
    if let Value::Data(d) = receiver(a)?
        && let [Value::List(ring), head, len] = d.write().fields.as_mut_slice()
        && let (Some(h), Some(n)) = (index(head), index(len))
    {
        return Ok(RingMut {
            ring,
            head: h,
            len: n,
            ends: [head, len],
        });
    }
    internal("a `Deque` member of a value that is no `Deque`")
}

impl RingMut<'_> {
    /// Makes the ring this owner's alone, with room for `more` items
    /// besides those it has. One that is shared, or too short, is replaced
    /// by a new one, the items from cell 0 on: copied from a shared ring,
    /// moved from one with one owner.
    fn rebuild(&mut self, more: usize, none: &Value) {
        let (cap, need) = (self.ring.len(), self.len.saturating_add(more));
        let sole = self.ring.sole();
        if sole && need <= cap {
            return;
        }
        let room = if more > 0 {
            need.max(self.len.saturating_mul(2)).max(LEAST)
        } else {
            need
        };
        let mut cells = Vec::with_capacity(room);
        let at = |i| wrapped(self.head, i, cap);
        if sole {
            let old = self.ring.write();
            cells.extend((0..self.len).filter_map(|i| {
                let cell = old.get_mut(at(i))?;
                Some(std::mem::replace(cell, none.clone()))
            }));
        } else {
            crate::probe::copied();
            cells.extend((0..self.len).filter_map(|i| self.ring.get(at(i)).cloned()));
        }
        cells.resize(room, none.clone());
        *self.ring = Counted::new(cells);
        self.head = 0;
    }

    /// Puts `x` in cell `at` of a ring this owner has alone, and gives what
    /// was there.
    fn swap(&mut self, at: usize, x: Value) -> Eval<Value> {
        match self.ring.write().get_mut(at) {
            Some(cell) => Ok(std::mem::replace(cell, x)),
            None => internal("a cell past the end of a `Deque`"),
        }
    }

    fn push(&mut self, end: End, some: Value, none: &Value) -> Eval<()> {
        self.rebuild(1, none);
        let cap = self.ring.len();
        let at = match end {
            End::Front => {
                self.head = self.head.checked_sub(1).unwrap_or(cap.saturating_sub(1));
                self.head
            }
            End::Back => wrapped(self.head, self.len, cap),
        };
        self.swap(at, some)?;
        self.len += 1;
        self.store();
        Ok(())
    }

    /// Takes the item at `end`; the value has one.
    fn pop(&mut self, end: End, none: &Value) -> Eval<Value> {
        self.rebuild(0, none);
        let cap = self.ring.len();
        self.len = self.len.saturating_sub(1);
        let at = match end {
            End::Front => {
                let at = self.head;
                self.head = wrapped(at, 1, cap);
                at
            }
            End::Back => wrapped(self.head, self.len, cap),
        };
        let some = self.swap(at, none.clone())?;
        self.store();
        Ok(some)
    }

    fn store(&mut self) {
        let [head, len] = &mut self.ends;
        **head = size(self.head);
        **len = size(self.len);
    }
}

fn push(i: &Interp<'_>, a: &mut [Value], end: End) -> Eval<Value> {
    let some = i.option(Some(arg(a, 1)?.clone()));
    ring_mut(a)?.push(end, some, &i.option(None))?;
    Ok(Value::Unit)
}

fn pop(i: &Interp<'_>, a: &mut [Value], end: End) -> Eval<Value> {
    let none = i.option(None);
    if ring(a)?.len == 0 {
        return Ok(none);
    }
    ring_mut(a)?.pop(end, &none)
}

// ---- `Heap` ----

/// The `Heap` of `items`, in the order they leave.
fn new_heap(i: &Interp<'_>, items: Ordered<Value>) -> Eval<Value> {
    let Some(ty) = i.prog().std_type(HEAP) else {
        return internal("a program without `collections.Heap`");
    };
    let fields = vec![Value::TreeSet(Counted::new(items))];
    Ok(Value::built(ty, i.made_targs(), None, fields))
}

/// The tree of `Heap` `a[0]`, to read.
fn tree(a: &[Value]) -> Eval<&Value> {
    if let Value::Data(d) = arg(a, 0)?
        && let Some(tree) = d.fields.first()
    {
        return Ok(tree);
    }
    internal("a `Heap` member of a value that is no `Heap`")
}

/// The items of `Heap` `a[0]`, to read.
fn heap(a: &[Value]) -> Eval<&Ordered<Value>> {
    match tree(a)? {
        Value::TreeSet(items) => Ok(items),
        _ => internal("a `Heap` whose field is no tree of items"),
    }
}

/// The items of `Heap` `a[0]`, to change: copied first when shared.
fn heap_mut(a: &mut [Value]) -> Eval<&mut Ordered<Value>> {
    if let Value::Data(d) = receiver(a)?
        && let Some(Value::TreeSet(items)) = d.write().fields.first_mut()
    {
        return Ok(owned(items));
    }
    internal("a `Heap` member of a value that is no `Heap`")
}

/// The search comes before the heap is taken to change (LNK-15).
fn heap_push(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let x = arg(a, 1)?.clone();
    let at = upper(i, heap(a)?, &x, loc)?;
    heap_mut(a)?.insert_at(at, x);
    Ok(Value::Unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::counted::tests::always_copying;

    fn some(n: i128) -> Value {
        Value::data(1, Some(0), vec![int(n)])
    }

    fn none() -> Value {
        Value::data(1, Some(1), Vec::new())
    }

    fn ok<T>(r: Eval<T>) -> T {
        r.ok().expect("a well-formed queue")
    }

    /// A `Deque` whose ring has `cap` cells, items 0 to `len - 1` in it from
    /// cell `head` on.
    fn queue(cap: usize, head: usize, len: usize) -> [Value; 1] {
        let mut cells = vec![none(); cap];
        for i in 0..len {
            cells[wrapped(head, i, cap)] = some(i as i128);
        }
        let fields = vec![Value::list(cells), size(head), size(len)];
        [Value::data(0, None, fields)]
    }

    fn put(a: &mut [Value], end: End, n: i128) {
        ok(ok(ring_mut(a)).push(end, some(n), &none()));
    }

    fn take(a: &mut [Value], end: End) -> i128 {
        match &ok(ok(ring_mut(a)).pop(end, &none())) {
            Value::Data(d) => read(d.fields.first()).expect("an item"),
            _ => panic!("no option"),
        }
    }

    /// The items front to back, every other cell checked to be `None`.
    fn items(a: &[Value]) -> Vec<i128> {
        let r = ok(ring(a));
        let out: Vec<i128> = r.items().filter_map(|v| read(Some(v))).collect();
        assert_eq!(out.len(), r.len);
        let full = r
            .cells
            .iter()
            .filter(|c| matches!(c, Value::Data(d) if d.variant == Some(0)));
        assert_eq!(full.count(), r.len);
        out
    }

    fn cap(a: &[Value]) -> usize {
        ok(ring(a)).cells.len()
    }

    #[test]
    fn a_steady_queue_keeps_its_ring() {
        for (into, from) in [(End::Back, End::Front), (End::Front, End::Back)] {
            let mut a = queue(0, 0, 0);
            for n in 0..3 {
                put(&mut a, into, n);
            }
            assert_eq!(cap(&a), 4);
            for n in 3..10_000 {
                put(&mut a, into, n);
                assert_eq!(take(&mut a, from), n - 3);
            }
            assert_eq!(cap(&a), 4);
        }
    }

    #[test]
    fn a_ring_is_rebuilt_when_shared_or_full() {
        let check = || {
            // Each ring wraps: its last item is in cell 1.
            for (cap_was, shared) in [(6, false), (6, true), (4, false), (4, true)] {
                let start = queue(cap_was, cap_was - 2, 4);
                for end in [End::Front, End::Back] {
                    let mut a = start.clone();
                    // The start has a second owner, unless copies share nothing.
                    let mut alone = queue(cap_was, cap_was - 2, 4);
                    let q = if shared { &mut a } else { &mut alone };
                    let copied = shared && !crate::counted::copying();
                    put(q, end, 9);
                    let full = cap_was == 4;
                    assert_eq!(cap(q), if copied || full { 8 } else { 6 });
                    let want = match end {
                        End::Front => [9, 0, 1, 2, 3],
                        End::Back => [0, 1, 2, 3, 9],
                    };
                    assert_eq!(items(q), want);

                    let mut a = start.clone();
                    let mut alone = queue(cap_was, cap_was - 2, 4);
                    let q = if shared { &mut a } else { &mut alone };
                    let (left, want) = match end {
                        End::Front => ([1, 2, 3], 0),
                        End::Back => ([0, 1, 2], 3),
                    };
                    assert_eq!(take(q, end), want);
                    assert_eq!(cap(q), if copied { 4 } else { cap_was });
                    assert_eq!(items(q), left);
                }
                assert_eq!(items(&start), [0, 1, 2, 3]);
            }
        };
        check();
        always_copying(check);
    }
}
