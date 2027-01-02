//! The bytes of one file's type-pass results (design 927).
//!
//! Each entry has its own tables of strings and types, a type naming only
//! earlier ones, so reading one does not recurse. Reading is total: bytes
//! that are not an entry give `None`. Writing takes each struct apart by
//! all its fields, so a new field does not compile until it is written.

use super::key::Places;
use crate::items::{Item, ItemKind};
use crate::types::invariant::Proof;
use crate::types::{
    Def, Dispatch, Facts, FileTypes, How, LawInfo, MAX_DEPTH, Mode, ParamId, Prim, Reach, RefineOf,
    StdFact, Ty,
};
use agl_syntax::Span;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};

/// The most parts of types the reader of one entry copies, a type's parts
/// counted at every use of it: a few bytes can name a type of any size.
/// A string copied counts too ([`string_parts`]).
/// A file of 100,000 lines has about 250,000.
const BUDGET: usize = 1 << 20;

/// A value written to and read from an entry.
pub(crate) trait Code: Sized {
    fn put(&self, w: &mut Writer<'_>);
    fn get(r: &mut Reader<'_>) -> Option<Self>;
}

/// The bytes of `typed`; `None` when it holds something an entry cannot
/// name, and the file is typed again next time.
pub(super) fn write(typed: &FileTypes, places: &Places<'_>) -> Option<Vec<u8>> {
    let mut w = Writer {
        places,
        out: Vec::new(),
        strs: Table::default(),
        tys: Table::default(),
        copied: 0,
        failed: false,
    };
    typed.put(&mut w);
    if w.failed || w.copied > BUDGET {
        return None;
    }
    let body = std::mem::take(&mut w.out);
    w.num(w.strs.ids.len() as u64);
    w.out.append(&mut w.strs.bytes);
    w.num(w.tys.ids.len() as u64);
    w.out.append(&mut w.tys.bytes);
    w.out.extend(body);
    Some(w.out)
}

/// The results `bytes` hold, for a program with the header they were
/// written under.
pub(super) fn read(bytes: &[u8], places: &Places<'_>) -> Option<FileTypes> {
    let mut r = Reader {
        places,
        bytes,
        strs: Vec::new(),
        names: Vec::new(),
        tys: Vec::new(),
        copied: 0,
        levels: 0,
    };
    for _ in 0..r.count()? {
        let len = r.count()?;
        let s = std::str::from_utf8(r.take(len)?).ok()?;
        r.strs.push(Rc::from(s));
    }
    r.names = vec![None; r.strs.len()];
    for _ in 0..r.count()? {
        let before = r.copied;
        r.levels = 0;
        let ty = read_type(&mut r)?;
        // A type [`MAX_DEPTH`] deep has its outermost level besides.
        if r.levels > MAX_DEPTH {
            return None;
        }
        r.tys.push(Held {
            ty,
            nodes: 1 + (r.copied - before),
            levels: 1 + r.levels,
        });
    }
    let typed = FileTypes::get(&mut r)?;
    r.bytes.is_empty().then_some(typed)
}

/// Records written once each, and the number each got.
#[derive(Default)]
struct Table {
    bytes: Vec<u8>,
    ids: HashMap<Vec<u8>, u64>,
}

impl Table {
    fn id(&mut self, record: &[u8], write: impl FnOnce(&mut Vec<u8>)) -> u64 {
        if let Some(&i) = self.ids.get(record) {
            return i;
        }
        let i = self.ids.len() as u64;
        self.ids.insert(record.to_vec(), i);
        write(&mut self.bytes);
        i
    }
}

pub(crate) struct Writer<'a> {
    places: &'a Places<'a>,
    out: Vec<u8>,
    strs: Table,
    tys: Table,
    /// The parts of types a reader copies, as [`Reader::copied`] counts.
    copied: usize,
    failed: bool,
}

pub(super) fn put_num(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

impl Writer<'_> {
    fn num(&mut self, n: u64) {
        put_num(&mut self.out, n);
    }

    fn byte(&mut self, b: u8) {
        self.out.push(b);
    }

    fn str(&mut self, s: &str) {
        let i = self.strs.id(s.as_bytes(), |out| {
            put_num(out, s.len() as u64);
            out.extend(s.as_bytes());
        });
        self.num(i);
    }

    /// Declaration `node` of file `unit`, which a body edit may renumber.
    fn place(&mut self, unit: usize, node: u32) {
        match self.places.rank(unit, node) {
            Some(rank) => {
                unit.put(self);
                rank.put(self);
            }
            None => self.failed = true,
        }
    }

    /// The number of `t` in the table of types, its parts numbered before
    /// it, and how many parts it has, itself one. A type nested past
    /// [`MAX_DEPTH`] is not written.
    fn ty(&mut self, t: &Ty, depth: usize) -> (u64, usize) {
        if depth > MAX_DEPTH {
            self.failed = true;
            return (0, 1);
        }
        let mut below = 0usize;
        let mut parts = |ts: &mut dyn Iterator<Item = &Ty>| -> Vec<u64> {
            ts.map(|t| {
                let (i, nodes) = self.ty(t, depth + 1);
                below = below.saturating_add(nodes);
                i
            })
            .collect()
        };
        let parts = match t {
            Ty::Named(_, ts) | Ty::Tuple(ts) | Ty::Union(ts) => parts(&mut ts.iter()),
            Ty::Fn(ps, ret) => parts(&mut ps.iter().map(|(_, t)| t).chain([&**ret])),
            Ty::Unknown | Ty::Never | Ty::Unit | Ty::Prim(_) | Ty::Param(_) | Ty::Var(_) => {
                Vec::new()
            }
        };
        let outer = std::mem::take(&mut self.out);
        match t {
            Ty::Unknown => self.byte(0),
            Ty::Never => self.byte(1),
            Ty::Unit => self.byte(2),
            Ty::Prim(p) => {
                self.byte(3);
                p.put(self);
            }
            Ty::Named(def, _) => {
                self.byte(4);
                def.put(self);
            }
            Ty::Tuple(_) => self.byte(5),
            Ty::Fn(ps, _) => {
                self.byte(6);
                self.num(ps.len() as u64);
                for (mode, _) in ps {
                    mode.put(self);
                }
            }
            Ty::Union(_) => self.byte(7),
            Ty::Param(p) => {
                self.byte(8);
                p.put(self);
            }
            Ty::Var(v) => {
                self.byte(9);
                v.put(self);
            }
        }
        // A function's parts are its parameters', counted above, and its
        // result's.
        if matches!(t, Ty::Named(..) | Ty::Tuple(_) | Ty::Union(_)) {
            self.num(parts.len() as u64);
        }
        for p in parts {
            self.num(p);
        }
        let record = std::mem::replace(&mut self.out, outer);
        let i = self.tys.id(&record, |out| {
            out.extend(&record);
            self.copied = self.copied.saturating_add(below);
        });
        (i, below.saturating_add(1))
    }
}

/// Reads one record of the table of types.
fn read_type(r: &mut Reader<'_>) -> Option<Ty> {
    Some(match r.byte()? {
        0 => Ty::Unknown,
        1 => Ty::Never,
        2 => Ty::Unit,
        3 => Ty::Prim(Prim::get(r)?),
        4 => Ty::Named(Def::get(r)?, Vec::get(r)?),
        5 => Ty::Tuple(Vec::get(r)?),
        6 => {
            let modes = Vec::<Mode>::get(r)?;
            let params = modes.into_iter().map(|m| Some((m, Ty::get(r)?)));
            let params = params.collect::<Option<_>>()?;
            Ty::Fn(params, Box::new(Ty::get(r)?))
        }
        7 => Ty::Union(Vec::get(r)?),
        8 => Ty::Param(ParamId::get(r)?),
        9 => Ty::Var(u32::get(r)?),
        _ => return None,
    })
}

pub(crate) struct Reader<'a> {
    places: &'a Places<'a>,
    /// What is left to read.
    bytes: &'a [u8],
    strs: Vec<Rc<str>>,
    /// The strings read as names so far.
    names: Vec<Option<&'static str>>,
    tys: Vec<Held>,
    /// The parts of types copied out of `tys` so far, [`BUDGET`] at most.
    copied: usize,
    /// The levels of the deepest type copied for the record being read.
    levels: usize,
}

/// A type of an entry's table.
struct Held {
    ty: Ty,
    /// How many parts it has, itself one.
    nodes: usize,
    /// How many levels it has: 1 for a type with no parts.
    levels: usize,
}

/// The number at the start of `bytes`, which moves past it.
pub(super) fn get_num(bytes: &mut &[u8]) -> Option<u64> {
    let mut n = 0u64;
    for shift in (0..u64::BITS).step_by(7) {
        let (&b, rest) = bytes.split_first()?;
        *bytes = rest;
        n |= u64::from(b & 0x7f) << shift;
        if b < 0x80 {
            return Some(n);
        }
    }
    None
}

/// The first `n` of `bytes`, which moves past them.
pub(super) fn get_bytes<'a>(bytes: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, rest) = bytes.split_at_checked(n)?;
    *bytes = rest;
    Some(head)
}

/// How many of something `bytes` say follow: each takes a byte or more, so
/// no more than the bytes left.
pub(super) fn get_count(bytes: &mut &[u8]) -> Option<usize> {
    let n = usize::try_from(get_num(bytes)?).ok()?;
    (n <= bytes.len()).then_some(n)
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (&b, rest) = self.bytes.split_first()?;
        self.bytes = rest;
        Some(b)
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        get_bytes(&mut self.bytes, n)
    }

    fn count(&mut self) -> Option<usize> {
        get_count(&mut self.bytes)
    }

    fn index(&mut self) -> Option<usize> {
        usize::try_from(get_num(&mut self.bytes)?).ok()
    }

    fn str(&mut self) -> Option<Rc<str>> {
        let i = self.index()?;
        self.strs.get(i).cloned()
    }

    fn place(&mut self) -> Option<(usize, u32)> {
        let unit = usize::get(self)?;
        let rank = u32::get(self)?;
        Some((unit, self.places.node(unit, rank)?))
    }
}

/// `s` as a name that lives as long as the program, one copy of each. The
/// checker names std and prelude items by such strings, so there are only
/// as many as those have.
fn name(s: &str) -> &'static str {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(&n) = names.get(s) {
        return n;
    }
    let n: &'static str = Box::leak(Box::from(s));
    names.insert(n);
    n
}

/// Codes a struct as its fields, every one of them.
macro_rules! record {
    ($t:ident { $($f:ident),* $(,)? }) => {
        impl $crate::cache::codec::Code for $t {
            fn put(&self, w: &mut $crate::cache::codec::Writer<'_>) {
                let $t { $($f),* } = self;
                $($crate::cache::codec::Code::put($f, w);)*
            }
            fn get(r: &mut $crate::cache::codec::Reader<'_>) -> Option<Self> {
                Some($t { $($f: $crate::cache::codec::Code::get(r)?),* })
            }
        }
    };
}
pub(crate) use record;

/// Codes an enum with no fields as a byte a variant.
macro_rules! tags {
    ($t:ident { $($v:ident = $n:literal),* $(,)? }) => {
        impl Code for $t {
            fn put(&self, w: &mut Writer<'_>) {
                w.byte(match self { $($t::$v => $n),* });
            }
            fn get(r: &mut Reader<'_>) -> Option<Self> {
                Some(match r.byte()? { $($n => $t::$v,)* _ => return None })
            }
        }
    };
}

tags!(Prim {
    Int = 0,
    Int8 = 1,
    Int16 = 2,
    Int32 = 3,
    UInt8 = 4,
    UInt16 = 5,
    UInt32 = 6,
    UInt64 = 7,
    Float = 8,
    Float32 = 9,
    Bool = 10,
    String = 11,
    Bytes = 12,
    Char = 13,
});
tags!(How {
    Checked = 0,
    Taken = 1,
    Decoded = 2,
});
tags!(Proof {
    Proved = 0,
    False = 1,
    Checked = 2,
});
tags!(Mode {
    Read = 0,
    Mut = 1,
    Take = 2,
});
tags!(ItemKind {
    Fn = 0,
    Const = 1,
    Foreign = 2,
    Type = 3,
    Interface = 4,
    ForeignType = 5,
    Ctor = 6,
});

record!(StdFact {
    owner,
    name,
    constant,
    method,
    built,
});
record!(Dispatch {
    iface,
    member,
    self_ty,
    receiver,
});
record!(LawInfo {
    name,
    params,
    self_eq,
    flagged,
});

impl Code for u32 {
    fn put(&self, w: &mut Writer<'_>) {
        w.num(u64::from(*self));
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        u32::try_from(get_num(&mut r.bytes)?).ok()
    }
}

/// One more than the number, `usize::MAX` as 0: it stands for `Self` in a
/// type parameter's index.
impl Code for usize {
    fn put(&self, w: &mut Writer<'_>) {
        w.num(self.wrapping_add(1) as u64);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(r.index()?.wrapping_sub(1))
    }
}

impl Code for bool {
    fn put(&self, w: &mut Writer<'_>) {
        w.byte(u8::from(*self));
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        match r.byte()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

impl Code for i128 {
    fn put(&self, w: &mut Writer<'_>) {
        w.out.extend(self.to_le_bytes());
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let bytes = r.take(size_of::<i128>())?;
        Some(i128::from_le_bytes(bytes.try_into().ok()?))
    }
}

/// What a copy of `s` counts for against [`BUDGET`]: a part of a type
/// takes about 64 bytes.
fn string_parts(s: &str) -> usize {
    s.len() / 64
}

impl Code for String {
    fn put(&self, w: &mut Writer<'_>) {
        w.copied = w.copied.saturating_add(string_parts(self));
        w.str(self);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let s = r.str()?;
        r.copied = r.copied.saturating_add(string_parts(&s));
        (r.copied <= BUDGET).then(|| s.to_string())
    }
}

impl Code for Rc<str> {
    fn put(&self, w: &mut Writer<'_>) {
        w.str(self);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        r.str()
    }
}

impl Code for &'static str {
    fn put(&self, w: &mut Writer<'_>) {
        w.str(self);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let i = r.index()?;
        let known = r.names.get_mut(i)?;
        if known.is_none() {
            *known = Some(name(r.strs.get(i)?));
        }
        *known
    }
}

/// A span of the file the entry is for, whose text its key holds.
impl Code for Span {
    fn put(&self, w: &mut Writer<'_>) {
        self.start.put(w);
        self.end.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(Span {
            start: u32::get(r)?,
            end: u32::get(r)?,
        })
    }
}

impl<T: Code> Code for Option<T> {
    fn put(&self, w: &mut Writer<'_>) {
        self.is_some().put(w);
        if let Some(x) = self {
            x.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(if bool::get(r)? {
            Some(T::get(r)?)
        } else {
            None
        })
    }
}

impl<A: Code, B: Code> Code for (A, B) {
    fn put(&self, w: &mut Writer<'_>) {
        self.0.put(w);
        self.1.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some((A::get(r)?, B::get(r)?))
    }
}

impl<A: Code, B: Code, C: Code> Code for (A, B, C) {
    fn put(&self, w: &mut Writer<'_>) {
        self.0.put(w);
        self.1.put(w);
        self.2.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some((A::get(r)?, B::get(r)?, C::get(r)?))
    }
}

impl<T: Code> Code for Vec<T> {
    fn put(&self, w: &mut Writer<'_>) {
        w.num(self.len() as u64);
        for x in self {
            x.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let n = r.count()?;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(T::get(r)?);
        }
        Some(out)
    }
}

impl Code for Box<[bool]> {
    fn put(&self, w: &mut Writer<'_>) {
        w.num(self.len() as u64);
        for b in self {
            b.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Vec::get(r).map(Vec::into_boxed_slice)
    }
}

impl<K: Code + Eq + Hash, V: Code> Code for HashMap<K, V> {
    fn put(&self, w: &mut Writer<'_>) {
        w.num(self.len() as u64);
        for (k, v) in self {
            k.put(w);
            v.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let n = r.count()?;
        let mut out = HashMap::with_capacity(n);
        for _ in 0..n {
            out.insert(K::get(r)?, V::get(r)?);
        }
        Some(out)
    }
}

impl<K: Code + Eq + Hash> Code for HashSet<K> {
    fn put(&self, w: &mut Writer<'_>) {
        w.num(self.len() as u64);
        for k in self {
            k.put(w);
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let n = r.count()?;
        let mut out = HashSet::with_capacity(n);
        for _ in 0..n {
            out.insert(K::get(r)?);
        }
        Some(out)
    }
}

impl Code for Ty {
    fn put(&self, w: &mut Writer<'_>) {
        let (i, nodes) = w.ty(self, 0);
        w.copied = w.copied.saturating_add(nodes);
        w.num(i);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let i = r.index()?;
        let held = r.tys.get(i)?;
        r.copied = r.copied.saturating_add(held.nodes);
        r.levels = r.levels.max(held.levels);
        (r.copied <= BUDGET).then(|| held.ty.clone())
    }
}

impl Code for Def {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Def::Prelude(name) => {
                w.byte(0);
                name.put(w);
            }
            Def::Pkg { module, name } => {
                w.byte(1);
                module.put(w);
                name.put(w);
            }
            Def::Std(module, name) => {
                w.byte(2);
                module.put(w);
                name.put(w);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(match r.byte()? {
            0 => Def::Prelude(Code::get(r)?),
            1 => Def::Pkg {
                module: Code::get(r)?,
                name: Code::get(r)?,
            },
            2 => Def::Std(Code::get(r)?, Code::get(r)?),
            _ => return None,
        })
    }
}

impl Code for ParamId {
    fn put(&self, w: &mut Writer<'_>) {
        let ParamId {
            unit,
            owner,
            index,
            name,
        } = self;
        // The std and prelude signatures count their units down from
        // `usize::MAX`, and no edit moves their owners.
        let std = *unit >= w.places.len();
        std.put(w);
        if std {
            (usize::MAX - unit).put(w);
            owner.put(w);
        } else {
            w.place(*unit, *owner);
        }
        index.put(w);
        name.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let (unit, owner) = if bool::get(r)? {
            (usize::MAX - usize::get(r)?, u32::get(r)?)
        } else {
            r.place()?
        };
        Some(ParamId {
            unit,
            owner,
            index: Code::get(r)?,
            name: Code::get(r)?,
        })
    }
}

impl Code for Item {
    fn put(&self, w: &mut Writer<'_>) {
        let Item {
            unit,
            span,
            kind,
            public,
            node,
            fields,
            owner,
        } = self;
        w.place(*unit, *node);
        w.place(*unit, *owner);
        // The span is the name's, before any body of the declaration's.
        let from = w.places.start(*unit, *node);
        match from.and_then(|from| span.start.checked_sub(from)) {
            Some(at) => at.put(w),
            None => w.failed = true,
        }
        span.end.saturating_sub(span.start).put(w);
        kind.put(w);
        public.put(w);
        fields.put(w);
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        let (unit, node) = r.place()?;
        let (_, owner) = r.place()?;
        let start = r.places.start(unit, node)?.checked_add(u32::get(r)?)?;
        let end = start.checked_add(u32::get(r)?)?;
        Some(Item {
            unit,
            span: Span { start, end },
            kind: Code::get(r)?,
            public: Code::get(r)?,
            node,
            fields: Code::get(r)?,
            owner,
        })
    }
}

impl Code for RefineOf {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            RefineOf::Pkg { unit, decl } => {
                w.byte(0);
                w.place(*unit, *decl);
            }
            RefineOf::Prelude(name) => {
                w.byte(1);
                name.put(w);
            }
            RefineOf::Std(module, name) => {
                w.byte(2);
                module.put(w);
                name.put(w);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Option<Self> {
        Some(match r.byte()? {
            0 => {
                let (unit, decl) = r.place()?;
                RefineOf::Pkg { unit, decl }
            }
            1 => RefineOf::Prelude(Code::get(r)?),
            2 => RefineOf::Std(Code::get(r)?, Code::get(r)?),
            _ => return None,
        })
    }
}

/// Codes [`Reach`]: a byte for the variant, then its fields. `Refine` and
/// `Record`, whose node a body edit moves, are written out by hand.
macro_rules! reach {
    ($($n:literal $v:ident $(($x:ident))? $({ $($f:ident),* })?;)*) => {
        impl Code for Reach {
            fn put(&self, w: &mut Writer<'_>) {
                match self {
                    Reach::Refine { unit, decl, taken } => {
                        w.byte(0);
                        w.place(*unit, *decl);
                        taken.put(w);
                    }
                    Reach::Record { unit, decl, how } => {
                        w.byte(20);
                        w.place(*unit, *decl);
                        how.put(w);
                    }
                    $(Reach::$v $(($x))? $({ $($f),* })? => {
                        w.byte($n);
                        $($x.put(w);)?
                        $($($f.put(w);)*)?
                    })*
                }
            }
            fn get(r: &mut Reader<'_>) -> Option<Self> {
                Some(match r.byte()? {
                    0 => {
                        let (unit, decl) = r.place()?;
                        Reach::Refine { unit, decl, taken: Code::get(r)? }
                    }
                    20 => {
                        let (unit, decl) = r.place()?;
                        Reach::Record { unit, decl, how: Code::get(r)? }
                    }
                    $($n => {
                        $(let $x = Code::get(r)?;)?
                        Reach::$v $(($x))? $({ $($f: Code::get(r)?),* })?
                    })*
                    _ => return None,
                })
            }
        }
    };
}
reach! {
    1 Item(item);
    2 Method { iface, member, taken };
    3 Dependency;
    4 StdContract;
    5 Dispatch(item);
    6 Hub(iface);
    7 Foreign;
    8 MaybeForeign;
    9 Taken(item);
    10 TakenDependency;
    11 ValueCall;
    12 EscapeCall { hands, ungated };
    13 Escaped { item, gated };
    14 EscapedAll { gated };
    15 Open;
    16 DecodeParam(param);
    17 Instance { callee, targs, taken };
    18 BoundDispatch { param, iface, member, taken };
    19 Proved(item);
}

/// Codes [`Facts`]. `interval`, `item_changes` and `req_calls` are for the
/// commands that keep nothing: a file that has one is not kept.
macro_rules! facts {
    ($($f:ident),* $(,)?) => {
        impl Code for Facts {
            fn put(&self, w: &mut Writer<'_>) {
                let Facts { interval, item_changes, req_calls, $($f),* } = self;
                w.failed |= interval.is_some()
                    || !item_changes.is_empty()
                    || !req_calls.is_empty();
                $($f.put(w);)*
            }
            fn get(r: &mut Reader<'_>) -> Option<Self> {
                Some(Facts {
                    interval: None,
                    item_changes: Vec::new(),
                    req_calls: Vec::new(),
                    $($f: Code::get(r)?),*
                })
            }
        }
    };
}
facts!(
    conversions,
    items,
    receivers,
    mut_receivers,
    fields,
    loose_fields,
    int_consts,
    std_ctors,
    test_methods,
    ctors,
    ctor_values,
    lits,
    std,
    proved,
    ensures_proved,
    invariants,
    old_calls,
    clause_results,
    leading_io,
    show_names,
    refine_of,
    targs,
    noalloc,
    notrap,
    dispatch,
    iface_makes,
    ops,
    arith,
    fits,
    known,
    show_tys,
    loop_tys,
    is_pats,
    ctor_pats,
    bindings,
    causes,
    moves,
    lambda_takes,
    captured_fields,
    lambda_tys,
    value_tys,
);

#[cfg(test)]
mod tests {
    use super::*;

    const UNIT: &[u8] = &[2];

    /// The record of a tuple of the types numbered `parts`.
    fn tuple(parts: &[u64]) -> Vec<u8> {
        let mut out = vec![5];
        for &n in [parts.len() as u64].iter().chain(parts) {
            put_num(&mut out, n);
        }
        out
    }

    /// An entry whose table of types is `types` and whose values have the
    /// types numbered `uses`.
    fn entry(types: &[Vec<u8>], uses: &[u64]) -> Vec<u8> {
        let empty = write(&FileTypes::default(), &Places::new(&[])).expect("an empty entry");
        // Two empty tables, and last the count of `value_tys`.
        let body = empty
            .strip_prefix(&[0, 0])
            .and_then(|b| b.strip_suffix(&[0]));
        let mut out = vec![0];
        put_num(&mut out, types.len() as u64);
        out.extend(types.concat());
        out.extend(body.expect("nothing in it"));
        put_num(&mut out, uses.len() as u64);
        for (value, &ty) in (0..).zip(uses) {
            put_num(&mut out, value);
            put_num(&mut out, ty);
        }
        out
    }

    fn reads(bytes: &[u8]) -> bool {
        read(bytes, &Places::new(&[])).is_some()
    }

    /// `Unit`, then `n` types, each a tuple of `times` of the one before.
    fn nested(n: u32, times: usize) -> Vec<Vec<u8>> {
        let tuples = (0..u64::from(n)).map(|of| tuple(&vec![of; times]));
        [UNIT.to_vec()].into_iter().chain(tuples).collect()
    }

    fn values(tys: impl IntoIterator<Item = Ty>) -> FileTypes {
        let facts = Facts {
            value_tys: (0..).zip(tys).collect(),
            ..Facts::default()
        };
        (Vec::new(), Vec::new(), facts)
    }

    #[test]
    fn a_table_of_types_that_double_is_not_read() {
        assert!(reads(&entry(&nested(10, 2), &[10])));
        assert!(!reads(&entry(&nested(BUDGET.ilog2() + 1, 2), &[])));
    }

    #[test]
    fn a_big_type_is_not_read_over_and_over() {
        let uses = |n: usize| entry(&nested(14, 2), &vec![14; n]);
        assert!(reads(&uses(2)));
        assert!(!reads(&uses(BUDGET >> 14)));
    }

    #[test]
    fn a_type_nested_past_the_limit_is_not_read() {
        let most = MAX_DEPTH as u32;
        assert!(reads(&entry(&nested(most, 1), &[u64::from(most)])));
        assert!(!reads(&entry(&nested(most + 1, 1), &[])));
    }

    #[test]
    fn a_type_nested_past_the_limit_is_not_written() {
        let nested = |n| (0..n).fold(Ty::Unit, |t, _| Ty::Tuple(vec![t]));
        let bytes = |n| write(&values([nested(n)]), &Places::new(&[]));
        assert!(reads(&bytes(MAX_DEPTH).expect("at the limit")));
        assert!(bytes(MAX_DEPTH + 1).is_none());
    }

    /// The writer counts as the reader does: what it writes reads back.
    #[test]
    fn an_entry_is_written_up_to_the_budget() {
        let wide = || Ty::Tuple(vec![Ty::Unit; 1023]);
        // 1023 for the table's copy of the units, 1024 for each value.
        let filled = |units| {
            let tuples = (0..BUDGET / 1024 - 1).map(|_| wide());
            let typed = values(tuples.chain(vec![Ty::Unit; units]));
            write(&typed, &Places::new(&[]))
        };
        assert!(reads(&filled(1).expect("at the budget")));
        assert!(filled(2).is_none());
    }

    #[test]
    fn a_long_string_is_not_copied_over_and_over() {
        let shown = |n: u32| {
            let facts = Facts {
                show_names: (0..n).map(|i| (i, "x".repeat(1 << 16))).collect(),
                ..Facts::default()
            };
            write(&(Vec::new(), Vec::new(), facts), &Places::new(&[]))
        };
        assert!(reads(&shown(2).expect("within the budget")));
        assert!(shown((1 << 10) + 1).is_none());
        // As a forged entry has it: a short one's count of uses, grown.
        let mut r = Reader {
            places: &Places::new(&[]),
            bytes: &[0; (1 << 10) + 1],
            strs: vec!["x".repeat(1 << 16).into()],
            names: vec![None],
            tys: Vec::new(),
            copied: 0,
            levels: 0,
        };
        assert!((0..=1 << 10).any(|_| String::get(&mut r).is_none()));
    }
}
