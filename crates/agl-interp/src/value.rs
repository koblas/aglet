//! Run-time values (design notes 028 and 031): acyclic trees (INV-6) whose
//! shared parts are reference counted. A write goes through
//! [`Counted::write`], so a copy never sees a change made through another,
//! and a value with one owner is updated in place (DOC-SPEC 15).

use crate::counted::{self, Counted};
use crate::hash::{full, mix, text, unordered};
use crate::natives::collections::{self, Table};
use crate::natives::lru::{self, Cache};
use crate::natives::queues::{self, Ring};
use crate::natives::sorted;
use crate::ordered::Ordered;
use crate::seq::SeqNode;
use crate::table::{Entry, HashTable};
use crate::world::WorldRef;
use agl_ir::{CodecId, FloatTy, FuncId, IntTy, OrdBy, Program, Shape, Slot, TypeArgs, TypeId};
use std::cmp::Ordering;
use std::fmt::Write;
use std::sync::{Arc, OnceLock};

#[derive(Debug, Default)]
pub(crate) enum Value {
    #[default]
    Unit,
    Bool(bool),
    Char(char),
    Int(i128, IntTy),
    Float(f64, FloatTy),
    /// Text: a view of a buffer that holds valid UTF-8.
    Str(Text),
    Bytes(Text),
    /// Never written once made; only a clone of the `Value` shares it.
    Tuple(Arc<Vec<Value>>),
    List(Counted<Vec<Value>>),
    Map(Counted<HashTable<(Value, Value)>>),
    Set(Counted<HashTable<Value>>),
    /// Entries sorted by key, no key twice: what a `SortedMap` and the
    /// index of an `Lru` hold (design 962), no value of the language.
    TreeMap(Counted<Ordered<(Value, Value)>>),
    /// Items sorted: what a `SortedSet` and a `Heap` hold, the `Heap`'s
    /// with equal items too.
    TreeSet(Counted<Ordered<Value>>),
    Data(Counted<Data>),
    Func(Callable),
    /// A lazy sequence: a node of the tree its adapters build (DOC-SPEC
    /// 15, "Sequences"), never changed once built.
    Seq(Arc<SeqNode>),
    /// The test handle `t`.
    Test,
    /// A `time.Duration`: nanoseconds, within `Int`'s range (decision
    /// SM-5).
    Duration(i128),
    /// A `time.Instant`: nanoseconds since 1970-01-01T00:00:00Z.
    Instant(i128),
    /// A capability of the simulated world (design 037).
    Cap(Arc<Cap>),
    /// A `rand.Seeded`: its SplitMix64 state, so a copy continues the
    /// same stream (design 040). A `rand.Secure` is its `Rand` capability.
    Seeded(u64),
    /// A std resource of the simulated world: a stream reader, writer or
    /// memory source, a connection or a listener (designs 044 and 048). A
    /// counted handle of its slot in `World::res`, so the release of the
    /// last copy is exact and the sweep runs its abandon action (#204).
    Res(Arc<ResId>),
    /// A channel's `Sender` or `Receiver`: a counted handle of its side,
    /// so the last copy's release is exact (design 045, IMP-20).
    Sender(Arc<crate::sched::End>),
    Receiver(Arc<crate::sched::End>),
    /// A `Task<T>`: a counted handle of its record in the scheduler.
    Task(Arc<crate::sched::TaskId>),
    /// A `task.Locked<T>`: a counted handle of its cell.
    Locked(Arc<crate::sched::CellId>),
}

/// A clone shares the storage of a collection, `Data`, tuple, `String` or
/// `Bytes`, or copies it when always copying ([`counted`]). It always
/// shares a handle, which names a thing with an identity, and a closure
/// and a sequence node, which are never written once made.
impl Clone for Value {
    #[inline]
    fn clone(&self) -> Value {
        match self {
            Value::Unit => Value::Unit,
            Value::Bool(b) => Value::Bool(*b),
            Value::Char(c) => Value::Char(*c),
            Value::Int(n, ty) => Value::Int(*n, *ty),
            Value::Float(f, ty) => Value::Float(*f, *ty),
            Value::Str(t) => Value::Str(t.clone()),
            Value::Bytes(t) => Value::Bytes(t.clone()),
            Value::Tuple(items) if counted::copying() => Value::Tuple(counted::copy_of(items)),
            Value::Tuple(items) => Value::Tuple(Arc::clone(items)),
            Value::List(items) => Value::List(items.clone()),
            Value::Map(entries) => Value::Map(entries.clone()),
            Value::Set(items) => Value::Set(items.clone()),
            Value::TreeMap(entries) => Value::TreeMap(entries.clone()),
            Value::TreeSet(items) => Value::TreeSet(items.clone()),
            Value::Data(d) => Value::Data(d.clone()),
            Value::Func(f) => Value::Func(f.clone()),
            Value::Seq(node) => Value::Seq(Arc::clone(node)),
            Value::Test => Value::Test,
            Value::Duration(ns) => Value::Duration(*ns),
            Value::Instant(ns) => Value::Instant(*ns),
            Value::Cap(c) => Value::Cap(Arc::clone(c)),
            Value::Seeded(state) => Value::Seeded(*state),
            Value::Res(h) => Value::Res(Arc::clone(h)),
            Value::Sender(h) => Value::Sender(Arc::clone(h)),
            Value::Receiver(h) => Value::Receiver(Arc::clone(h)),
            Value::Task(h) => Value::Task(Arc::clone(h)),
            Value::Locked(h) => Value::Locked(Arc::clone(h)),
        }
    }
}

/// Which capability a [`Value::Cap`] is (DOC-SPEC 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CapKind {
    Io,
    Clock,
    Fs,
    Rand,
    Env,
    Proc,
    Console,
    Log,
    Net,
    /// The authority to call C: a foreign call reads only its world.
    Foreign,
    /// A `Group`: its scope is the group's (design 045).
    Group,
}

/// A capability: the scope of the world it belongs to, and the limits its
/// value carries (DOC-SPEC 8 "Narrowing"): for an `Fs` those `dir` and
/// `add_only` made, for a `Net` or a `Proc` the names `only` allows. What
/// its type alone refuses is not here.
#[derive(Clone, Debug)]
pub(crate) struct Cap {
    pub(crate) kind: CapKind,
    pub(crate) scope: u32,
    /// The canonical path the view sees as its root, `""` for all; `None`
    /// for a view made above the root, every use of which is `Denied`.
    pub(crate) root: Option<String>,
    /// Under the real `Io`, the view `dir` made: `None` for the world
    /// (design 846).
    pub(crate) place: Option<Arc<crate::host::fs::Place>>,
    /// Whether a write may only add: a path that exists is `Exists` (NC-1).
    pub(crate) add_only: bool,
    /// The names `only` allows, `None` for every one: a `Net`'s hosts,
    /// lower case (decision NH-4), or a `Proc`'s programs (NC-4).
    pub(crate) only: Option<Arc<[String]>>,
    /// The world it acts on: the test's, or one that `t.simulated` made
    /// (DOC-SPEC 11; decision TS-R1).
    pub(crate) world: WorldRef,
}

impl Cap {
    pub(crate) fn of(kind: CapKind, scope: u32) -> Value {
        Cap::of_in(kind, scope, WorldRef::default())
    }

    /// A capability of world `world`.
    pub(crate) fn of_in(kind: CapKind, scope: u32, world: WorldRef) -> Value {
        Value::Cap(Arc::new(Cap {
            kind,
            scope,
            root: Some(String::new()),
            place: None,
            add_only: false,
            only: None,
            world,
        }))
    }

    /// Whether its `only` allows `name`, written as the list holds it.
    pub(crate) fn allows(&self, name: &str) -> bool {
        self.only
            .as_ref()
            .is_none_or(|names| names.iter().any(|n| n == name))
    }
}

/// What a function value calls.
#[derive(Clone, Debug)]
pub(crate) enum Callable {
    /// A package function.
    Named(FuncId),
    /// A constructor with fields: builds the value.
    Ctor {
        ty: TypeId,
        targs: TypeArgs,
        variant: Option<u32>,
    },
    /// A std function, indexing `Program::std`, and the order it sorts
    /// and searches by (design 034).
    Std {
        op: u32,
        ord: Option<OrdBy>,
        /// The codec of a JSON member's type argument (design 038).
        codec: Option<CodecId>,
        /// The package stream of a stream maker (#201).
        stream: Option<agl_ir::StreamImpl>,
    },
    Closure(Arc<Closure>),
    /// The body of the task `Group.lines` or `Group.chunks` starts; never
    /// seen by a program (design note 046).
    Pump(Arc<crate::natives::Pump>),
    /// The body of a task a serve loop starts (design 048).
    Served(Arc<crate::natives::Served>),
}

/// The handle of a std resource: its index in `World::res`, which keeps
/// a `Weak` of it (design 048).
#[derive(Debug)]
pub(crate) struct ResId(pub(crate) u32, pub(crate) Kind);

/// Whether a [`ResId`] is a live foreign resource's handle, whose last
/// drop the eager walk must see (design 275).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Std,
    Foreign,
}

impl Drop for ResId {
    fn drop(&mut self) {
        if self.1 == Kind::Foreign {
            crate::world::FOREIGN_DROPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// A closure: its lambda and the values it captured when it was made.
#[derive(Debug)]
pub(crate) struct Closure {
    pub(crate) lambda: u32,
    pub(crate) captured: Vec<(Slot, Value)>,
    /// The captures a scoped literal takes (NS-9): moved into the frame
    /// of its first call, so the closure keeps no handle once its body
    /// has given them away.
    pub(crate) taken: std::sync::Mutex<Vec<(Slot, Value)>>,
}

/// The storage of a `String` or `Bytes` value: a counted buffer and the
/// range of it the value is (DOC-SPEC 15, "Copies"). A slice is a view of
/// the same buffer; [`Text::compact`] copies. When always copying
/// ([`counted`]) no value shares a buffer: a clone, a slice and a buffer
/// that comes from or goes to another owner are copies.
#[derive(Debug)]
pub(crate) struct Text {
    buf: Arc<[u8]>,
    start: usize,
    end: usize,
    /// The scalar index of a buffer longer than a block that is not all
    /// ASCII, built on the first scalar question and shared by its views
    /// (SR-F1). `None` for any other buffer: a longer one is ASCII, so a
    /// scalar index is a byte index, and a shorter one is walked. Chosen
    /// once, when the buffer is made, and kept by its views; one word, so
    /// a `Value` is no larger than before.
    marks: Option<Arc<OnceLock<Marks>>>,
}

/// The bytes a block of the scalar index covers.
const BLOCK: usize = 256;

/// A scalar index of a buffer: entry `j` counts the scalars that start
/// in its first `j * BLOCK` bytes, so a byte offset's scalar index, or a
/// scalar's byte offset, is one look-up and a walk of at most a block.
///
/// It counts lead bytes, not `chars`: a `String` can be a view of part of
/// a `Bytes` buffer (`Bytes.to_string`), whose other bytes need not be
/// UTF-8. In a valid range that starts at a scalar boundary, the lead
/// bytes are exactly the scalars.
#[derive(Debug)]
struct Marks(Box<[usize]>);

/// Whether `b` starts a scalar: it is no UTF-8 continuation byte.
fn is_lead(b: u8) -> bool {
    b & 0xC0 != 0x80
}

fn leads(bytes: &[u8]) -> usize {
    bytes.iter().filter(|b| is_lead(**b)).count()
}

/// The scalars that start before byte `at` of `buf`; `m` is its index,
/// or `None` for a buffer at most a block long.
fn rank(m: Option<&Marks>, buf: &[u8], at: usize) -> usize {
    let at = at.min(buf.len());
    let j = if m.is_some() { at / BLOCK } else { 0 };
    let before = m.and_then(|m| m.0.get(j).copied()).unwrap_or_default();
    before + leads(buf.get(j * BLOCK..at).unwrap_or_default())
}

/// The byte offset in `buf` of the scalar with `n` scalars before it, or
/// `buf.len()` when there is none; `m` as for [`rank`].
fn select(m: Option<&Marks>, buf: &[u8], n: usize) -> usize {
    // The last block that starts with at most `n` scalars before it holds
    // scalar `n`, if any block does.
    let j = m.map_or(0, |m| m.0.partition_point(|&c| c <= n).saturating_sub(1));
    let mut seen = m.and_then(|m| m.0.get(j).copied()).unwrap_or_default();
    let from = j * BLOCK;
    for (k, b) in buf.get(from..).unwrap_or_default().iter().enumerate() {
        if is_lead(*b) {
            if seen == n {
                return from + k;
            }
            seen += 1;
        }
    }
    buf.len()
}

impl Marks {
    fn of(buf: &[u8]) -> Marks {
        let mut counts = Vec::with_capacity(buf.len() / BLOCK + 1);
        let mut n = 0;
        counts.push(0);
        for block in buf.chunks(BLOCK) {
            n += leads(block);
            counts.push(n);
        }
        Marks(counts.into_boxed_slice())
    }
}

impl Clone for Text {
    #[inline]
    fn clone(&self) -> Text {
        if counted::copying() {
            return self.copy(self.start, self.end);
        }
        Text {
            buf: Arc::clone(&self.buf),
            start: self.start,
            end: self.end,
            marks: self.marks.clone(),
        }
    }
}

impl Text {
    pub(crate) fn new(bytes: Vec<u8>) -> Text {
        Text::whole(Arc::from(bytes))
    }

    pub(crate) fn from_str(s: &str) -> Text {
        Text::whole(Arc::from(s.as_bytes()))
    }

    /// A value over all of `buf`, sharing it with whoever else holds it.
    pub(crate) fn of(buf: Arc<[u8]>) -> Text {
        if counted::copying() {
            counted::copied();
            return Text::whole(Arc::from(&*buf));
        }
        Text::whole(buf)
    }

    /// Bytes `from..to` of the buffer in one of their own: what always
    /// copying gives where a view would share it.
    #[cold]
    #[inline(never)]
    fn copy(&self, from: usize, to: usize) -> Text {
        if Arc::strong_count(&self.buf) > 1 {
            counted::missed();
        }
        counted::copied();
        Text::whole(Arc::from(self.buf.get(from..to).unwrap_or_default()))
    }

    fn whole(buf: Arc<[u8]>) -> Text {
        Text {
            marks: (buf.len() > BLOCK && !buf.is_ascii()).then(|| Arc::new(OnceLock::new())),
            start: 0,
            end: buf.len(),
            buf,
        }
    }

    /// Whether every byte of the buffer is ASCII: then `String` indexes
    /// are byte indexes, and a scalar count is the length.
    #[cfg(test)]
    pub(crate) fn is_ascii(&self) -> bool {
        self.marks.is_none() && self.buf.is_ascii()
    }

    /// `None` for a long ASCII buffer, whose scalar indexes are byte
    /// indexes; else its scalar index, if it is long enough to have one.
    fn marks(&self) -> Option<Option<&Marks>> {
        match &self.marks {
            Some(m) => Some(Some(m.get_or_init(|| Marks::of(&self.buf)))),
            None if self.buf.len() <= BLOCK => Some(None),
            None => None,
        }
    }

    /// The scalars of a `String`: its length (SR-F1).
    pub(crate) fn scalar_len(&self) -> usize {
        match self.marks() {
            None => self.end - self.start,
            Some(m) => rank(m, &self.buf, self.end).saturating_sub(rank(m, &self.buf, self.start)),
        }
    }

    /// The byte offset in a `String` of scalar `n`, or its byte length
    /// when it has no scalar `n`.
    pub(crate) fn scalar_byte(&self, n: usize) -> usize {
        let len = self.end - self.start;
        let Some(m) = self.marks() else {
            return n.min(len);
        };
        match rank(m, &self.buf, self.start).checked_add(n) {
            Some(at) => select(m, &self.buf, at).clamp(self.start, self.end) - self.start,
            None => len,
        }
    }

    /// The scalar index in a `String` of byte offset `b`, a scalar
    /// boundary.
    pub(crate) fn byte_scalar(&self, b: usize) -> usize {
        let b = b.min(self.end - self.start);
        match self.marks() {
            None => b,
            Some(m) => {
                rank(m, &self.buf, self.start + b).saturating_sub(rank(m, &self.buf, self.start))
            }
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.buf.get(self.start..self.end).unwrap_or_default()
    }

    /// Its bytes as a buffer of their own: the value's buffer, shared,
    /// when the value is all of it; else a copy of its range.
    pub(crate) fn to_shared(&self) -> Arc<[u8]> {
        if counted::copying() {
            self.copy(self.start, self.end).buf
        } else if self.start == 0 && self.end == self.buf.len() {
            Arc::clone(&self.buf)
        } else {
            Arc::from(self.bytes())
        }
    }

    /// The text of a `String`. Every `Str` is built from valid UTF-8 cut at
    /// scalar boundaries, so the check never fails on a value the
    /// interpreter made.
    pub(crate) fn str(&self) -> &str {
        std::str::from_utf8(self.bytes()).unwrap_or_default()
    }

    /// The view of bytes `from..to` of this value, clamped to it.
    pub(crate) fn view(&self, from: usize, to: usize) -> Text {
        let len = self.end - self.start;
        let from = from.min(len);
        let to = to.clamp(from, len);
        if counted::copying() {
            return self.copy(self.start + from, self.start + to);
        }
        Text {
            buf: Arc::clone(&self.buf),
            start: self.start + from,
            end: self.start + to,
            marks: self.marks.clone(),
        }
    }

    /// A copy whose buffer is exactly its own size.
    pub(crate) fn compact(&self) -> Text {
        Text::new(self.bytes().to_vec())
    }

    /// Whether the view covers less than its whole buffer.
    #[cfg(test)]
    pub(crate) fn is_view(&self) -> bool {
        self.end - self.start < self.buf.len()
    }

    #[cfg(test)]
    pub(crate) fn shares(&self, other: &Text) -> bool {
        Arc::ptr_eq(&self.buf, &other.buf)
    }
}

/// A record, newtype or variant value.
#[derive(Clone, Debug)]
pub(crate) struct Data {
    pub(crate) ty: TypeId,
    /// The type arguments it was built with: with `ty`, the member of an
    /// error union it is (design 034). 0 for none, or not known.
    pub(crate) targs: TypeArgs,
    pub(crate) variant: Option<u32>,
    pub(crate) fields: Vec<Value>,
    /// The return trace, on a `Result`'s `Err` only (design 054). Not a
    /// field: nothing that compares, prints or encodes a value reads it.
    pub(crate) trace: Option<Counted<crate::trace::Trace>>,
}

/// Dropping a value walks it with a worklist: a value nested a million
/// deep would otherwise overflow the host stack in the default drop.
/// A value that cannot hold another one returns at once, so the walk
/// stays out of the many small drops a call-heavy loop makes.
impl Drop for Value {
    #[inline]
    fn drop(&mut self) {
        if holds_values(self) {
            drop_nested(self);
        }
    }
}

/// Whether `v` is a variant [`take_children`] takes values from.
fn holds_values(v: &Value) -> bool {
    matches!(
        v,
        Value::Tuple(_)
            | Value::List(_)
            | Value::Set(_)
            | Value::Map(_)
            | Value::TreeSet(_)
            | Value::TreeMap(_)
            | Value::Data(_)
            | Value::Func(Callable::Closure(_))
            | Value::Seq(_)
    )
}

/// The worklist walk, apart from [`Drop::drop`] so that its `Vec` adds
/// nothing to the frame of a function the drop is inlined into.
#[inline(never)]
fn drop_nested(v: &mut Value) {
    let mut work = Vec::new();
    take_children(v, &mut work);
    while let Some(mut v) = work.pop() {
        take_children(&mut v, &mut work);
    }
}

/// Moves the children of `v` onto `work` when `v` holds the only
/// reference to them; a shared child is left for its last owner.
fn take_children(v: &mut Value, work: &mut Vec<Value>) {
    match v {
        Value::Tuple(items) => {
            if let Some(items) = Arc::get_mut(items) {
                work.append(items);
            }
        }
        Value::List(items) => {
            if let Some(items) = items.get_mut() {
                work.append(items);
            }
        }
        Value::Set(items) => {
            if let Some(items) = items.get_mut() {
                work.extend(std::mem::take(items).into_items());
            }
        }
        Value::TreeSet(items) => {
            if let Some(items) = items.get_mut() {
                work.extend(std::mem::take(items).into_items());
            }
        }
        Value::Map(entries) => {
            if let Some(entries) = entries.get_mut() {
                let es = std::mem::take(entries).into_items();
                work.extend(es.flat_map(|(k, v)| [k, v]));
            }
        }
        Value::TreeMap(entries) => {
            if let Some(entries) = entries.get_mut() {
                let es = std::mem::take(entries).into_items();
                work.extend(es.flat_map(|(k, v)| [k, v]));
            }
        }
        Value::Data(d) => {
            if let Some(d) = d.get_mut() {
                work.append(&mut d.fields);
            }
        }
        Value::Func(Callable::Closure(c)) => {
            if let Some(c) = Arc::get_mut(c) {
                work.extend(c.captured.drain(..).map(|(_, v)| v));
                if let Ok(taken) = c.taken.get_mut() {
                    work.extend(taken.drain(..).map(|(_, v)| v));
                }
            }
        }
        Value::Seq(node) => {
            if let Some(node) = Arc::get_mut(node) {
                node.take_values(work);
            }
        }
        // A variant added above is added to `holds_values` too.
        _ => {}
    }
}

impl Value {
    pub(crate) fn data(ty: TypeId, variant: Option<u32>, fields: Vec<Value>) -> Value {
        Value::built(ty, 0, variant, fields)
    }

    /// A value of `ty` built with type arguments `targs`.
    pub(crate) fn built(
        ty: TypeId,
        targs: TypeArgs,
        variant: Option<u32>,
        fields: Vec<Value>,
    ) -> Value {
        Value::Data(Counted::new(Data {
            ty,
            targs,
            variant,
            fields,
            trace: None,
        }))
    }

    pub(crate) fn string(s: &str) -> Value {
        Value::Str(Text::from_str(s))
    }

    pub(crate) fn list(items: Vec<Value>) -> Value {
        Value::List(Counted::new(items))
    }

    /// A `Natural` or other `Int` result.
    pub(crate) fn int(n: usize) -> Value {
        Value::Int(i128::try_from(n).unwrap_or(i128::MAX), IntTy::Int)
    }
}

/// The name a value of `d` is matched and printed by: its variant's, or
/// its type's.
pub(crate) fn data_name<'p>(prog: &'p Program, d: &Data) -> &'p str {
    let Some(info) = prog.types.get(d.ty as usize) else {
        return "?";
    };
    match (&info.shape, d.variant) {
        (Shape::Sum(vs), Some(v)) => vs.get(v as usize).map_or("?", |v| v.name.as_str()),
        _ => info.name.as_str(),
    }
}

/// The field names of `d`, in declaration order.
pub(crate) fn field_names<'p>(prog: &'p Program, d: &Data) -> &'p [String] {
    const VALUE: &[String] = &[];
    let Some(info) = prog.types.get(d.ty as usize) else {
        return VALUE;
    };
    match (&info.shape, d.variant) {
        (Shape::Record(fs), _) => fs,
        (Shape::Sum(vs), Some(v)) => vs.get(v as usize).map_or(VALUE, |v| v.fields.as_slice()),
        _ => VALUE,
    }
}

/// The index of field `name` in `d`. A newtype's one field is `value`.
pub(crate) fn field_index(prog: &Program, d: &Data, name: &str) -> Option<usize> {
    let newtype = prog
        .types
        .get(d.ty as usize)
        .is_some_and(|i| matches!(i.shape, Shape::Newtype));
    if newtype {
        return (name == "value").then_some(0);
    }
    field_names(prog, d).iter().position(|f| f == name)
}

/// The program's `std.collections` types that are not compared as the
/// records they are, looked up once: a value does not say what it is.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Linked {
    pub(crate) deque: Option<TypeId>,
    pub(crate) lru: Option<TypeId>,
}

impl Linked {
    pub(crate) fn of(prog: &Program) -> Self {
        Linked {
            deque: prog.std_type(queues::DEQUE),
            lru: prog.std_type(lru::LRU),
        }
    }

    fn ring<'a>(&self, d: &'a Data) -> Option<Ring<'a>> {
        (self.deque == Some(d.ty)).then(|| Ring::of(d)).flatten()
    }

    fn cache<'a>(&self, d: &'a Data) -> Option<Cache<'a>> {
        (self.lru == Some(d.ty)).then(|| Cache::of(d)).flatten()
    }
}

/// Data equality (DOC-SPEC 4): structural, with floats compared by the
/// total order, so NaN equals NaN and `-0.0` equals `0.0`. It walks with a
/// worklist, so a deep value cannot exhaust the host stack. Two `Deque`s
/// are equal by their items, wherever their rings hold them (LNK-11), and
/// two `Lru`s by capacity and by entries in order of use (LNK-21). What it
/// calls equal [`hash`] gives one hash.
pub(crate) fn equal<'v>(a: &'v Value, b: &'v Value, linked: Linked) -> bool {
    #[cfg(test)]
    crate::probe::compare();
    let mut work = vec![(a, b)];
    while let Some((a, b)) = work.pop() {
        let same = match (a, b) {
            (Value::Unit, Value::Unit) | (Value::Test, Value::Test) => true,
            (Value::Duration(x), Value::Duration(y)) | (Value::Instant(x), Value::Instant(y)) => {
                x == y
            }
            (Value::Seeded(x), Value::Seeded(y)) => x == y,
            (Value::Bool(x), Value::Bool(y)) => x == y,
            (Value::Char(x), Value::Char(y)) => x == y,
            (Value::Int(x, _), Value::Int(y, _)) => x == y,
            (Value::Float(x, _), Value::Float(y, _)) => float_cmp(*x, *y) == Ordering::Equal,
            (Value::Str(x), Value::Str(y)) | (Value::Bytes(x), Value::Bytes(y)) => {
                x.bytes() == y.bytes()
            }
            (Value::Tuple(x), Value::Tuple(y)) => {
                if Arc::ptr_eq(x, y) {
                    true
                } else if x.len() == y.len() {
                    work.extend(x.iter().zip(y.iter()));
                    true
                } else {
                    false
                }
            }
            (Value::List(x), Value::List(y)) => {
                if x.ptr_eq(y) {
                    true
                } else if x.len() == y.len() {
                    work.extend(x.iter().zip(y.iter()));
                    true
                } else {
                    false
                }
            }
            (Value::Set(x), Value::Set(y)) => {
                x.ptr_eq(y)
                    || x.len() == y.len()
                        && match_entries(x, y, linked, |a, b, work| work.push((a, b)), &mut work)
            }
            (Value::Map(x), Value::Map(y)) => {
                let both = |a: &'v (Value, Value), b: &'v (Value, Value), work: &mut Work<'v>| {
                    work.push((&a.0, &b.0));
                    work.push((&a.1, &b.1));
                };
                x.ptr_eq(y) || x.len() == y.len() && match_entries(x, y, linked, both, &mut work)
            }
            // By the items in order: two built in different orders are cut
            // into different chunks.
            (Value::TreeSet(x), Value::TreeSet(y)) => {
                if x.ptr_eq(y) {
                    true
                } else if x.len() == y.len() {
                    work.extend(x.iter().zip(y.iter()));
                    true
                } else {
                    false
                }
            }
            (Value::TreeMap(x), Value::TreeMap(y)) => {
                if x.ptr_eq(y) {
                    true
                } else if x.len() == y.len() {
                    for ((k1, v1), (k2, v2)) in x.iter().zip(y.iter()) {
                        work.push((k1, k2));
                        work.push((v1, v2));
                    }
                    true
                } else {
                    false
                }
            }
            (Value::Data(x), Value::Data(y)) => {
                if x.ptr_eq(y) {
                    true
                } else if x.ty == y.ty
                    && same_args(x.targs, y.targs)
                    && x.variant == y.variant
                    && x.fields.len() == y.fields.len()
                {
                    if let (Some(x), Some(y)) = (linked.ring(x), linked.ring(y)) {
                        let same = x.len() == y.len();
                        if same {
                            work.extend(x.items().zip(y.items()));
                        }
                        same
                    } else if let (Some(x), Some(y)) = (linked.cache(x), linked.cache(y)) {
                        let same = x.capacity() == y.capacity() && x.len() == y.len();
                        if same {
                            for ((k1, v1), (k2, v2)) in x.items().zip(y.items()) {
                                work.push((k1, k2));
                                work.push((v1, v2));
                            }
                        }
                        same
                    } else {
                        work.extend(x.fields.iter().zip(&y.fields));
                        true
                    }
                } else {
                    false
                }
            }
            // Function values and sequences are not `Data`: never compared.
            _ => false,
        };
        if !same {
            return false;
        }
    }
    true
}

/// The pairs of values [`equal`] has still to compare.
type Work<'v> = Vec<(&'v Value, &'v Value)>;

/// Puts on `work`, by `both`, each entry of `x` with the one of `y` that
/// must equal it: the one with its hash. `false` when an entry has none.
/// Of several that share a hash, which only a chance in 2^64 makes, it
/// compares the keys here.
fn match_entries<'v, T: Entry>(
    x: &'v HashTable<T>,
    y: &'v HashTable<T>,
    linked: Linked,
    both: impl Fn(&'v T, &'v T, &mut Work<'v>),
    work: &mut Work<'v>,
) -> bool {
    x.hashed().all(|(h, a)| {
        let h = if x.seed() == y.seed() {
            h
        } else {
            full(hash(a.key(), y.seed(), linked), y.seed())
        };
        let found = y.of_hash(h);
        let b = match found.as_slice() {
            [one] => Some(*one),
            many => many
                .iter()
                .copied()
                .find(|b| equal(a.key(), b.key(), linked)),
        };
        b.is_some_and(|b| {
            both(a, b, work);
            true
        })
    })
}

/// One step of [`hash`], on a stack of the hashes begun.
enum Step<'v> {
    /// Begins the hash of the value on top.
    Of(&'v Value),
    /// Ends the top hash: a part of the one below.
    Mix,
    /// Begins the hash of a `Map`'s entry, a pair.
    Pair,
    /// Ends the top hash: an entry of the table below, whose sum it joins.
    Add,
    /// Ends the sum of a table of this many entries.
    Table(usize),
}

/// The hash of `v` under `seed` (design 962), which a table and an `Lru`
/// find their keys by: two values [`equal`] calls equal have one hash, so
/// each arm reads no more than its arm there does. A value's type arguments
/// are left out, since unknown ones equal any. The emitted `Hash` helpers
/// of `agl-llvm` give the same words. It walks with a worklist, as
/// [`equal`] does.
pub(crate) fn hash(v: &Value, seed: u64, linked: Linked) -> u64 {
    let mut work = vec![Step::Of(v)];
    let mut done: Vec<u64> = Vec::new();
    while let Some(step) = work.pop() {
        match step {
            Step::Of(v) => done.push(begin(v, seed, linked, &mut work)),
            Step::Pair => done.push(seed),
            Step::Mix | Step::Add => {
                let h = done.pop().unwrap_or(0);
                if let Some(acc) = done.last_mut() {
                    *acc = match step {
                        Step::Mix => mix(*acc, h),
                        _ => acc.wrapping_add(full(h, seed)),
                    };
                }
            }
            Step::Table(n) => {
                if let Some(sum) = done.last_mut() {
                    *sum = unordered(n, *sum, seed);
                }
            }
        }
    }
    done.pop().unwrap_or(0)
}

/// The hash of `v` before its parts, which go on `work`.
fn begin<'v>(v: &'v Value, seed: u64, linked: Linked, work: &mut Vec<Step<'v>>) -> u64 {
    fn parts<'v>(work: &mut Vec<Step<'v>>, vs: impl DoubleEndedIterator<Item = &'v Value>) {
        work.extend(vs.rev().flat_map(|v| [Step::Mix, Step::Of(v)]));
    }
    let with = |h: u64, n: usize| mix(h, n as u64);
    match v {
        Value::Duration(n) | Value::Instant(n) | Value::Int(n, _) => *n as u64,
        Value::Seeded(n) => *n,
        Value::Bool(b) => u64::from(*b),
        Value::Char(c) => u64::from(*c),
        Value::Float(f, _) => {
            if f.is_nan() {
                0x7FF8_0000_0000_0000
            } else if *f == 0.0 {
                0
            } else {
                f.to_bits()
            }
        }
        Value::Str(s) | Value::Bytes(s) => text(s.bytes(), seed),
        Value::Tuple(xs) => {
            parts(work, xs.iter());
            seed
        }
        Value::List(xs) => {
            parts(work, xs.iter());
            with(seed, xs.len())
        }
        Value::Set(xs) => {
            // Under one seed the slots hold what is added.
            if xs.seed() == seed {
                let sum = xs.hashed().fold(0u64, |sum, (h, _)| sum.wrapping_add(h));
                return unordered(xs.len(), sum, seed);
            }
            work.push(Step::Table(xs.len()));
            work.extend(xs.iter().flat_map(|x| [Step::Add, Step::Of(x)]));
            0
        }
        Value::Map(es) => {
            work.push(Step::Table(es.len()));
            for (k, v) in es.iter() {
                work.push(Step::Add);
                parts(work, [k, v].into_iter());
                work.push(Step::Pair);
            }
            0
        }
        // Only a record below holds one.
        Value::TreeSet(_) | Value::TreeMap(_) => seed,
        Value::Data(d) => {
            let h = with(seed, d.ty as usize);
            if let Some(r) = linked.ring(d) {
                parts(work, r.items());
                return with(h, r.items().count());
            }
            if let Some(c) = linked.cache(d) {
                let items: Vec<_> = c.items().collect();
                let n = items.len();
                parts(work, items.into_iter().flat_map(|(k, v)| [k, v]));
                return with(mix(h, c.capacity() as u64), n);
            }
            match d.fields.first() {
                Some(Value::TreeSet(xs)) => {
                    parts(work, xs.iter());
                    with(h, xs.len())
                }
                Some(Value::TreeMap(es)) => {
                    parts(work, es.iter().flat_map(|(k, v)| [k, v]));
                    with(h, es.len())
                }
                _ => {
                    parts(work, d.fields.iter());
                    d.variant.map_or(h, |v| mix(h, u64::from(v)))
                }
            }
        }
        // One value, or none that `equal` compares.
        _ => 0,
    }
}

/// Whether two values of one type were built with the same type
/// arguments: they differ only when both are known (design 034, DI-1), as
/// `Box<Int>([])` and `Box<String>([])` held in one error union.
pub(crate) fn same_args(a: TypeArgs, b: TypeArgs) -> bool {
    a == 0 || b == 0 || a == b
}

/// The total order on floats (DOC-SPEC 4): NaN equals itself and sorts
/// last, and `-0.0` equals `0.0`.
pub(crate) fn float_cmp(x: f64, y: f64) -> Ordering {
    match (x.is_nan(), y.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
    }
}

/// The built-in `Ord` (DOC-SPEC 6): every integer type, both float types
/// by the total order, `Char` by code point, `String` by scalar values and
/// `Bytes` by bytes.
/// `None` for any other value: its `Ord` is a package `impl`, which
/// lowering calls instead (design 034).
pub(crate) fn compare(a: &Value, b: &Value) -> Option<Ordering> {
    Some(match (a, b) {
        (Value::Int(x, _), Value::Int(y, _))
        | (Value::Duration(x), Value::Duration(y))
        | (Value::Instant(x), Value::Instant(y)) => x.cmp(y),
        (Value::Float(x, _), Value::Float(y, _)) => float_cmp(*x, *y),
        (Value::Char(x), Value::Char(y)) => x.cmp(y),
        // UTF-8 byte order is scalar-value order.
        (Value::Str(x), Value::Str(y)) | (Value::Bytes(x), Value::Bytes(y)) => {
            x.bytes().cmp(y.bytes())
        }
        _ => return None,
    })
}

/// The built-in `Show` text (DOC-SPEC 6 and 13) of an `Int`, a `Float`, a
/// `Bool`, a `Char` or a `String` (as it is) or `()`; `None` for any other
/// value.
pub(crate) fn show(v: &Value) -> Option<String> {
    Some(match v {
        Value::Unit => "()".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Char(c) => c.to_string(),
        Value::Int(n, _) => n.to_string(),
        Value::Float(f, ty) => float_text(*f, *ty),
        Value::Str(s) => s.str().to_string(),
        Value::Duration(ns) => crate::world::show_duration(*ns),
        _ => return None,
    })
}

/// How much of a value a failure report shows.
const DEBUG_CAP: usize = 1000;

/// How long the text of a value that has a `Map` or `Set` may be for a
/// report to look for the first [`DEBUG_CAP`] bytes of it: any entry may be
/// the first in order, so [`write_debug`] walks them all, and a table that
/// is shared at each of many levels has a text exponentially longer than
/// it is. Past this a report shows none of the table's entries. A built
/// program has no limit of its own (decision BK-24), but it holds the text
/// of each entry and the table's made from them, so to show more it needs
/// 2 GiB (HM-17).
const TEXT_CAP: usize = 1 << 30;

/// A value in `string.debug`'s literal syntax for a failure report: cut
/// near [`DEBUG_CAP`] bytes, ending with `…` when cut.
pub(crate) fn debug(prog: &Program, v: &Value) -> String {
    debug_guarded(prog, v, TEXT_CAP)
}

/// [`debug`] with `guard` in place of [`TEXT_CAP`].
fn debug_guarded(prog: &Program, v: &Value, guard: usize) -> String {
    let mut out = String::new();
    if !write_debug(prog, v, DEBUG_CAP, guard, &mut out) {
        out.truncate(out.floor_char_boundary(DEBUG_CAP));
        out.push('…');
    }
    out
}

/// `string.debug` (DOC-SPEC 13, "Text formats"): the whole value in
/// literal syntax, or `None` when it would pass `limit` bytes.
pub(crate) fn debug_within(prog: &Program, v: &Value, limit: usize) -> Option<String> {
    let mut out = String::new();
    write_debug(prog, v, limit, limit, &mut out).then_some(out)
}

enum Piece<'a> {
    Value(&'a Value),
    Text(&'a str),
    /// A `collections.Id`: its slot number and generation.
    Id(i128, i128),
    /// Where an entry of a table starts, or its key or itself ends.
    Mark,
    /// This many entries of a table are written, three marks each.
    Sort(usize),
}

/// Puts the texts of the last `n` entries of a `Map` or `Set` in `out` in
/// order, by the bytes of the key's text, ties by the whole entry's, with
/// `sep` between them (DOC-SPEC 13, "Order in `Map` and `Set`", rule 6).
/// `marks` ends with three for each: its start, the end of its key, and its
/// end. They go.
pub(crate) fn sort_texts(out: &mut String, marks: &mut Vec<usize>, n: usize, sep: &str) {
    let mine = marks.split_off(marks.len().saturating_sub(n.saturating_mul(3)));
    if n < 2 {
        // In order as it is; a copy at each of many levels would add up.
        return;
    }
    let Some(&base) = mine.first() else { return };
    let part = |from: usize, to: usize| out.get(from..to).unwrap_or_default();
    let mut texts: Vec<(&str, &str)> = mine
        .as_chunks()
        .0
        .iter()
        .map(|&[start, key, end]| (part(start, key), part(start, end)))
        .collect();
    texts.sort_unstable();
    let sorted = texts.iter().map(|(_, all)| *all).collect::<Vec<_>>();
    let sorted = sorted.join(sep);
    out.truncate(base);
    out.push_str(&sorted);
}

/// Pushes the text of `Slots` value `t` (decision LNK-3): its items under
/// their ids, in order, then the ids the next inserts give.
fn push_slots<'a>(work: &mut Vec<Piece<'a>>, t: Table<'a>) {
    work.push(Piece::Text("])"));
    let free: Vec<(i128, i128)> = t.free().collect();
    push_items(work, free.into_iter().map(|(s, g)| Piece::Id(s, g)));
    work.push(Piece::Text("], free: ["));
    let items: Vec<_> = t.items().collect();
    for (i, (slot, generation, item)) in items.into_iter().enumerate().rev() {
        work.push(Piece::Text(")"));
        work.push(Piece::Value(item));
        work.push(Piece::Text(", "));
        work.push(Piece::Id(slot, generation));
        work.push(Piece::Text(if i > 0 { ", (" } else { "(" }));
    }
    work.push(Piece::Text("Slots(items: ["));
}

/// Writes `v` in literal syntax: strings quoted, `Name(field: value)`,
/// `Name(value)` for one field, `(a, b)`, `[a, b]`, `Map.from([(k, v)])`,
/// `Set.from([a])`, `bytes.from_hex("0aff")` (decision SR-12). It walks
/// with a worklist, so depth costs no host stack.
///
/// `true` when `out` is the whole text, of at most `cap` bytes. Else the
/// text is longer, and `out` agrees with it for `cap + 1` bytes; or it is
/// longer than `guard`, and `out` may end where a table's entries begin.
///
/// The cut waits until the entries of a table are in order, but an entry is
/// written only until it has `cap + 1` bytes. That is enough: its key's
/// text starts it, so entries that sorting by such prefixes may put in the
/// wrong order share their first `cap + 1` bytes, and the table's text is
/// the same that far whichever comes first. An entry is cut only when the
/// tables in it are in order, so this holds at every depth.
fn write_debug(prog: &Program, v: &Value, cap: usize, guard: usize, out: &mut String) -> bool {
    let slots = prog.std_type(collections::SLOTS);
    let linked = Linked::of(prog);
    // Each record over a tree, and what its text starts with.
    let trees = [
        (queues::HEAP, "Heap.from("),
        (sorted::SORTED_MAP, "SortedMap.from("),
        (sorted::SORTED_SET, "SortedSet.from("),
    ]
    .map(|(n, open)| (prog.std_type(n), open));
    let mut work = vec![Piece::Value(v)];
    // Where in `out` the entries of the open tables are, and how many marks
    // there were when each table was opened.
    let (mut marks, mut open) = (Vec::<usize>::new(), Vec::<usize>::new());
    // The whole text has at least `long` bytes, and those of `out` up to
    // `counted` are among them.
    let (mut long, mut counted) = (0usize, 0usize);
    while let Some(p) = work.pop() {
        long = long.saturating_add(out.len().saturating_sub(counted));
        if long > guard || (open.is_empty() && out.len() > cap) {
            // Entries not yet in order are not shown.
            out.truncate(marks.first().copied().unwrap_or(out.len()));
            return false;
        }
        // The entry being written starts at the first mark after those of
        // the innermost table's finished entries.
        let entry = open.last().and_then(|&n| {
            let finished = marks.len().saturating_sub(n) / 3 * 3;
            marks.get(n + finished).copied()
        });
        let stop = entry.unwrap_or(0).saturating_add(cap);
        let enough = entry.is_some() && out.len() > stop;
        if enough {
            out.truncate(out.ceil_char_boundary(stop.saturating_add(1)));
        }
        counted = out.len();
        if enough && !matches!(p, Piece::Mark) {
            long = long.saturating_add(1);
            continue;
        }
        let v = match p {
            Piece::Mark => {
                marks.push(out.len());
                continue;
            }
            Piece::Sort(n) => {
                sort_texts(out, &mut marks, n, ", ");
                open.pop();
                counted = out.len();
                continue;
            }
            Piece::Text(s) => {
                out.push_str(s);
                continue;
            }
            Piece::Id(slot, generation) => {
                let _ = write!(out, "Id(slot: {slot}, generation: {generation})");
                continue;
            }
            Piece::Value(v) => v,
        };
        match v {
            Value::Unit => out.push_str("()"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Char(c) => out.push_str(&agl_ir::spell::char_literal(*c)),
            Value::Int(n, _) => {
                let _ = write!(out, "{n}");
            }
            Value::Float(f, ty) => out.push_str(&float_debug(*f, *ty)),
            Value::Str(s) => quote(s.str(), stop, out),
            Value::Bytes(b) => {
                out.push_str("bytes.from_hex(\"");
                for byte in b.bytes() {
                    if out.len() > stop {
                        break;
                    }
                    let _ = write!(out, "{byte:02x}");
                }
                out.push_str("\")");
            }
            Value::Tuple(items) => {
                out.push('(');
                work.push(Piece::Text(")"));
                push_items(&mut work, items.iter().map(Piece::Value));
            }
            Value::List(items) => {
                out.push('[');
                work.push(Piece::Text("]"));
                push_items(&mut work, items.iter().map(Piece::Value));
            }
            Value::Set(items) => {
                out.push_str("Set.from([");
                work.push(Piece::Text("])"));
                work.push(Piece::Sort(items.len()));
                for x in items.iter() {
                    work.extend([Piece::Mark, Piece::Mark, Piece::Value(x), Piece::Mark]);
                }
                open.push(marks.len());
            }
            Value::Map(entries) => {
                out.push_str("Map.from([");
                work.push(Piece::Text("])"));
                work.push(Piece::Sort(entries.len()));
                for (k, v) in entries.iter() {
                    work.extend([Piece::Mark, Piece::Text(")"), Piece::Value(v)]);
                    work.extend([Piece::Text(", "), Piece::Mark, Piece::Value(k)]);
                    work.extend([Piece::Text("("), Piece::Mark]);
                }
                open.push(marks.len());
            }
            // The list inside the text of the type that holds the tree.
            Value::TreeSet(items) => {
                out.push('[');
                work.push(Piece::Text("]"));
                push_items(&mut work, items.iter().map(Piece::Value));
            }
            Value::TreeMap(entries) => {
                out.push('[');
                work.push(Piece::Text("]"));
                push_pairs(&mut work, entries.iter().map(|(k, v)| (k, v)));
            }
            Value::Data(d) => {
                if let Some(t) = prog.types.get(d.ty as usize).filter(|t| t.is_capability()) {
                    let _ = write!(out, "<{}>", t.name);
                    continue;
                }
                if slots == Some(d.ty)
                    && let Some(t) = Table::of(d)
                {
                    push_slots(&mut work, t);
                    continue;
                }
                // An expression that builds it, its items in the order they
                // leave (LNK-13).
                if let Some(r) = linked.ring(d) {
                    out.push_str("Deque.from([");
                    work.push(Piece::Text("])"));
                    push_items(&mut work, r.items().map(Piece::Value));
                    continue;
                }
                if let Some((_, open)) = trees.iter().find(|(ty, _)| *ty == Some(d.ty)) {
                    out.push_str(open);
                    work.push(Piece::Text(")"));
                    work.extend(d.fields.first().map(Piece::Value));
                    continue;
                }
                // No expression builds one: its entries from the one used
                // longest ago (LNK-22).
                if let Some(c) = linked.cache(d) {
                    let _ = write!(out, "Lru(capacity: {}, entries: [", c.capacity());
                    work.push(Piece::Text("])"));
                    let pairs: Vec<_> = c.items().collect();
                    push_pairs(&mut work, pairs.into_iter());
                    continue;
                }
                out.push_str(data_name(prog, d));
                if d.fields.is_empty() {
                    continue;
                }
                out.push('(');
                work.push(Piece::Text(")"));
                let names = field_names(prog, d);
                let one = d.fields.len() == 1;
                for (i, f) in d.fields.iter().enumerate().rev() {
                    work.push(Piece::Value(f));
                    if let Some(n) = names.get(i).filter(|_| !one) {
                        work.push(Piece::Text(": "));
                        work.push(Piece::Text(n));
                    }
                    if i > 0 {
                        work.push(Piece::Text(", "));
                    }
                }
            }
            Value::Func(Callable::Named(f)) => {
                let name = prog.funcs.get(*f as usize).map_or("?", |f| f.name.as_str());
                let _ = write!(out, "<fn {name}>");
            }
            Value::Func(_) => out.push_str("<fn>"),
            Value::Seq(_) => out.push_str("<seq>"),
            Value::Res(_) => out.push_str("<resource>"),
            Value::Sender(e) => {
                let _ = write!(out, "<Sender {}>", e.chan);
            }
            Value::Receiver(e) => {
                let _ = write!(out, "<Receiver {}>", e.chan);
            }
            Value::Task(t) => {
                let _ = write!(out, "<Task {}>", t.0);
            }
            Value::Locked(c) => {
                let _ = write!(out, "<Locked {}>", c.0);
            }
            Value::Test => out.push_str("Test"),
            Value::Duration(ns) => out.push_str(&crate::world::debug_duration(*ns)),
            Value::Instant(ns) => {
                let _ = write!(
                    out,
                    "time.parse_rfc3339(\"{}\")",
                    crate::world::to_rfc3339(*ns)
                );
            }
            Value::Cap(c) => {
                let _ = write!(out, "<{:?}>", c.kind);
            }
            // The state as a seed rebuilds the same stream.
            Value::Seeded(state) => {
                let _ = write!(out, "rand.Seeded.from({})", state.cast_signed());
            }
        }
    }
    // The last piece may cross the cap too.
    out.len() <= cap
}

/// Pushes `pairs` so they pop in order, each as `(k, v)`, separated by
/// `, `.
fn push_pairs<'a>(
    work: &mut Vec<Piece<'a>>,
    pairs: impl DoubleEndedIterator<Item = (&'a Value, &'a Value)> + ExactSizeIterator,
) {
    for (i, (k, v)) in pairs.enumerate().rev() {
        work.push(Piece::Text(")"));
        work.push(Piece::Value(v));
        work.push(Piece::Text(", "));
        work.push(Piece::Value(k));
        work.push(Piece::Text(if i > 0 { ", (" } else { "(" }));
    }
}

/// Pushes `items` so they pop in order, separated by `, `.
fn push_items<'a>(work: &mut Vec<Piece<'a>>, items: impl DoubleEndedIterator<Item = Piece<'a>>) {
    let mut first = true;
    for p in items.rev() {
        if !first {
            work.push(Piece::Text(", "));
        }
        first = false;
        work.push(p);
    }
}

/// A string literal with the escapes of DOC-SPEC 1, written only until
/// `out` is longer than `stop`.
fn quote(s: &str, stop: usize, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        if out.len() > stop {
            return;
        }
        match c {
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            c => agl_ir::spell::escape(c, '"', out),
        }
    }
    out.push('"');
}

/// The shortest text that reads back as the same value, with `.0` on an
/// integral value (DOC-SPEC 13).
/// `string.debug` of a float: Show's text, or for the values with no
/// literal the expression that builds them (DOC-SPEC 13, "Text formats").
pub(crate) fn float_debug(f: f64, ty: FloatTy) -> String {
    match f {
        _ if f.is_nan() => "math.nan".into(),
        f64::INFINITY => "math.inf".into(),
        f64::NEG_INFINITY => "-math.inf".into(),
        _ => float_text(f, ty),
    }
}

pub(crate) fn float_text(f: f64, ty: FloatTy) -> String {
    // Rounded to binary32 when it was made, so the cast is exact.
    #[allow(clippy::cast_possible_truncation)]
    let (plain, exp) = match ty {
        FloatTy::Float32 => (format!("{}", f as f32), format!("{:e}", f as f32)),
        FloatTy::Float => (format!("{f}"), format!("{f:e}")),
    };
    if !f.is_finite() {
        return plain;
    }
    // Plain digits between 1e-5 and 1e17; an exponent outside, as `1.0e300`.
    let e: i32 = exp
        .split_once('e')
        .and_then(|(_, e)| e.parse().ok())
        .unwrap_or(0);
    let s = if (-5..17).contains(&e) { plain } else { exp };
    let (mantissa, exponent) = match s.split_once('e') {
        Some((m, x)) => (m.to_string(), Some(x.to_string())),
        None => (s, None),
    };
    let mantissa = if mantissa.contains('.') {
        mantissa
    } else {
        format!("{mantissa}.0")
    };
    match exponent {
        Some(x) => format!("{mantissa}e{x}"),
        None => mantissa,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::tests::keys;
    use crate::world::{Draw as _, SplitMix64};

    #[test]
    fn floats_keep_a_point_and_compare_totally() {
        assert_eq!(float_text(3.0, FloatTy::Float), "3.0");
        assert_eq!(float_text(0.1, FloatTy::Float), "0.1");
        assert_eq!(float_text(1.0e300, FloatTy::Float), "1.0e300");
        assert_eq!(float_text(f64::NEG_INFINITY, FloatTy::Float), "-inf");
        assert_eq!(float_text(2.5e-7, FloatTy::Float), "2.5e-7");
        assert_eq!(float_text(123456.0, FloatTy::Float), "123456.0");
        assert_eq!(float_text(f64::NAN, FloatTy::Float), "NaN");
        assert_eq!(float_text(0.1_f32.into(), FloatTy::Float32), "0.1");
        assert_eq!(float_debug(f64::NAN, FloatTy::Float), "math.nan");
        assert_eq!(float_debug(f64::INFINITY, FloatTy::Float), "math.inf");
        assert_eq!(
            float_debug(f64::NEG_INFINITY, FloatTy::Float32),
            "-math.inf"
        );
        assert_eq!(float_debug(2.5, FloatTy::Float), "2.5");
    }

    /// One pair for each arm of [`equal`] whose two values it calls equal
    /// though they are not made alike.
    #[test]
    fn equal_values_have_one_hash() {
        const DEQUE: TypeId = 10;
        const LRU: TypeId = 11;
        let linked = Linked {
            deque: Some(DEQUE),
            lru: Some(LRU),
        };
        let int = |n| Value::Int(n, IntTy::Int);
        let ints = |ns: &[i128]| ns.iter().map(|n| int(*n)).collect::<Vec<_>>();
        let float = |f| Value::Float(f, FloatTy::Float);
        let some = |v| Value::data(1, Some(0), vec![v]);
        let none = || Value::data(1, Some(1), Vec::new());
        // Of another seed than the hashes below, and of one of them.
        let set = |ns: &[i128]| Value::Set(Counted::new(keys(1).table(ints(ns))));
        let turned = |ns: &[i128]| {
            let items = ints(ns).into_iter().rev();
            Value::Set(Counted::new(keys(2).table(items)))
        };
        let tree_set = |ns: &[i128]| Value::TreeSet(Counted::new(Ordered::from_sorted(ints(ns))));
        // Built one at a time, from the back, so its chunks differ.
        let piled = |ns: std::ops::Range<i128>| {
            let mut s = Ordered::default();
            ns.rev().for_each(|n| s.insert_at(0, int(n)));
            Value::TreeSet(Counted::new(s))
        };
        let map = |ns: &[i128], seed| {
            let es = ns.iter().map(|n| (int(*n), some(int(*n))));
            Value::Map(Counted::new(keys(seed).table(es)))
        };
        let tree_map = |ns: &[i128]| {
            let es = ns.iter().map(|n| (int(*n), some(int(*n)))).collect();
            Value::TreeMap(Counted::new(Ordered::from_sorted(es)))
        };
        // The record of a sorted type, over its tree.
        let sorted = |v| Value::data(12, None, vec![v]);
        let deque = |cells: Vec<Value>, head| {
            Value::data(DEQUE, None, vec![Value::list(cells), int(head), int(2)])
        };
        // Keys 1 and 2, used in that order, in the slots `at`.
        let lru = |at: [i128; 2], free: i128| {
            let mut entries = vec![none(); 3];
            let mut slots = at;
            slots.sort_unstable();
            let index = slots.map(|n| (int(n), int(n))).to_vec();
            let ends = [(at[0], [-1, at[1]], 1), (at[1], [at[0], -1], 2)];
            for (slot, [prev, next], k) in ends {
                let item = some(Value::Tuple(Arc::new(ints(&[k, k * 10]))));
                let mut e = ints(&[slot, -1, prev, next]);
                e.push(item);
                entries[slot as usize] = Value::Tuple(Arc::new(e));
            }
            let mut fields = vec![
                Value::list(entries),
                Value::TreeMap(Counted::new(Ordered::from_sorted(index))),
            ];
            fields.extend(ints(&[at[0], at[1], free, 2, 5, free]));
            Value::data(LRU, None, fields)
        };
        let text = |s: &str| Value::string(s);
        let many: Vec<i128> = (0..1000).collect();
        let quiet_nan = f64::from_bits(f64::NAN.to_bits() ^ (1 << 63) ^ 1);
        for (a, b) in [
            (Value::Unit, Value::Unit),
            (Value::Bool(true), Value::Bool(true)),
            (int(-1), Value::Int(-1, IntTy::Int8)),
            (float(f64::NAN), float(quiet_nan)),
            (float(-0.0), float(0.0)),
            (float(1.5), Value::Float(1.5, FloatTy::Float32)),
            (Value::Duration(7), Value::Duration(7)),
            (Value::Instant(7), Value::Instant(7)),
            (Value::Seeded(7), Value::Seeded(7)),
            (text("ab"), text("ab")),
            (
                Value::Tuple(Arc::new(vec![int(1), float(0.0)])),
                Value::Tuple(Arc::new(vec![int(1), float(-0.0)])),
            ),
            (Value::list(ints(&[1, 2])), Value::list(ints(&[1, 2]))),
            (set(&many), turned(&many)),
            (
                Value::list(vec![set(&[1, 2])]),
                Value::list(vec![turned(&[1, 2])]),
            ),
            (map(&many, 1), map(&many, 2)),
            (sorted(tree_set(&many)), sorted(piled(0..1000))),
            (sorted(tree_map(&many)), sorted(tree_map(&many))),
            (
                Value::built(3, 0, Some(1), ints(&[1])),
                Value::built(3, 4, Some(1), ints(&[1])),
            ),
            (
                deque(vec![some(int(1)), some(int(2))], 0),
                deque(vec![some(int(2)), none(), some(int(1))], 2),
            ),
            (lru([0, 1], 2), lru([2, 0], 1)),
        ] {
            assert!(equal(&a, &b, linked), "{a:?} {b:?}");
            for seed in [2, 3] {
                let of = |v| hash(v, seed, linked);
                assert_eq!(of(&a), of(&b), "{a:?} {b:?}");
            }
        }
        // Near misses, told apart by a hash too, or an `Lru` would be slow.
        for (a, b) in [
            (int(1), int(2)),
            (text(""), text("a")),
            (Value::list(ints(&[1, 2])), Value::list(ints(&[2, 1]))),
            (
                Value::list(vec![Value::list(ints(&[1])), Value::list(vec![])]),
                Value::list(vec![Value::list(vec![]), Value::list(ints(&[1]))]),
            ),
            (none(), some(Value::Unit)),
            (set(&[1, 2]), set(&[1, 3])),
            (set(&[]), set(&[0])),
            (map(&[1, 2], 1), map(&[1, 3], 1)),
            (sorted(tree_set(&[1, 2])), sorted(tree_set(&[1, 3]))),
            (sorted(tree_map(&[1, 2])), sorted(tree_map(&[1, 3]))),
            (lru([0, 1], 2), lru([0, 1], -1)),
        ] {
            let same = equal(&a, &b, linked);
            assert_eq!(
                hash(&a, 2, linked) == hash(&b, 2, linked),
                same,
                "{a:?} {b:?}"
            );
        }
    }

    fn deep() -> Value {
        let mut v = Value::Unit;
        for _ in 0..1_000_000 {
            v = Value::Tuple(Arc::new(vec![v]));
        }
        v
    }

    #[test]
    fn deep_values_drop_compare_and_print() {
        let (a, b) = (deep(), deep());
        let linked = Linked::default();
        assert!(equal(&a, &b, linked));
        assert_eq!(hash(&a, 2, linked), hash(&b, 2, linked));
        let prog = Program::default();
        let text = debug(&prog, &a);
        assert!(text.ends_with('…'));
        assert!(text.len() <= DEBUG_CAP + '…'.len_utf8());
        // The uncapped text walks the whole depth without recursion.
        assert_eq!(
            debug_within(&prog, &a, usize::MAX).map(|s| s.len()),
            Some(2_000_002)
        );
        assert_eq!(debug_within(&prog, &a, 1000), None);
    }

    #[test]
    fn one_long_string_is_cut() {
        let prog = Program::default();
        let text = debug(&prog, &Value::string(&"x".repeat(1100)));
        assert!(text.ends_with('…'));
        assert!(text.len() <= DEBUG_CAP + '…'.len_utf8());
        assert_eq!(
            debug_within(&prog, &Value::string(&"x".repeat(1100)), usize::MAX).map(|s| s.len()),
            Some(1102)
        );
    }

    fn set(items: impl IntoIterator<Item = Value>) -> Value {
        Value::Set(Counted::new(keys(3).table(items)))
    }

    fn map(entries: impl IntoIterator<Item = (Value, Value)>) -> Value {
        Value::Map(Counted::new(keys(3).table(entries)))
    }

    /// A value whose text is near the report's cut in many ways: tables in
    /// the keys and values of tables, and strings, escapes and wide
    /// characters that agree for about [`DEBUG_CAP`] bytes.
    fn near_the_cut(rng: &mut SplitMix64, depth: u32) -> Value {
        let mut pick = |n: u64| usize::try_from(rng.next() % n).unwrap();
        match pick(if depth == 0 { 4 } else { 8 }) {
            0 => Value::int(pick(12)),
            1 => Value::string(["", "a", "a!", "\n{", "é"][pick(5)]),
            2 => {
                let wide = ["x", "é", "\n", "𝄞"][pick(4)];
                let last = ["", "a", "b", "\u{1}", "é"][pick(5)];
                Value::string(&(wide.repeat((970 + pick(40)) / wide.len()) + last))
            }
            3 => Value::Bytes(Text::new(vec![pick(2) as u8; 470 + pick(40)])),
            4 => {
                let n = pick(4);
                let items = (0..n).map(|_| near_the_cut(rng, depth - 1));
                Value::Tuple(Arc::new(items.collect()))
            }
            5 | 6 => {
                let n = pick(5);
                map((0..n).map(|_| (near_the_cut(rng, depth - 1), near_the_cut(rng, depth - 1))))
            }
            _ => {
                let n = pick(5);
                set((0..n).map(|_| near_the_cut(rng, depth - 1)))
            }
        }
    }

    #[test]
    fn a_report_is_the_start_of_the_whole_text() {
        let prog = Program::default();
        let mut rng = SplitMix64::new(1);
        // How many texts fit, and how many were cut.
        let mut seen = [0, 0];
        let mut check = |v: &Value| {
            let whole = debug_within(&prog, v, usize::MAX).unwrap();
            let mut want = whole.clone();
            if whole.len() > DEBUG_CAP {
                want.truncate(whole.floor_char_boundary(DEBUG_CAP));
                want.push('…');
            }
            seen[usize::from(whole.len() > DEBUG_CAP)] += 1;
            assert_eq!(debug(&prog, v), want);
            assert_eq!(debug_within(&prog, v, whole.len() - 1), None);
            assert_eq!(debug_within(&prog, v, whole.len()), Some(whole));
        };
        for _ in 0..4000 {
            check(&near_the_cut(&mut rng, 4));
        }
        // Texts of every length about the cut, and entries that first
        // differ there, by an item, a key or a value.
        for n in 960..1010 {
            let s = |last: &str| Value::string(&("x".repeat(n) + last));
            check(&set([s("")]));
            check(&set([s("b"), s("a")]));
            check(&set([s("é"), s("b"), s("è")]));
            check(&map([(s("b"), Value::int(1)), (s("a"), Value::int(2))]));
            check(&map([
                (set([s("b"), s("a")]), s("")),
                (set([s("a")]), s("")),
            ]));
            check(&set([
                map([(Value::int(1), s("b"))]),
                map([(Value::int(1), s("a"))]),
            ]));
        }
        assert!(seen.iter().all(|n| *n > 500), "{seen:?}");
    }

    #[test]
    fn a_report_gives_up_on_a_text_past_its_guard() {
        let prog = Program::default();
        // Each table holds the one below twice, so its text doubles.
        let mut v = Value::int(0);
        for _ in 0..60 {
            v = map([(Value::int(1), v.clone()), (Value::int(2), v)]);
        }
        assert_eq!(debug_guarded(&prog, &v, 1 << 16), "Map.from([…");
        assert_eq!(debug_within(&prog, &v, 1 << 16), None);
    }

    #[test]
    fn long_entries_are_not_written_whole() {
        let prog = Program::default();
        let s = Value::string(&"0123456789".repeat(1 << 17));
        let v = map((0..70).map(|n| (Value::int(n), s.clone())));
        // The whole text is over 80 times longer than this guard.
        let text = debug_guarded(&prog, &v, 1 << 20);
        assert!(text.starts_with("Map.from([(0, \"0123456789"), "{text}");
        assert_eq!(text.len(), DEBUG_CAP + '…'.len_utf8());
    }

    /// Scalar indexes of views of `t`, against a walk of `chars`.
    fn check_scalars(t: &Text) {
        let s = t.str();
        let starts: Vec<usize> = s.char_indices().map(|(b, _)| b).chain([s.len()]).collect();
        for (i, &from) in starts.iter().enumerate() {
            for &to in starts.get(i..).unwrap_or_default().iter().step_by(37) {
                let v = t.view(from, to);
                let vs = v.str();
                assert_eq!(v.scalar_len(), vs.chars().count(), "{from}..{to}");
                for (n, (b, _)) in vs.char_indices().enumerate().step_by(13) {
                    assert_eq!(v.scalar_byte(n), b, "{from}..{to} scalar {n}");
                    assert_eq!(v.byte_scalar(b), n, "{from}..{to} byte {b}");
                }
                let n = vs.chars().count();
                assert_eq!(v.scalar_byte(n), vs.len());
                assert_eq!(v.scalar_byte(n + 5), vs.len());
                assert_eq!(v.scalar_byte(usize::MAX), vs.len());
                assert_eq!(v.byte_scalar(vs.len()), n);
            }
        }
    }

    #[test]
    fn scalar_index_agrees_with_chars() {
        // 1-, 2-, 3- and 4-byte scalars, across several blocks, so views
        // start and end on both sides of block edges.
        let mut s = String::new();
        for i in 0..400 {
            s.push(['a', 'é', '€', '𝄞'][i % 4]);
            if i % 7 == 0 {
                s.push_str("xyz");
            }
        }
        check_scalars(&Text::from_str(&s));
        // Each block edge falls on a lead byte when the text is ASCII up
        // to it.
        let edge = format!("{}é{}", "a".repeat(BLOCK - 1), "b".repeat(BLOCK));
        check_scalars(&Text::from_str(&edge));
        assert_eq!(Text::from_str("").scalar_len(), 0);
        // A buffer at most a block long walks its bytes, with no index.
        let short = Text::from_str("aé€𝄞b");
        assert!(short.marks.is_none());
        check_scalars(&short);
        assert_eq!(Text::from_str("aé").scalar_byte(2), 3);
        let short_edge = format!("{}é", "a".repeat(BLOCK - 2));
        check_scalars(&Text::from_str(&short_edge));
    }

    #[test]
    fn a_string_view_of_bytes_counts_its_own_scalars() {
        // `Bytes.to_string` of a valid part of a buffer that is not UTF-8
        // as a whole: the stray continuation and invalid bytes around it
        // are no scalars of the view.
        let mut b = vec![0x80, 0xFF, 0xBF];
        let valid = "héllo wörld €";
        b.extend_from_slice(valid.as_bytes());
        b.extend_from_slice(&[0x80; 600]);
        let t = Text::new(b);
        let v = t.view(3, 3 + valid.len());
        assert_eq!(v.str(), valid);
        check_scalars(&v);
    }

    #[test]
    fn ascii_views_index_by_byte() {
        let t = Text::from_str("hello");
        assert!(t.is_ascii() && t.view(1, 3).is_ascii());
        assert!(!Text::from_str("héllo").is_ascii());
    }

    #[test]
    fn deep_maps_and_sets_drop() {
        let mut v = Value::Unit;
        for _ in 0..1_000_000 {
            let e = (Value::Int(1, IntTy::Int), v);
            v = Value::Map(Counted::new(keys(1).table([e])));
            // A set under the seed that asks hashes at once.
            v = Value::Set(Counted::new(keys(1).table([v])));
        }
        drop(v);
    }

    #[test]
    fn deep_trees_drop() {
        let mut v = Value::Unit;
        for _ in 0..1_000_000 {
            v = Value::TreeMap(Counted::new(Ordered::from_sorted(vec![(
                Value::Int(1, IntTy::Int),
                v,
            )])));
            v = Value::TreeSet(Counted::new(Ordered::from_sorted(vec![v])));
        }
        drop(v);
    }

    /// Each variant `holds_values` names drops a deep chain without
    /// overflowing the host stack; Tuple, Map, Set and the trees are above.
    #[test]
    fn deep_lists_and_data_drop() {
        let mut v = Value::Unit;
        for _ in 0..1_000_000 {
            v = Value::List(Counted::new(vec![v]));
            v = Value::data(0, None, vec![v]);
        }
        assert!(holds_values(&v));
        drop(v);
    }

    #[test]
    fn strings_print_with_escapes() {
        let mut out = String::new();
        quote("a\"b\\{\n\u{1}", usize::MAX, &mut out);
        assert_eq!(out, r#""a\"b\\\{\n\u{1}""#);
    }

    #[test]
    fn views_share_and_compact_copies() {
        let t = Text::from_str("hello");
        let v = t.view(1, 3);
        assert_eq!(v.str(), "el");
        assert!(v.shares(&t) && v.is_view());
        let c = v.compact();
        assert!(!c.shares(&t) && !c.is_view());
        assert_eq!(t.view(9, 2).str(), "");
        assert!(t.clone().shares(&t) && Arc::ptr_eq(&t.to_shared(), &t.buf));
    }

    #[test]
    fn always_copying_no_text_shares_a_buffer() {
        // Shared before the mode is on, so that it is a miss after.
        let old = Text::from_str("old");
        let shared = old.clone();
        crate::counted::tests::always_copying(move || {
            // Long and not ASCII, so its scalar index is its own too.
            let t = Text::from_str(&"añb".repeat(BLOCK));
            let (c, v) = (t.clone(), t.view(1, 9));
            assert!(!c.shares(&t) && !v.shares(&t) && !v.is_view());
            assert_eq!((c.str(), v.str()), (t.str(), "ñbañba"));
            assert_eq!(v.scalar_len(), 6);
            assert_eq!(c.scalar_len(), 3 * BLOCK);
            assert!(!Arc::ptr_eq(&t.to_shared(), &t.buf));
            assert_eq!(&*v.to_shared(), v.bytes());
            // A buffer from another owner, such as a file.
            let file: Arc<[u8]> = Arc::from(&b"file"[..]);
            let read = Text::of(Arc::clone(&file));
            assert!(!Arc::ptr_eq(&read.buf, &file) && read.str() == "file");
            assert_eq!(counted::counts(), (5, 0));

            for (n, made) in [
                shared.clone(),
                shared.view(0, 1),
                Text::of(shared.to_shared()),
            ]
            .iter()
            .enumerate()
            {
                assert!(!made.shares(&shared), "{n}");
            }
            assert_eq!(counted::counts().1, 3);
        });
        assert_eq!(old.str(), "old");
    }
}
