//! Lazy sequences (DOC-SPEC 7, "Iteration"; DOC-SPEC 15, "Sequences";
//! design note 032).
//!
//! A `Seq` is a reference-counted tree of source and adapter nodes,
//! never changed once built: an adapter makes a new node over the old
//! one and runs nothing. A traversal builds one [`Cursor`] from the tree
//! and pulls items from it one at a time, so it starts at the beginning
//! every time (rule 4) and pulls only as many items as its consumer asks
//! for. Building a cursor and pulling an item both count in the
//! evaluator's depth, so a very long chain of adapters ends its test
//! rather than the host stack.

use crate::counted::Counted;
use crate::eval::{Eval, Interp, internal, trap};
use crate::natives::collections::{self, Table};
use crate::natives::lru::Cache;
use crate::natives::queues::Ring;
use crate::natives::sorted;
use crate::ordered::{Ordered, Pos};
use crate::table::HashTable;
use crate::value::{Data, Value};
use agl_ir::{IntTy, Loc, OrdBy, TypeId};
use std::sync::Arc;

/// A node of a sequence's tree. Each `src`, `more` and `other` is a
/// [`Value::Seq`]; each `f` is a function value.
#[derive(Debug)]
pub(crate) enum SeqNode {
    Empty,
    /// `from, from + 1, …, to - 1`.
    Range {
        from: i128,
        to: i128,
    },
    /// `start, start + 1, …`, unbounded.
    CountFrom(i128),
    /// `item, item, …`, unbounded.
    Repeat(Value),
    /// The entries of `tree`, a [`Value::TreeMap`] or [`Value::TreeSet`], from key
    /// `low` to before key `high`, in the order `ord` it is sorted by. The
    /// bounds are searched for when a walk first pulls (design 961).
    Between {
        tree: Value,
        low: Value,
        high: Value,
        ord: OrdBy,
    },
    Unfold {
        start: Value,
        step: Value,
    },
    /// The items of a `List`, `Set`, `collections.Deque` or `Heap` (as its
    /// tree), the `(key, value)` pairs of a `Map` or `collections.Lru`, or
    /// the `(id, item)` pairs of a `collections.Slots`, as the value was
    /// when `seq()` was called.
    Items(Value),
    Map {
        src: Value,
        f: Value,
    },
    Filter {
        src: Value,
        f: Value,
    },
    FilterMap {
        src: Value,
        f: Value,
    },
    FlatMap {
        src: Value,
        f: Value,
    },
    Limit {
        src: Value,
        count: usize,
    },
    Skip {
        src: Value,
        count: usize,
    },
    KeepWhile {
        src: Value,
        f: Value,
    },
    SkipWhile {
        src: Value,
        f: Value,
    },
    Chain {
        src: Value,
        more: Value,
    },
    Zip {
        src: Value,
        other: Value,
    },
    Enumerate {
        src: Value,
    },
    Chunks {
        src: Value,
        size: usize,
    },
    /// The rest of a sequence after `split_first`: a snapshot of the
    /// cursor, copied by every traversal.
    Resume(Box<Cursor>),
}

impl SeqNode {
    /// Moves the values this node holds onto `work`, for a drop that does
    /// not recurse.
    pub(crate) fn take_values(&mut self, work: &mut Vec<Value>) {
        let node = std::mem::replace(self, SeqNode::Empty);
        match node {
            SeqNode::Empty | SeqNode::Range { .. } | SeqNode::CountFrom(_) => {}
            SeqNode::Resume(c) => c.take_values(work),
            SeqNode::Repeat(v) | SeqNode::Items(v) => work.push(v),
            SeqNode::Between {
                tree, low, high, ..
            } => work.extend([tree, low, high]),
            SeqNode::Unfold { start: a, step: b }
            | SeqNode::Map { src: a, f: b }
            | SeqNode::Filter { src: a, f: b }
            | SeqNode::FilterMap { src: a, f: b }
            | SeqNode::FlatMap { src: a, f: b }
            | SeqNode::KeepWhile { src: a, f: b }
            | SeqNode::SkipWhile { src: a, f: b }
            | SeqNode::Chain { src: a, more: b }
            | SeqNode::Zip { src: a, other: b } => {
                work.push(a);
                work.push(b);
            }
            SeqNode::Limit { src, .. }
            | SeqNode::Skip { src, .. }
            | SeqNode::Enumerate { src }
            | SeqNode::Chunks { src, .. } => work.push(src),
        }
    }
}

/// The sequences a chain cursor has still to come: segments of shared
/// lists, each with the index of its next item, the front segment last. A
/// snapshot of the cursor (`split_first`) shares them, so it copies no
/// sequence however long the chain (IN-G3); a chain that comes next pushes
/// its own queue's segments, so joining it copies none either. A popped
/// sequence stays in its segment's list until the whole segment is
/// popped or every sharer drops it.
#[derive(Clone, Debug)]
pub(crate) struct Queue {
    segments: Vec<(Counted<Vec<Value>>, usize)>,
}

impl Queue {
    /// A queue of `items`, in order: the one place a queue copies
    /// sequences, which the work probe counts.
    fn new(items: Vec<Value>) -> Queue {
        crate::probe::queued(items.len());
        let mut q = Queue {
            segments: Vec::new(),
        };
        q.push_segment(Counted::new(items), 0);
        q
    }

    fn push_segment(&mut self, items: Counted<Vec<Value>>, next: usize) {
        if next < items.len() {
            self.segments.push((items, next));
        }
    }

    /// The next sequence, taking it off the queue.
    fn pop_front(&mut self) -> Option<Value> {
        let (items, next) = self.segments.last_mut()?;
        let v = items.get(*next).cloned();
        *next += 1;
        if *next >= items.len() {
            self.segments.pop();
        }
        v
    }

    /// Puts all of `front` ahead of what is left.
    fn push_front(&mut self, front: Queue) {
        for (items, next) in front.segments {
            self.push_segment(items, next);
        }
    }
}

/// The state of one traversal: a tree that mirrors the nodes it reads.
#[derive(Clone, Debug)]
pub(crate) enum Cursor {
    Done,
    Range {
        next: i128,
        to: i128,
    },
    Count(i128),
    Repeat(Value),
    Unfold {
        state: Value,
        step: Value,
    },
    Items {
        items: Counted<Vec<Value>>,
        at: usize,
    },
    /// The items of a `Set` from slot `at` on.
    SetItems {
        items: Counted<HashTable<Value>>,
        at: usize,
    },
    /// The entries of a `Map` from slot `at` on.
    MapEntries {
        entries: Counted<HashTable<(Value, Value)>>,
        at: usize,
    },
    /// `left` items of a sorted type from `at`.
    TreeItems {
        items: Counted<Ordered<Value>>,
        at: Pos,
        left: usize,
    },
    /// `left` entries of a sorted type from `at`.
    TreeEntries {
        entries: Counted<Ordered<(Value, Value)>>,
        at: Pos,
        left: usize,
    },
    /// A [`SeqNode::Between`] not pulled from yet; the first pull makes it
    /// one of the two above.
    Between {
        tree: Value,
        low: Value,
        high: Value,
        ord: OrdBy,
    },
    /// A `collections.Slots`, walked along its chain of live entries: the
    /// slot of the next item, and the type of the ids it gives.
    Slots {
        table: Counted<Data>,
        at: i128,
        id: TypeId,
    },
    /// A `collections.Deque`, and how many of its items were given.
    Deque {
        queue: Counted<Data>,
        at: usize,
    },
    /// A `collections.Lru`, walked from the entry used longest ago: the
    /// slot of the next one.
    Lru {
        cache: Counted<Data>,
        at: i128,
    },
    Map {
        src: Box<Cursor>,
        f: Value,
    },
    Filter {
        src: Box<Cursor>,
        f: Value,
    },
    FilterMap {
        src: Box<Cursor>,
        f: Value,
    },
    FlatMap {
        src: Box<Cursor>,
        f: Value,
        inner: Option<Box<Cursor>>,
    },
    Limit {
        src: Box<Cursor>,
        left: usize,
    },
    Skip {
        src: Box<Cursor>,
        left: usize,
    },
    KeepWhile {
        src: Box<Cursor>,
        f: Value,
    },
    SkipWhile {
        src: Box<Cursor>,
        f: Value,
        skipping: bool,
    },
    /// The sequences still to come, each built into a cursor only once
    /// `src` ends. A chain of chains is one cursor with a longer queue, so
    /// a pull costs the same however deep the chains nest (IN-G1).
    Chain {
        src: Box<Cursor>,
        more: Queue,
    },
    Zip {
        src: Box<Cursor>,
        other: Box<Cursor>,
    },
    Enumerate {
        src: Box<Cursor>,
        index: usize,
    },
    Chunks {
        src: Box<Cursor>,
        size: usize,
    },
}

impl Cursor {
    /// Moves the values this cursor and every cursor under it hold onto
    /// `work`, walking the boxes with a stack, so a deep snapshot (a
    /// `Resume` inside a `Resume`, …) drops without recursion.
    pub(crate) fn take_values(self: Box<Self>, work: &mut Vec<Value>) {
        let mut stack = vec![self];
        while let Some(mut c) = stack.pop() {
            match std::mem::replace(&mut *c, Cursor::Done) {
                Cursor::Done | Cursor::Range { .. } | Cursor::Count(_) => {}
                Cursor::Repeat(v) => work.push(v),
                Cursor::Unfold { state, step } => {
                    work.push(state);
                    work.push(step);
                }
                Cursor::Items { items, .. } => work.push(Value::List(items)),
                Cursor::SetItems { items, .. } => work.push(Value::Set(items)),
                Cursor::MapEntries { entries, .. } => work.push(Value::Map(entries)),
                Cursor::TreeItems { items, .. } => work.push(Value::TreeSet(items)),
                Cursor::TreeEntries { entries, .. } => work.push(Value::TreeMap(entries)),
                Cursor::Between {
                    tree, low, high, ..
                } => work.extend([tree, low, high]),
                Cursor::Slots { table: d, .. }
                | Cursor::Deque { queue: d, .. }
                | Cursor::Lru { cache: d, .. } => {
                    work.push(Value::Data(d));
                }
                Cursor::Map { src, f }
                | Cursor::Filter { src, f }
                | Cursor::FilterMap { src, f }
                | Cursor::KeepWhile { src, f }
                | Cursor::SkipWhile { src, f, .. } => {
                    work.push(f);
                    stack.push(src);
                }
                Cursor::FlatMap { src, f, inner } => {
                    work.push(f);
                    stack.push(src);
                    stack.extend(inner);
                }
                Cursor::Limit { src, .. }
                | Cursor::Skip { src, .. }
                | Cursor::Enumerate { src, .. }
                | Cursor::Chunks { src, .. } => stack.push(src),
                Cursor::Chain { src, more } => {
                    work.extend(
                        more.segments
                            .into_iter()
                            .map(|(items, _)| Value::List(items)),
                    );
                    stack.push(src);
                }
                Cursor::Zip { src, other } => {
                    stack.push(src);
                    stack.push(other);
                }
            }
        }
    }
}

impl Interp<'_> {
    /// A new traversal of sequence `seq` from its start.
    pub(crate) fn cursor(&mut self, seq: &Value, loc: Loc) -> Eval<Cursor> {
        let Value::Seq(node) = seq else {
            return internal("a sequence that is no Seq");
        };
        self.enter(loc)?;
        self.cursor_of(node, loc)
    }

    fn cursor_of(&mut self, node: &SeqNode, loc: Loc) -> Eval<Cursor> {
        let sub = |i: &mut Self, v: &Value| i.cursor(v, loc).map(Box::new);
        Ok(match node {
            SeqNode::Empty => Cursor::Done,
            SeqNode::Range { from, to } => Cursor::Range {
                next: *from,
                to: *to,
            },
            SeqNode::CountFrom(n) => Cursor::Count(*n),
            SeqNode::Repeat(v) => Cursor::Repeat(v.clone()),
            SeqNode::Between {
                tree,
                low,
                high,
                ord,
            } => Cursor::Between {
                tree: tree.clone(),
                low: low.clone(),
                high: high.clone(),
                ord: *ord,
            },
            SeqNode::Unfold { start, step } => Cursor::Unfold {
                state: start.clone(),
                step: step.clone(),
            },
            SeqNode::Items(v) => match v {
                Value::List(xs) => Cursor::Items {
                    items: xs.clone(),
                    at: 0,
                },
                Value::Set(items) => Cursor::SetItems {
                    items: items.clone(),
                    at: 0,
                },
                Value::Map(entries) => Cursor::MapEntries {
                    entries: entries.clone(),
                    at: 0,
                },
                Value::TreeSet(_) | Value::TreeMap(_) => ranks(v, 0, usize::MAX)?,
                Value::Data(d) if self.linked.deque == Some(d.ty) => Cursor::Deque {
                    queue: d.clone(),
                    at: 0,
                },
                Value::Data(d) if self.linked.lru == Some(d.ty) => match Cache::of(d) {
                    Some(c) => Cursor::Lru {
                        at: c.first(),
                        cache: d.clone(),
                    },
                    None => return internal("`seq()` of an `Lru` with other fields"),
                },
                Value::Data(d) => match (Table::of(d), self.prog().std_type(collections::ID)) {
                    (Some(t), Some(id)) => Cursor::Slots {
                        at: t.first(),
                        table: d.clone(),
                        id,
                    },
                    _ => return internal("`seq()` of a record that is no `Slots`"),
                },
                _ => return internal("`seq()` of a value that is no collection"),
            },
            SeqNode::Map { src, f } => Cursor::Map {
                src: sub(self, src)?,
                f: f.clone(),
            },
            SeqNode::Filter { src, f } => Cursor::Filter {
                src: sub(self, src)?,
                f: f.clone(),
            },
            SeqNode::FilterMap { src, f } => Cursor::FilterMap {
                src: sub(self, src)?,
                f: f.clone(),
            },
            SeqNode::FlatMap { src, f } => Cursor::FlatMap {
                src: sub(self, src)?,
                f: f.clone(),
                inner: None,
            },
            SeqNode::Limit { src, count } => Cursor::Limit {
                src: sub(self, src)?,
                left: *count,
            },
            SeqNode::Skip { src, count } => Cursor::Skip {
                src: sub(self, src)?,
                left: *count,
            },
            SeqNode::KeepWhile { src, f } => Cursor::KeepWhile {
                src: sub(self, src)?,
                f: f.clone(),
            },
            SeqNode::SkipWhile { src, f } => Cursor::SkipWhile {
                src: sub(self, src)?,
                f: f.clone(),
                skipping: true,
            },
            SeqNode::Chain { src, more } => {
                // Down the left spine without recursion: `a.chain(b).chain(c)`
                // is one cursor over `a` with `[b, c]` to come.
                let mut queue = vec![more.clone()];
                let mut first = src;
                while let Value::Seq(n) = first
                    && let SeqNode::Chain { src, more } = &**n
                {
                    queue.push(more.clone());
                    first = src;
                }
                queue.reverse();
                Cursor::Chain {
                    src: sub(self, first)?,
                    more: Queue::new(queue),
                }
            }
            SeqNode::Zip { src, other } => Cursor::Zip {
                src: sub(self, src)?,
                other: sub(self, other)?,
            },
            SeqNode::Enumerate { src } => Cursor::Enumerate {
                src: sub(self, src)?,
                index: 0,
            },
            SeqNode::Chunks { src, size } => Cursor::Chunks {
                src: sub(self, src)?,
                size: *size,
            },
            SeqNode::Resume(c) => (**c).clone(),
        })
    }

    /// The next item of a traversal, or `None` at its end. It pulls from
    /// the cursor's sources only what that item needs (decision SE-1):
    /// `limit` never pulls past its count, `keep_while` past its first
    /// false, `chain` from `more` before `src` ends; `zip` pulls `src`
    /// then `other`.
    pub(crate) fn next(&mut self, c: &mut Cursor, loc: Loc) -> Eval<Option<Value>> {
        self.enter(loc)?;
        crate::probe::pulled();
        let r = self.step(c, loc);
        if r.is_err() {
            *c = Cursor::Done;
        }
        r
    }

    fn step(&mut self, c: &mut Cursor, loc: Loc) -> Eval<Option<Value>> {
        match c {
            Cursor::Done => Ok(None),
            Cursor::Range { next, to } => {
                if *next >= *to {
                    return Ok(None);
                }
                let v = Value::Int(*next, IntTy::Int);
                *next += 1;
                Ok(Some(v))
            }
            Cursor::Count(n) => {
                let (_, max) = IntTy::Int.range();
                if *n > max {
                    return trap("Overflow", "the result does not fit `Int`", loc);
                }
                let v = Value::Int(*n, IntTy::Int);
                *n += 1;
                Ok(Some(v))
            }
            Cursor::Repeat(v) => Ok(Some(v.clone())),
            Cursor::Unfold { state, step } => {
                let (state, step) = (state, step.clone());
                let out = self.call_value(&step, vec![state.clone()], loc)?;
                let Some(pair) = self.unwrap_option(&out)? else {
                    *c = Cursor::Done;
                    return Ok(None);
                };
                let (item, next) = unpair(&pair)?;
                *state = next;
                Ok(Some(item))
            }
            Cursor::Items { items, at } => {
                let v = items.get(*at).cloned();
                *at += 1;
                Ok(v)
            }
            Cursor::Between {
                tree,
                low,
                high,
                ord,
            } => {
                // The order of the map or set, not of the member that
                // pulls, which may order by another.
                let outer = self.ord.replace(*ord);
                let found = sorted::ranks(self, tree, low, high, loc);
                self.ord = outer;
                let (from, to) = found?;
                *c = ranks(tree, from, to.saturating_sub(from))?;
                self.step(c, loc)
            }
            Cursor::SetItems { items, at } => Ok(items.next_slot(*at).and_then(|i| {
                *at = i + 1;
                items.at(i).cloned()
            })),
            Cursor::MapEntries { entries, at } => Ok(entries.next_slot(*at).and_then(|i| {
                *at = i + 1;
                let (k, v) = entries.at(i)?;
                Some(Value::Tuple(Arc::new(vec![k.clone(), v.clone()])))
            })),
            Cursor::TreeItems { left: 0, .. } | Cursor::TreeEntries { left: 0, .. } => Ok(None),
            Cursor::TreeItems { items, at, left } => {
                *left -= 1;
                let v = items.at(*at).cloned();
                *at = items.next_pos(*at);
                Ok(v)
            }
            Cursor::TreeEntries { entries, at, left } => {
                *left -= 1;
                let v = entries
                    .at(*at)
                    .map(|(k, v)| Value::Tuple(Arc::new(vec![k.clone(), v.clone()])));
                *at = entries.next_pos(*at);
                Ok(v)
            }
            Cursor::Slots { table, at, id } => {
                let Some(e) = Table::of(table).and_then(|t| t.entry(*at)) else {
                    return Ok(None);
                };
                let Some(item) = e.item() else {
                    return internal("a live entry of a `Slots` with no item");
                };
                let key = collections::id(*id, table.targs, *at, e.generation());
                let pair = Value::Tuple(Arc::new(vec![key, item.clone()]));
                *at = e.next();
                Ok(Some(pair))
            }
            Cursor::Deque { queue, at } => {
                let v = Ring::of(queue).and_then(|r| r.item(*at)).cloned();
                *at = at.saturating_add(1);
                Ok(v)
            }
            Cursor::Lru { cache, at } => {
                let Some(((k, v), next)) = Cache::of(cache).and_then(|c| c.used(*at)) else {
                    return Ok(None);
                };
                let pair = Value::Tuple(Arc::new(vec![k.clone(), v.clone()]));
                *at = next;
                Ok(Some(pair))
            }
            Cursor::Map { src, f } => {
                let f = f.clone();
                match self.next(src, loc)? {
                    Some(x) => Ok(Some(self.call_value(&f, vec![x], loc)?)),
                    None => Ok(None),
                }
            }
            Cursor::Filter { src, f } => {
                let f = f.clone();
                while let Some(x) = self.next(src, loc)? {
                    if self.truth_of(&f, &x, loc)? {
                        return Ok(Some(x));
                    }
                }
                Ok(None)
            }
            Cursor::FilterMap { src, f } => {
                let f = f.clone();
                while let Some(x) = self.next(src, loc)? {
                    let out = self.call_value(&f, vec![x], loc)?;
                    if let Some(y) = self.unwrap_option(&out)? {
                        return Ok(Some(y));
                    }
                }
                Ok(None)
            }
            Cursor::FlatMap { src, f, inner } => loop {
                if let Some(cur) = inner {
                    if let Some(y) = self.next(cur, loc)? {
                        return Ok(Some(y));
                    }
                    *inner = None;
                }
                let f = f.clone();
                let Some(x) = self.next(src, loc)? else {
                    return Ok(None);
                };
                let seq = self.call_value(&f, vec![x], loc)?;
                *inner = Some(Box::new(self.cursor(&seq, loc)?));
            },
            Cursor::Limit { src, left } => {
                if *left == 0 {
                    return Ok(None);
                }
                *left -= 1;
                self.next(src, loc)
            }
            Cursor::Skip { src, left } => {
                while *left > 0 {
                    *left -= 1;
                    if self.next(src, loc)?.is_none() {
                        *left = 0;
                        return Ok(None);
                    }
                }
                self.next(src, loc)
            }
            Cursor::KeepWhile { src, f } => {
                let f = f.clone();
                let Some(x) = self.next(src, loc)? else {
                    return Ok(None);
                };
                if self.truth_of(&f, &x, loc)? {
                    Ok(Some(x))
                } else {
                    *c = Cursor::Done;
                    Ok(None)
                }
            }
            Cursor::SkipWhile { src, f, skipping } => {
                let f = f.clone();
                while let Some(x) = self.next(src, loc)? {
                    if *skipping && self.truth_of(&f, &x, loc)? {
                        continue;
                    }
                    *skipping = false;
                    return Ok(Some(x));
                }
                Ok(None)
            }
            Cursor::Chain { src, more } => loop {
                if let Some(x) = self.next(src, loc)? {
                    return Ok(Some(x));
                }
                let Some(m) = more.pop_front() else {
                    return Ok(None);
                };
                // A chain that comes next joins this one's queue, so a
                // right-nested chain does not nest its cursors either.
                match self.cursor(&m, loc)? {
                    Cursor::Chain {
                        src: next,
                        more: rest,
                    } => {
                        *src = next;
                        more.push_front(rest);
                    }
                    next => **src = next,
                }
            },
            Cursor::Zip { src, other } => {
                let Some(x) = self.next(src, loc)? else {
                    return Ok(None);
                };
                let Some(y) = self.next(other, loc)? else {
                    *c = Cursor::Done;
                    return Ok(None);
                };
                Ok(Some(Value::Tuple(Arc::new(vec![x, y]))))
            }
            Cursor::Enumerate { src, index } => match self.next(src, loc)? {
                Some(x) => {
                    let i = Value::int(*index);
                    *index += 1;
                    Ok(Some(Value::Tuple(Arc::new(vec![i, x]))))
                }
                None => Ok(None),
            },
            Cursor::Chunks { src, size } => {
                let size = *size;
                let mut chunk = Vec::new();
                while chunk.len() < size {
                    match self.next(src, loc)? {
                        Some(x) => {
                            self.room_for_one(&chunk, loc)?;
                            chunk.push(x);
                        }
                        None => break,
                    }
                }
                if chunk.is_empty() {
                    *c = Cursor::Done;
                    return Ok(None);
                }
                Ok(Some(Value::list(chunk)))
            }
        }
    }

    /// Calls predicate `f` on `x`.
    pub(crate) fn truth_of(&mut self, f: &Value, x: &Value, loc: Loc) -> Eval<bool> {
        match self.call_value(f, vec![x.clone()], loc)? {
            Value::Bool(b) => Ok(b),
            _ => internal("a predicate that returned no Bool"),
        }
    }

    /// The value inside a `Some`, or `None` for `None`.
    pub(crate) fn unwrap_option(&self, v: &Value) -> Eval<Option<Value>> {
        match v {
            Value::Data(d) if d.ty == self.program().prelude.option => {
                Ok(if d.variant == Some(0) {
                    d.fields.first().cloned()
                } else {
                    None
                })
            }
            _ => internal("an `Option` that is no Option"),
        }
    }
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

/// A walk of at most `left` entries of `tree` from rank `from`; past its
/// last there is none to give.
fn ranks(tree: &Value, from: usize, left: usize) -> Eval<Cursor> {
    Ok(match tree {
        Value::TreeSet(xs) => match xs.pos(from) {
            Some(at) => Cursor::TreeItems {
                items: xs.clone(),
                at,
                left,
            },
            None => Cursor::Done,
        },
        Value::TreeMap(es) => match es.pos(from) {
            Some(at) => Cursor::TreeEntries {
                entries: es.clone(),
                at,
                left,
            },
            None => Cursor::Done,
        },
        _ => return internal("a walk over a value that is no tree"),
    })
}

/// A new sequence of node `n`.
pub(crate) fn seq(n: SeqNode) -> Value {
    Value::Seq(Arc::new(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_resume_snapshots_drop() {
        // `split_first` of a `chain` whose `more` is the rest of the last
        // one, a million times: each snapshot holds the one before.
        let mut v = seq(SeqNode::Empty);
        for _ in 0..1_000_000 {
            let c = Cursor::Chain {
                src: Box::new(Cursor::Done),
                more: Queue::new(vec![v]),
            };
            v = seq(SeqNode::Resume(Box::new(c)));
        }
        drop(v);
    }
}
