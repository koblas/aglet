//! The storage of a value a program can write or view, and the mode that
//! always copies it (DOC-SPEC 15, "Memory safety is a property of the
//! runtime", requirement 2; design 940).
//!
//! [`Counted`] is the only owner of a `List`, `Map`, `Set` or `Data`
//! buffer and of a return trace. A second owner comes only from its
//! `Clone`, and a change goes through [`Counted::write`], or through
//! [`Counted::get_mut`] when it has one owner. After [`always_copy`] a clone
//! copies the storage and every value below it, and a write copies it first
//! even with one owner, so no change a program makes is in place, and
//! nothing it can change is shared.
//! `Text` and a tuple, which own their buffers directly, follow the same
//! flag in `value.rs`.

use crate::ordered::Ordered;
use crate::trace::Trace;
use crate::value::{Data, Value};
use std::ops::Deref;
use std::sync::Arc;

pub(crate) use state::{always_copy, copied, copying, counts, missed};

/// The flag and the counts: process-wide, since a clone has no context and
/// each task runs on a thread of its own.
#[cfg(not(test))]
mod state {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    static COPYING: AtomicBool = AtomicBool::new(false);
    static COPIES: AtomicUsize = AtomicUsize::new(0);
    static MISSES: AtomicUsize = AtomicUsize::new(0);

    /// Turns the mode on for the rest of the process.
    pub(crate) fn always_copy() {
        COPYING.store(true, Ordering::Relaxed);
    }

    /// Whether the mode is on. Never in a release build, which compiles the
    /// question away: every clone of a value asks it, and only tests turn
    /// the mode on.
    #[inline]
    pub(crate) fn copying() -> bool {
        cfg!(debug_assertions) && COPYING.load(Ordering::Relaxed)
    }

    /// Counts a copy the mode made.
    pub(crate) fn copied() {
        COPIES.fetch_add(1, Ordering::Relaxed);
    }

    /// Counts a clone or a write, under the mode, of storage that already
    /// had a second owner: a way to share that the mode does not cover.
    pub(crate) fn missed() {
        MISSES.fetch_add(1, Ordering::Relaxed);
    }

    /// The copies and the misses counted so far.
    pub(crate) fn counts() -> (usize, usize) {
        (
            COPIES.load(Ordering::Relaxed),
            MISSES.load(Ordering::Relaxed),
        )
    }
}

/// The same for this crate's unit tests, but each thread's own, so a test
/// that turns the mode on does not reach the others of its process.
#[cfg(test)]
mod state {
    use std::cell::Cell;

    thread_local! {
        static COPYING: Cell<bool> = const { Cell::new(false) };
        static COUNTS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    pub(crate) fn always_copy() {
        COPYING.set(true);
    }

    pub(crate) fn copying() -> bool {
        COPYING.get()
    }

    pub(crate) fn copied() {
        let (copies, misses) = COUNTS.get();
        COUNTS.set((copies + 1, misses));
    }

    pub(crate) fn missed() {
        let (copies, misses) = COUNTS.get();
        COUNTS.set((copies, misses + 1));
    }

    pub(crate) fn counts() -> (usize, usize) {
        COUNTS.get()
    }
}

/// Counted storage. Its `Arc` is private: no caller can take a second
/// owner, or change the storage, past the rules of the module.
#[derive(Debug)]
pub(crate) struct Counted<T>(Arc<T>);

/// What [`Counted`] holds: storage with values in it.
pub(crate) trait Stored: Clone {
    /// The values directly in it, in order.
    fn values(&self) -> impl DoubleEndedIterator<Item = &Value>;

    /// New storage that differs from this one only in its values, which
    /// are `values`: as many as [`Stored::values`] gives, in that order.
    fn with_values(&self, values: Vec<Value>) -> Self;
}

impl<T> Counted<T> {
    pub(crate) fn new(storage: T) -> Self {
        Counted(Arc::new(storage))
    }

    /// The storage to change in place, when this is its only owner. For a
    /// value being taken apart, which no name can read again; a change a
    /// program makes goes through [`Counted::write`].
    #[inline]
    pub(crate) fn get_mut(&mut self) -> Option<&mut T> {
        Arc::get_mut(&mut self.0)
    }

    /// Whether this is the storage's only owner.
    #[inline]
    pub(crate) fn sole(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }

    #[inline]
    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T: Stored> Counted<T> {
    /// The storage to change: in place when this is its only owner, else a
    /// copy that is this one's alone. When always copying, a copy whoever
    /// owns it.
    #[inline]
    pub(crate) fn write(&mut self) -> &mut T {
        if copying() {
            self.0 = copy_of(&self.0);
        }
        Arc::make_mut(&mut self.0)
    }
}

impl<T: Stored> Clone for Counted<T> {
    #[inline]
    fn clone(&self) -> Self {
        Counted(if copying() {
            copy_of(&self.0)
        } else {
            Arc::clone(&self.0)
        })
    }
}

impl<T> Deref for Counted<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        &self.0
    }
}

/// A copy of `storage` and of every value below it, sharing no storage
/// with it. It walks with a worklist, as the drop of a value does: a value
/// may be nested a million deep. Never inlined, so that it adds nothing to
/// the frame of a function that clones a value.
#[cold]
#[inline(never)]
pub(crate) fn copy_of<T: Stored>(storage: &Arc<T>) -> Arc<T> {
    let mut work = Vec::new();
    open(storage, &mut work);
    // The copies made and not yet put in the storage that holds them.
    let mut made = Vec::new();
    while let Some(step) = work.pop() {
        match step {
            Step::Copy(v) => {
                let build = Step::Build(v, made.len());
                match v {
                    Value::Tuple(xs) => {
                        work.push(build);
                        open(xs, &mut work);
                    }
                    Value::List(xs) => {
                        work.push(build);
                        open(&xs.0, &mut work);
                    }
                    Value::Set(xs) => {
                        work.push(build);
                        open(&xs.0, &mut work);
                    }
                    Value::TreeSet(xs) => {
                        work.push(build);
                        open(&xs.0, &mut work);
                    }
                    Value::Map(es) => {
                        work.push(build);
                        open(&es.0, &mut work);
                    }
                    Value::TreeMap(es) => {
                        work.push(build);
                        open(&es.0, &mut work);
                    }
                    Value::Data(d) => {
                        work.push(build);
                        open(&d.0, &mut work);
                    }
                    // Holds no value it would copy: its clone is not deep.
                    _ => made.push(v.clone()),
                }
            }
            Step::Build(v, from) => {
                let values = made.split_off(from);
                made.push(match v {
                    Value::Tuple(xs) => Value::Tuple(close(xs, values)),
                    Value::List(xs) => Value::List(Counted(close(&xs.0, values))),
                    Value::Set(xs) => Value::Set(Counted(close(&xs.0, values))),
                    Value::Map(es) => Value::Map(Counted(close(&es.0, values))),
                    Value::TreeSet(xs) => Value::TreeSet(Counted(close(&xs.0, values))),
                    Value::TreeMap(es) => Value::TreeMap(Counted(close(&es.0, values))),
                    Value::Data(d) => Value::Data(Counted(close(&d.0, values))),
                    _ => v.clone(),
                });
            }
        }
    }
    close(storage, made)
}

/// One step of [`copy_of`].
enum Step<'a> {
    /// Copies the value.
    Copy(&'a Value),
    /// Builds the value's copy from the copies made since there were this
    /// many: those of the values in it.
    Build(&'a Value, usize),
}

/// Begins the copy of `storage`: its values go on `work`, the first on top.
fn open<'a, T: Stored>(storage: &'a Arc<T>, work: &mut Vec<Step<'a>>) {
    if Arc::strong_count(storage) > 1 {
        missed();
    }
    work.extend(storage.values().rev().map(Step::Copy));
}

/// Ends the copy of `storage`, with the copies of its values.
fn close<T: Stored>(storage: &Arc<T>, values: Vec<Value>) -> Arc<T> {
    copied();
    Arc::new(storage.with_values(values))
}

impl Stored for Vec<Value> {
    fn values(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.iter()
    }

    fn with_values(&self, values: Vec<Value>) -> Self {
        values
    }
}

impl Stored for Ordered<Value> {
    fn values(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.iter()
    }

    fn with_values(&self, values: Vec<Value>) -> Self {
        self.with_items(values.into_iter())
    }
}

impl Stored for Ordered<(Value, Value)> {
    fn values(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.iter().flat_map(|(k, v)| [k, v])
    }

    fn with_values(&self, values: Vec<Value>) -> Self {
        let mut values = values.into_iter();
        self.with_items(std::iter::from_fn(|| {
            Some((values.next()?, values.next()?))
        }))
    }
}

impl Stored for Data {
    fn values(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.fields.iter()
    }

    /// Its return trace is storage of its own, and is copied with it.
    fn with_values(&self, values: Vec<Value>) -> Self {
        Data {
            ty: self.ty,
            targs: self.targs,
            variant: self.variant,
            fields: values,
            trace: self.trace.clone(),
        }
    }
}

impl Stored for Trace {
    fn values(&self) -> impl DoubleEndedIterator<Item = &Value> {
        std::iter::empty()
    }

    fn with_values(&self, _: Vec<Value>) -> Self {
        self.clone()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::seq::SeqNode;
    use crate::table::tests::keys;
    use crate::trace::{Site, SiteKind};
    use crate::value::{Callable, Cap, CapKind, Closure, Kind, Linked, ResId, equal};
    use agl_ir::{IntTy, Loc, Program};

    /// Runs `f` on a thread of its own, which has the mode on: other tests
    /// of the process, even one run later on this thread, do not see it.
    pub(crate) fn always_copying(f: impl FnOnce() + Send + 'static) {
        let job = std::thread::spawn(|| {
            always_copy();
            f();
        });
        if let Err(panic) = job.join() {
            std::panic::resume_unwind(panic);
        }
    }

    fn int(n: i128) -> Value {
        Value::Int(n, IntTy::Int)
    }

    /// One of each kind of storage, nested, an `Err` with a trace on top.
    fn sample() -> Value {
        let set = keys(1).table([Value::string("p"), Value::string("q")]);
        let map = keys(1).table([
            (int(1), Value::list(vec![int(2), Value::string("x")])),
            (int(3), Value::Set(Counted::new(set))),
        ]);
        let bytes = Value::Bytes(crate::value::Text::new(vec![0xff, 0]));
        let pair = Value::Tuple(Arc::new(vec![bytes, Value::Map(Counted::new(map))]));
        let prog = Program::default();
        let err = Value::data(prog.prelude.result, Some(1), vec![pair, int(4)]);
        let loc = Loc {
            file: 0,
            line: 1,
            col: 1,
        };
        let what = SiteKind::Err;
        crate::trace::append(&prog, err, Site { loc, what })
    }

    /// The address of each storage in `v`, in order.
    fn storage(v: &Value) -> Vec<usize> {
        let mut out = Vec::new();
        let mut work = vec![v];
        while let Some(v) = work.pop() {
            match v {
                Value::Str(t) | Value::Bytes(t) => out.push(t.bytes().as_ptr() as usize),
                Value::Tuple(xs) => {
                    out.push(Arc::as_ptr(xs) as usize);
                    work.extend(xs.values());
                }
                Value::List(xs) => {
                    out.push(Arc::as_ptr(&xs.0) as usize);
                    work.extend(xs.values());
                }
                Value::Set(xs) => {
                    out.push(Arc::as_ptr(&xs.0) as usize);
                    work.extend(xs.values());
                }
                Value::TreeSet(xs) => {
                    out.push(Arc::as_ptr(&xs.0) as usize);
                    work.extend(xs.values());
                }
                Value::Map(es) => {
                    out.push(Arc::as_ptr(&es.0) as usize);
                    work.extend(es.values());
                }
                Value::TreeMap(es) => {
                    out.push(Arc::as_ptr(&es.0) as usize);
                    work.extend(es.values());
                }
                Value::Data(d) => {
                    out.push(Arc::as_ptr(&d.0) as usize);
                    out.extend(d.trace.iter().map(|t| Arc::as_ptr(&t.0) as usize));
                    work.extend(d.values());
                }
                _ => {}
            }
        }
        out
    }

    #[test]
    fn a_clone_shares_its_storage() {
        let v = sample();
        assert_eq!(storage(&v.clone()), storage(&v));
        assert_eq!(counts(), (0, 0));
    }

    #[test]
    fn always_copying_a_clone_shares_none() {
        always_copying(|| {
            let v = sample();
            let (before, _) = counts();
            let c = v.clone();
            let (from, to) = (storage(&v), storage(&c));
            // Err, its trace, tuple, map, list, set and four texts.
            assert_eq!((from.len(), to.len()), (10, 10));
            assert!(from.iter().all(|at| !to.contains(at)));
            assert_eq!(counts(), (before + 10, 0));
            assert!(equal(&v, &c, Linked::default()));
            let sites = |v: &Value| match v {
                Value::Data(d) => d.trace.as_ref().map(|t| t.sites().len()),
                _ => None,
            };
            assert_eq!((sites(&v), sites(&c)), (Some(1), Some(1)));
        });
    }

    #[test]
    fn always_copying_keeps_handles_closures_and_sequences() {
        use crate::sched::{CellId, End, TaskId};
        /// Whether a clone of the value names the same thing.
        macro_rules! shared {
            ($kind:path, $of:expr) => {{
                let h = Arc::new($of);
                let v = Value::list(vec![$kind(Arc::clone(&h))]);
                let c = v.clone();
                let Value::List(xs) = &c else {
                    panic!("no list")
                };
                assert!(
                    matches!(xs.first(), Some($kind(x)) if Arc::ptr_eq(x, &h)),
                    stringify!($kind)
                );
                assert_eq!(Arc::strong_count(&h), 3, stringify!($kind));
            }};
        }
        always_copying(|| {
            shared!(Value::Res, ResId(1, Kind::Std));
            shared!(Value::Sender, End { chan: 1 });
            shared!(Value::Receiver, End { chan: 1 });
            shared!(Value::Task, TaskId(1));
            shared!(Value::Locked, CellId(1));
            shared!(Value::Seq, SeqNode::Repeat(int(1)));
            let Value::Cap(ref cap) = Cap::of(CapKind::Clock, 0) else {
                panic!("no capability")
            };
            let Value::Cap(ref again) = Value::Cap(Arc::clone(cap)).clone() else {
                panic!("no capability")
            };
            assert!(Arc::ptr_eq(cap, again));
            // What a closure took leaves it once, whichever copy is called.
            let f = Arc::new(Closure {
                lambda: 0,
                captured: Vec::new(),
                taken: std::sync::Mutex::new(vec![(0, int(1))]),
            });
            let v = Value::Func(Callable::Closure(Arc::clone(&f)));
            let Value::Func(Callable::Closure(ref g)) = v.clone() else {
                panic!("no closure")
            };
            assert!(Arc::ptr_eq(&f, g));
        });
    }

    #[test]
    fn a_write_is_in_place_only_when_alone() {
        let mut xs = Counted::new(vec![int(1)]);
        let at = Arc::as_ptr(&xs.0);
        xs.write().push(int(2));
        assert_eq!(Arc::as_ptr(&xs.0), at);
        let kept = xs.clone();
        xs.write().push(int(3));
        assert_eq!((kept.len(), xs.len()), (2, 3));
        assert_ne!(Arc::as_ptr(&xs.0), at);
        assert_eq!(counts(), (0, 0));
    }

    /// The old storage lives until the copy is made, so the two addresses
    /// differ.
    #[test]
    fn always_copying_a_write_leaves_even_storage_it_owns_alone() {
        always_copying(|| {
            let mut xs = Counted::new(vec![sample()]);
            let before = storage(&Value::List(Counted(Arc::clone(&xs.0))));
            xs.write().push(int(2));
            let after = storage(&Value::List(Counted(Arc::clone(&xs.0))));
            assert_eq!(xs.len(), 2);
            assert!(after.iter().all(|at| !before.contains(at)));
            assert_eq!(counts().1, 0);
        });
    }

    #[test]
    fn a_second_owner_is_a_miss() {
        always_copying(|| {
            let xs = Counted::new(vec![int(1)]);
            let mut other = Counted(Arc::clone(&xs.0));
            let _ = other.clone();
            assert_eq!(counts().1, 1, "a clone");
            other.write().push(int(2));
            assert_eq!(counts().1, 2, "a write");
            assert_eq!((xs.len(), other.len()), (1, 2));
            let _ = xs.clone();
            assert_eq!(counts().1, 2, "one owner again");

            let pair = Arc::new(vec![int(1)]);
            let _ = Value::Tuple(Arc::clone(&pair)).clone();
            assert_eq!(counts().1, 3, "a tuple");
            let _ = Value::list(vec![Value::Tuple(Arc::clone(&pair))]).clone();
            assert_eq!(counts().1, 4, "a tuple below the one cloned");
        });
    }

    /// On a test thread's stack, which a recursive copy would pass.
    #[test]
    fn always_copying_copies_a_deep_value() {
        always_copying(|| {
            let mut v = Value::Unit;
            for n in 0..1_000_000 {
                // Under one seed a set in a key hashes at once, not level
                // by level.
                let one = |v| (int(1), v);
                // The last is a `Map`.
                v = match n % 7 {
                    0 => Value::Map(Counted::new(keys(1).table([one(v)]))),
                    1 => Value::data(0, None, vec![v]),
                    2 => Value::Tuple(Arc::new(vec![v])),
                    3 => Value::Set(Counted::new(keys(1).table([v]))),
                    4 => Value::TreeSet(Counted::new(Ordered::from_sorted(vec![v]))),
                    5 => Value::TreeMap(Counted::new(Ordered::from_sorted(vec![one(v)]))),
                    _ => Value::list(vec![v]),
                };
            }
            let mut c = v.clone();
            assert_eq!(counts(), (1_000_000, 0));
            assert!(equal(&v, &c, Linked::default()));
            let Value::Map(es) = &mut c else {
                panic!("no map")
            };
            es.write();
            assert_eq!(counts(), (2_000_000, 0));
        });
    }
}
