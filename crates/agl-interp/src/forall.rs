//! `t.forall<T>(body)` (DOC-SPEC 12, "Tests"; DOC-SPEC 4 for the numeric
//! edges; design `037-doc-examples-and-forall.md`): the body runs over
//! values generated from `T`'s codec, each run with its own `Test` and a
//! fresh simulated world; the first failing value is shrunk greedily and
//! reported with the run's seed.
//!
//! A type with at most [`FEW`] values has every one tried, in order
//! ([`Few`]). Of any other, [`RUNS`] values are drawn from the test's own
//! SplitMix64 stream ([`World::forall`]), separate from the scheduler's and
//! `Rand`'s. Runs 0 and 1 (and 2 when `T` holds an unrefined `Float`) take
//! the edges of every numeric leaf; run `k` has size `k`, which bounds
//! lengths, and the integers and floats drawn near zero. The other integers
//! come from the constants of the code under test ([`constants::of`]) and
//! from the whole range ([`Gen::int_in`]; DOC-SPEC 12, "Generated
//! integers"; design `1091-generated-integers.md`). A set that takes only
//! integers near zero is a near one; one that may take any is a far one.
//!
//! Contract and law tests (DOC-SPEC 12, "Contracts"; design 427) take
//! argument sets from the same generators: a set `requires` refuses is
//! discarded, an accepted one is called, and a trap fails the test and is
//! shrunk as a `t.forall` value is. A first round of [`DRAWS`] sets that
//! accepts fewer than [`RUNS`] is followed by one of near sets alone, which
//! counts from 0. E0830 is over 90% of that second round discarded, or
//! every set of the few there are.
//!
//! Each outermost run of a `t.forall` body, and each call of a contract
//! test, has the whole step budget ([`Interp::metered`]). The far ones of a
//! test share a [`FAR_SHARE`]th of it: the one that runs out is given up,
//! and every later set is near.

use crate::constants;
use crate::counted::Counted;
use crate::eval::{self, Eval, Flow, Interp, Report, Stop, fail, internal, refine_holds};
use crate::limits::Meter;
use crate::ordered::Ordered;
use crate::table::{HashTable, Keys};
use crate::value::{self, Text, Value, equal};
use crate::world::{Draw as _, SplitMix64, World, WorldRef};
use agl_ir::pattern::{Draws, Pattern};
use agl_ir::{
    Codec, CodecId, ContractTest, FloatTy, FuncId, Holds, IntTy, Loc, MAX_REFINEMENT_LEVELS, OrdBy,
    Program, Refine, TestKind, TypeArgs, TypeId,
};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::sync::Arc;

/// How many runs a `t.forall` makes before it passes, unless its type has
/// few values.
const RUNS: u64 = 100;
/// The most values a type, or argument sets a function, may have for every
/// one to be tried.
const FEW: u64 = 1_000;
/// The far runs of one test have this share of its step budget together: a
/// correct function may be slow for a large integer it accepts (design 1091,
/// GI-8).
const FAR_SHARE: u64 = 10;
/// How many body runs, and values a false invariant refuses, shrinking may
/// spend.
const SHRINK_RUNS: u32 = 1_000;
/// From this depth on, a generator takes the shortest way out: `None`, the
/// smallest length, a variant with the fewest fields.
const DEEP: u32 = 8;
/// Past this many nodes in one value, the generator takes the shortest way
/// out too, so a sum with many recursive fields stays small.
const MAX_NODES: u32 = 2_000;
/// How many times the fields of a record are drawn again as the first ones
/// were, when its invariant is false, before they are drawn near zero.
const FAR_DRAWS: u64 = 10;
/// How many draws of a record's fields follow the [`FAR_DRAWS`], with the
/// first draw of all counted here.
const RECORD_DRAWS: u64 = 100;
/// Past this many nodes thrown away by false invariants in one value, the
/// generator takes the shortest way out as well: a recursive record whose
/// clause names the records inside would else draw them again at every
/// level, 109 times each.
const MAX_WASTED: u32 = 20_000;
/// Past this many, no value is found. A record whose clause names the
/// record inside it draws that one again with it, at every level.
const MAX_THROWN: u32 = 1_000_000;
/// Past this depth a value is not generated: its type has none that
/// shallow.
const MAX_DEPTH: u32 = 64;
/// The longest `String`, `Bytes` or `List` a refinement may ask for.
const MAX_LEN: i128 = 10_000;
/// Sequences longer than this shrink by halves and dropped elements only,
/// not by shrinking each element.
const SMALL_SEQ: usize = 32;
/// The longest debug text the failure line prints of a value.
const SHOWN: usize = 200;
/// The non-ASCII scalars a generated `String` draws one in ten from.
const NON_ASCII: [char; 8] = ['é', 'ß', 'ñ', 'Ω', 'ж', '中', 'あ', '😀'];
/// How many argument sets a contract test draws at most in each of its two
/// rounds (decision TG-2; design 1091, GI-3).
const DRAWS: u64 = 1_000;
/// How many walks a `matching` refinement takes before no value is found.
const WALKS: u32 = 100;
/// The most instructions one pattern walk runs.
const WALK_STEPS: usize = 4_096;

/// What a `t.forall` is called in the text of a type with no value.
const FORALL: &str = "t.forall";

/// Which fixed edge a run takes, for runs 0 to 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    /// Every numeric leaf at its smallest value.
    Low,
    /// At its largest; an unrefined `Float` at `NaN`, the top of its order.
    High,
    /// As `High`, but an unrefined `Float` at `+inf`.
    Top,
}

/// Why no value was generated.
#[derive(Clone, Debug)]
enum GenError {
    /// A broken invariant of the toolchain.
    Internal(String),
    /// A type the generators do not reach: the test is not built.
    NotBuilt(String),
    /// No value met the refinement (TG-5) or the invariant of type `name`.
    Unmet(String),
    /// A package `cmp` ordering a sorted type, or an invariant, stopped.
    Stopped(eval::Failure),
}

/// The package code a generator runs.
trait Asks {
    /// How two items or keys of a sorted type are ordered.
    fn order(&mut self, ord: OrdBy, a: &Value, b: &Value) -> Result<Ordering, GenError>;
    /// Whether a record made of `fields` holds its invariant `h`; one whose
    /// clause traps does not, since no program can build it (TI-7).
    fn holds(&mut self, h: &Holds, fields: &[Value]) -> Result<bool, GenError>;
}

/// [`Asks`] answered by the interpreter, for a value drawn at `loc`.
struct Runner<'i, 'p> {
    interp: &'i mut Interp<'p>,
    loc: Loc,
}

/// `r`'s value, or the stop that ends the draw.
fn asked<T>(r: Eval<T>) -> Result<T, GenError> {
    match r {
        Ok(v) => Ok(v),
        Err(Flow::Fail(f)) => Err(GenError::Stopped(f)),
        Err(_) => Err(GenError::Internal(
            "internal error: a generator's call that left by a jump".into(),
        )),
    }
}

impl Asks for Runner<'_, '_> {
    fn order(&mut self, ord: OrdBy, a: &Value, b: &Value) -> Result<Ordering, GenError> {
        let outer = self.interp.ord.replace(ord);
        let r = self.interp.order(a, b, self.loc);
        self.interp.ord = outer;
        asked(r)
    }

    fn holds(&mut self, h: &Holds, fields: &[Value]) -> Result<bool, GenError> {
        asked(self.interp.keeps(h, fields, self.loc))
    }
}

/// The bounds refinements push down onto a generator.
#[derive(Clone, Copy, Debug, Default)]
struct Bounds {
    int: (Option<i128>, Option<i128>),
    /// Low, high, and whether the high is inclusive.
    float: (Option<f64>, Option<f64>, bool),
    len: (Option<i128>, Option<i128>),
}

impl Bounds {
    /// These bounds narrowed by `check`.
    fn with(mut self, check: &Refine) -> Bounds {
        let max = |a: Option<i128>, b: Option<i128>| match (a, b) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let min = |a: Option<i128>, b: Option<i128>| match (a, b) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        match check {
            Refine::Int { low, high } => {
                self.int = (max(self.int.0, *low), min(self.int.1, *high));
            }
            Refine::Len { low, high } | Refine::Matching { low, high, .. } => {
                self.len = (max(self.len.0, *low), min(self.len.1, *high));
            }
            Refine::Float {
                low,
                high,
                high_inclusive,
            } => {
                self.float.0 = match (self.float.0, *low) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                self.float = match (self.float.1, *high) {
                    (Some(a), Some(b)) if b < a => (self.float.0, Some(b), *high_inclusive),
                    (Some(a), Some(b)) if b == a => {
                        (self.float.0, Some(a), self.float.2 && *high_inclusive)
                    }
                    (None, Some(b)) => (self.float.0, Some(b), *high_inclusive),
                    _ => self.float,
                };
            }
        }
        self
    }

    /// The integers in range `(lo, hi)` these bounds allow.
    fn ints(&self, (lo, hi): (i128, i128)) -> (i128, i128) {
        (
            self.int.0.map_or(lo, |l| l.max(lo)),
            self.int.1.map_or(hi, |h| h.min(hi)),
        )
    }

    fn unrefined_float(&self) -> bool {
        self.float.0.is_none() && self.float.1.is_none()
    }

    /// Whether length `n` lies within the `len` bounds.
    fn fits(&self, n: usize) -> bool {
        let n = i128::try_from(n).unwrap_or(i128::MAX);
        self.len.0.is_none_or(|l| n >= l) && self.len.1.is_none_or(|h| n <= h)
    }
}

/// The not-built failure for a type the generators do not reach.
fn no_value(what: &str) -> GenError {
    GenError::NotBuilt(format!(
        "not built yet in the bootstrap interpreter: generators for {what}"
    ))
}

/// Range `r`, unless it holds no integer.
fn nonempty(r: (i128, i128)) -> Result<(i128, i128), GenError> {
    if r.0 <= r.1 {
        Ok(r)
    } else {
        Err(no_value("a refinement outside its type's range"))
    }
}

/// How one value, or argument set, is drawn.
#[derive(Clone, Copy)]
struct Pick<'a> {
    size: u64,
    edge: Option<Edge>,
    /// The integers the code under test names: sorted, each once.
    consts: &'a [i128],
    /// Integers come only from the ends of their range and, nearest zero,
    /// the window of their size.
    near: bool,
}

/// The generator of one `t.forall` run: the program's codecs, the stream,
/// how many nodes the value has so far, how many a false invariant threw
/// away, and what runs the package code it needs.
struct Gen<'a, 'o> {
    prog: &'a Program,
    /// How the `Map`s and `Set`s it makes place their keys.
    keys: Keys,
    rng: SplitMix64,
    /// See [`Pick::consts`].
    consts: &'a [i128],
    /// See [`Pick::near`]. Redraws set it, so a clause or a distinct item
    /// that only small integers satisfy is still found.
    near: bool,
    nodes: u32,
    wasted: u32,
    asks: &'o mut (dyn Asks + 'o),
}

impl Draws for Gen<'_, '_> {
    fn below(&mut self, n: u64) -> u64 {
        let top = i128::from(n.max(1)) - 1;
        u64::try_from(self.int(0, top)).unwrap_or(0)
    }

    fn scalar(&mut self) -> char {
        Gen::scalar(self)
    }
}

impl Gen<'_, '_> {
    fn int(&mut self, low: i128, high: i128) -> i128 {
        self.rng.int(low, high).unwrap_or(low)
    }

    /// A value of codec `c` at size `s`.
    fn value(
        &mut self,
        c: CodecId,
        s: u64,
        edge: Option<Edge>,
        b: Bounds,
        depth: u32,
    ) -> Result<Value, GenError> {
        if depth > MAX_DEPTH {
            return Err(no_value("a type with no value this shallow"));
        }
        self.nodes = self.nodes.saturating_add(1);
        let deep = depth >= DEEP || self.nodes > MAX_NODES || self.wasted > MAX_WASTED;
        let half = s / 2;
        let prog = self.prog;
        let Some(codec) = prog.codecs.get(c as usize) else {
            return Err(GenError::Internal(
                "internal error: an unknown codec".into(),
            ));
        };
        let v = match codec {
            Codec::Unit => Value::Unit,
            Codec::Bool => Value::Bool(match edge {
                Some(Edge::Low) => false,
                Some(_) => true,
                None => self.int(0, 1) == 1,
            }),
            Codec::Char => Value::Char(match edge {
                Some(Edge::Low) => '\0',
                Some(_) => char::MAX,
                None => match self.int(0, 19) {
                    0 => '\0',
                    1 => char::MAX,
                    _ => self.scalar(),
                },
            }),
            Codec::Int(ty) => Value::Int(self.int_in(nonempty(b.ints(ty.range()))?, s, edge), *ty),
            Codec::Instant => {
                Value::Instant(self.int_in(nonempty(b.ints(IntTy::Int.range()))?, s, edge))
            }
            Codec::Duration => {
                Value::Duration(self.int_in(nonempty(b.ints(IntTy::Int.range()))?, s, edge))
            }
            Codec::Float(ty) => Value::Float(self.float_in(*ty, &b, s, edge), *ty),
            Codec::Str => Value::string(&self.text(s, &b, edge)?),
            Codec::Bytes => {
                let n = self.length(s, 20, &b, edge)?;
                let bytes = (0..n)
                    .map(|_| u8::try_from(self.int(0, 255)).unwrap_or(0))
                    .collect();
                Value::Bytes(Text::new(bytes))
            }
            Codec::List(item) => {
                let n = if deep {
                    self.length(0, 0, &b, Some(Edge::Low))?
                } else {
                    self.length(s, 10, &b, edge)?
                };
                let mut xs = Vec::with_capacity(n);
                for _ in 0..n {
                    xs.push(self.value(*item, half, edge, Bounds::default(), depth + 1)?);
                }
                Value::list(xs)
            }
            Codec::Tuple(cs) => {
                let mut xs = Vec::with_capacity(cs.len());
                for &c in cs {
                    xs.push(self.value(c, s, edge, Bounds::default(), depth + 1)?);
                }
                Value::Tuple(Arc::new(xs))
            }
            Codec::Record {
                ty,
                targs,
                fields,
                holds,
            } => {
                let xs = match holds {
                    Some(h) => self.holding(h, fields, s, edge, depth)?,
                    None => self.fields(fields, s, edge, depth)?,
                };
                Value::built(*ty, *targs, None, xs)
            }
            Codec::Newtype { ty, targs, inner } => {
                let x = self.value(*inner, s, edge, Bounds::default(), depth + 1)?;
                Value::built(*ty, *targs, None, vec![x])
            }
            Codec::Option { some, .. } => {
                // The edge runs take `Some`, so the leaves inside reach
                // their edges.
                let none = deep || (edge.is_none() && self.int(0, 3) == 0);
                let opt = prog.prelude.option;
                if none {
                    Value::data(opt, Some(1), Vec::new())
                } else {
                    let x = self.value(*some, s, edge, Bounds::default(), depth + 1)?;
                    Value::data(opt, Some(0), vec![x])
                }
            }
            Codec::Sum {
                ty,
                targs,
                variants,
            } => {
                let fewest = variants.iter().map(Vec::len).min().unwrap_or(0);
                let open: Vec<usize> = (0..variants.len())
                    .filter(|&k| !deep || variants.get(k).is_some_and(|f| f.len() == fewest))
                    .collect();
                let last = i128::try_from(open.len()).unwrap_or(0) - 1;
                if last < 0 {
                    return Err(no_value("a sum with no variant"));
                }
                let pick = usize::try_from(self.int(0, last)).unwrap_or(0);
                let k = open.get(pick).copied().unwrap_or(0);
                let mut xs = Vec::new();
                for &c in variants.get(k).map(Vec::as_slice).unwrap_or_default() {
                    xs.push(self.value(c, half, edge, Bounds::default(), depth + 1)?);
                }
                Value::built(*ty, *targs, u32::try_from(k).ok(), xs)
            }
            Codec::Refine { name, .. } => {
                if let Some((pattern, within, checks)) = matching_chain(prog, c, b) {
                    return self.matched(name, &pattern, &within, &checks, s, edge);
                }
                // The levels are folded here, so a refinement does not
                // count toward the value's depth.
                let Some((root, within, levels)) = refine_chain(prog, c, b) else {
                    return Err(no_value("a chain of refinements with no root"));
                };
                let v = self.value(root, s, edge, within, depth + 1)?;
                // The deepest level's check first, as each level is built
                // on the one below.
                if let Some((name, _)) = levels.iter().rev().find(|(_, k)| !refine_holds(k, &v)) {
                    return Err(GenError::Unmet((*name).to_string()));
                }
                v
            }
            Codec::Set(item) | Codec::TreeSet { item, .. } => {
                let n = if deep {
                    self.length(0, 0, &b, Some(Edge::Low))?
                } else {
                    self.length(s, 10, &b, edge)?
                };
                let ord = match codec {
                    Codec::TreeSet { ord, .. } => Some(*ord),
                    _ => None,
                };
                let xs = self.distinct(n, ord, edge, |g, e, more| {
                    g.value(*item, half + more, e, Bounds::default(), depth + 1)
                })?;
                match ord {
                    Some(_) => Value::TreeSet(Counted::new(Ordered::from_sorted(xs))),
                    None => Value::Set(Counted::new(self.keys.table(xs))),
                }
            }
            Codec::Map { key, value, .. } | Codec::TreeMap { key, value, .. } => {
                let n = if deep {
                    self.length(0, 0, &b, Some(Edge::Low))?
                } else {
                    self.length(s, 10, &b, edge)?
                };
                let ord = match codec {
                    Codec::TreeMap { ord, .. } => Some(*ord),
                    _ => None,
                };
                let keys = self.distinct(n, ord, edge, |g, e, more| {
                    g.value(*key, half + more, e, Bounds::default(), depth + 1)
                })?;
                let mut es = Vec::with_capacity(keys.len());
                for k in keys {
                    es.push((
                        k,
                        self.value(*value, half, edge, Bounds::default(), depth + 1)?,
                    ));
                }
                match ord {
                    Some(_) => Value::TreeMap(Counted::new(Ordered::from_sorted(es))),
                    None => Value::Map(Counted::new(self.keys.table(es))),
                }
            }
            Codec::Value => self.json_value(c, s, edge, deep, depth)?,
            Codec::Union(cs) => {
                let last = i128::try_from(cs.len()).unwrap_or(0) - 1;
                if last < 0 {
                    return Err(GenError::Internal(
                        "internal error: an error union with no member".into(),
                    ));
                }
                let k = usize::try_from(self.int(0, last)).unwrap_or(0);
                let Some(&m) = cs.get(k) else {
                    return Err(GenError::Internal(
                        "internal error: an error union member out of range".into(),
                    ));
                };
                self.value(m, s, edge, Bounds::default(), depth + 1)?
            }
            Codec::Unsupported(why) => return Err(GenError::NotBuilt(why.clone())),
        };
        Ok(v)
    }

    /// A value for each of a record's `fields`, at size `s`.
    fn fields(
        &mut self,
        fields: &[CodecId],
        s: u64,
        edge: Option<Edge>,
        depth: u32,
    ) -> Result<Vec<Value>, GenError> {
        (fields.iter())
            .map(|&c| self.value(c, s, edge, Bounds::default(), depth + 1))
            .collect()
    }

    /// The value of a field of codec `c` of a record with invariant `h`,
    /// and its nodes. Past [`MAX_THROWN`] the outermost record is the one
    /// with no value: the clauses inside it may each be easy to meet.
    fn field(
        &mut self,
        h: &Holds,
        c: CodecId,
        s: u64,
        edge: Option<Edge>,
        depth: u32,
    ) -> Result<(Value, u32), GenError> {
        let before = self.nodes;
        match self.value(c, s, edge, Bounds::default(), depth + 1) {
            Ok(v) => Ok((v, self.nodes.saturating_sub(before))),
            Err(GenError::Unmet(_)) if self.wasted > MAX_THROWN => {
                Err(GenError::Unmet(h.name.clone()))
            }
            Err(e) => Err(e),
        }
    }

    /// The fields of a record that hold its invariant `h`: all drawn once,
    /// then those the clause names drawn again until it holds,
    /// [`FAR_DRAWS`] and [`RECORD_DRAWS`] draws at most (designs 937,
    /// 1091). The other fields are kept, so that records inside records add
    /// their draws up rather than multiply them. Only the first draw takes
    /// `edge`, and only it and the [`FAR_DRAWS`] after it take `s` and any
    /// integer. The rest are near zero, and their sizes fall to 0 from the
    /// largest a run has, faster at first: a clause may need a value larger
    /// than an early run's size gives, and many hold only for small ones.
    fn holding(
        &mut self,
        h: &Holds,
        fields: &[CodecId],
        s: u64,
        edge: Option<Edge>,
        depth: u32,
    ) -> Result<Vec<Value>, GenError> {
        // An error ends the whole draw, so it may leave `near` set.
        let near = self.near;
        let mut xs = Vec::with_capacity(fields.len());
        // The nodes of each field the clause names.
        let mut sizes = Vec::with_capacity(h.reads.len());
        for (i, &c) in fields.iter().enumerate() {
            let (x, n) = self.field(h, c, s, edge, depth)?;
            xs.push(x);
            if h.reads.contains(&i) {
                sizes.push(n);
            }
        }
        for left in (0..FAR_DRAWS + RECORD_DRAWS).rev() {
            if self.asks.holds(h, &xs)? {
                self.near = near;
                return Ok(xs);
            }
            let thrown = sizes.drain(..).fold(0u32, u32::saturating_add);
            self.wasted = self.wasted.saturating_add(thrown);
            self.nodes = self.nodes.saturating_sub(thrown);
            // The clause is pure: with no field to draw again it stays false.
            if left == 0 || h.reads.is_empty() || self.wasted > MAX_THROWN {
                break;
            }
            let s = if left >= RECORD_DRAWS {
                s
            } else {
                self.near = true;
                let whole = (RECORD_DRAWS - 1).pow(2).max(1);
                (RUNS - 1) * (left - 1).pow(2) / whole
            };
            for &i in &h.reads {
                if let (Some(slot), Some(&c)) = (xs.get_mut(i), fields.get(i)) {
                    let (x, n) = self.field(h, c, s, None, depth)?;
                    *slot = x;
                    sizes.push(n);
                }
            }
        }
        Err(GenError::Unmet(h.name.clone()))
    }

    /// An integer in `lo..=hi`: an edge on the edge runs; else one in ten
    /// an edge (low, high, or 0 when in range). Of the rest, half are one of
    /// [`Self::consts`], when the range has any; half of what is left is
    /// [`Self::wide`]; the others are uniform within `s² + s` of the range's
    /// integer nearest zero. When [`Self::near`] they are all uniform within
    /// `s² + s` of zero, or of `lo` when the range has none of those: the
    /// rule from before constants and [`Self::wide`], so what it could
    /// satisfy still is.
    fn int_in(&mut self, (lo, hi): (i128, i128), s: u64, edge: Option<Edge>) -> i128 {
        match edge {
            Some(Edge::Low) => return lo,
            Some(Edge::High | Edge::Top) => return hi,
            None => {}
        }
        if self.int(0, 9) == 0 {
            return match self.int(0, 2) {
                0 => lo,
                1 => hi,
                _ if lo <= 0 && 0 <= hi => 0,
                _ => lo,
            };
        }
        let s = i128::from(s);
        let w = s.saturating_mul(s).saturating_add(s);
        if self.near {
            let (a, z) = (lo.max(-w), hi.min(w));
            return if a <= z {
                self.int(a, z)
            } else {
                self.int(lo, hi.min(lo.saturating_add(w)))
            };
        }
        // The integer of the range nearest zero.
        let o = 0.max(lo).min(hi);
        let all = self.consts;
        let from = all.partition_point(|&c| c < lo);
        let to = all.partition_point(|&c| c <= hi);
        let inside = all.get(from..to).unwrap_or_default();
        if !inside.is_empty() && self.int(0, 1) == 0 {
            let k = Draws::below(self, inside.len() as u64);
            return usize::try_from(k)
                .ok()
                .and_then(|k| inside.get(k))
                .map_or(o, |&c| c);
        }
        if self.int(0, 1) == 0 {
            return self.wide((lo, hi), o);
        }
        self.int(lo.max(o.saturating_sub(w)), hi.min(o.saturating_add(w)))
    }

    /// An integer in `lo..=hi` at a distance from `o`, which is in it, that
    /// is as likely to have one number of bits as another: so each order of
    /// magnitude is met, and no size bounds it.
    fn wide(&mut self, (lo, hi): (i128, i128), o: i128) -> i128 {
        // No integer type has over 64 bits, so none of this overflows.
        let (down, up) = (o - lo, hi - o);
        let above = down == 0 || (up > 0 && self.int(0, 1) == 1);
        let room = if above { up } else { down };
        let bits = self.int(0, i128::from(i128::BITS - room.leading_zeros()));
        // The distances of `bits` bits end below `top`: 0 alone for none.
        let top = 1i128 << bits;
        let d = self.int(top / 2, room.min(top - 1));
        if above { o + d } else { o - d }
    }

    /// A float within the bounds: the edges of the edge runs, else finite
    /// and drawn as `int_in` draws an integer.
    fn float_in(&mut self, ty: FloatTy, b: &Bounds, s: u64, edge: Option<Edge>) -> f64 {
        let unrefined = b.unrefined_float();
        let lo = b.float.0.unwrap_or(f64::NEG_INFINITY);
        let top = match b.float.1 {
            None => f64::INFINITY,
            Some(h) if b.float.2 => h,
            Some(h) => below(h, ty),
        };
        let v = match edge {
            Some(Edge::Low) => lo,
            Some(Edge::High) if unrefined => f64::NAN,
            Some(Edge::High | Edge::Top) => top,
            None => {
                let max = match ty {
                    FloatTy::Float => f64::MAX,
                    FloatTy::Float32 => f64::from(f32::MAX),
                };
                let (lo_f, top_f) = (lo.max(-max), top.min(max));
                if self.int(0, 9) == 0 {
                    match self.int(0, 2) {
                        0 => lo_f,
                        1 => top_f,
                        _ if lo_f <= 0.0 && 0.0 <= top_f => 0.0,
                        _ => lo_f,
                    }
                } else {
                    #[allow(clippy::cast_precision_loss)]
                    // reason: s is below 100, so s² + s is exact.
                    let w = (s.saturating_mul(s).saturating_add(s)) as f64;
                    let (mut a, mut z) = (lo_f.max(-w), top_f.min(w));
                    if a > z {
                        (a, z) = (lo_f, (lo_f + w).min(top_f));
                    }
                    let f = self.rng.float();
                    // Not `clamp`, which panics on an empty range.
                    (a + f * (z - a)).min(z).max(a)
                }
            }
        };
        match ty {
            FloatTy::Float => v,
            FloatTy::Float32 => round32(v, lo, top),
        }
    }

    /// A length drawn in `0..=min(s, cap)` and clipped to the `len`
    /// bounds; the smallest on the edge runs.
    fn length(
        &mut self,
        s: u64,
        cap: u64,
        b: &Bounds,
        edge: Option<Edge>,
    ) -> Result<usize, GenError> {
        let low = b.len.0.unwrap_or(0).max(0);
        let high = b.len.1.unwrap_or(i128::MAX);
        if low > high {
            return Err(no_value("an empty `len` range"));
        }
        if low > MAX_LEN {
            return Err(no_value("a length over 10000"));
        }
        let n = if edge.is_some() {
            low
        } else {
            self.int(0, i128::from(s.min(cap))).clamp(low, high)
        };
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// A printable ASCII scalar, or one in ten from [`NON_ASCII`].
    fn scalar(&mut self) -> char {
        if self.int(0, 9) == 0 {
            let k = usize::try_from(self.int(0, 7)).unwrap_or(0);
            return NON_ASCII.get(k).copied().unwrap_or('a');
        }
        u32::try_from(self.int(32, 126))
            .ok()
            .and_then(char::from_u32)
            .unwrap_or('a')
    }

    /// A `String` of a length `length` draws, of scalars `scalar` draws.
    fn text(&mut self, s: u64, b: &Bounds, edge: Option<Edge>) -> Result<String, GenError> {
        let n = self.length(s, 20, b, edge)?;
        let mut out = String::with_capacity(n);
        for _ in 0..n {
            out.push(self.scalar());
        }
        Ok(out)
    }

    /// Puts `x` into `xs`, kept sorted under `ord`, or in the order drawn
    /// with none, unless an item equal to it is there already: whether it
    /// went in. With no `ord`, `seen` holds the items of `xs` too.
    fn insert_unique(
        &mut self,
        ord: Option<OrdBy>,
        xs: &mut Vec<Value>,
        seen: &mut HashTable<Value>,
        x: Value,
    ) -> Result<bool, GenError> {
        let Some(ord) = ord else {
            let new = self.keys.add(seen, x.clone());
            if new {
                xs.push(x);
            }
            return Ok(new);
        };
        // A binary search; the order may trap, so no `partition_point`.
        let (mut lo, mut hi) = (0, xs.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let Some(y) = xs.get(mid) else { break };
            match self.asks.order(ord, &x, y)? {
                Ordering::Equal => return Ok(false),
                Ordering::Less => hi = mid,
                Ordering::Greater => lo = mid + 1,
            }
        }
        xs.insert(lo, x);
        Ok(true)
    }

    /// Up to `n` distinct items in the order of `ord`
    /// ([`Self::insert_unique`]), each drawn by `item`
    /// with an edge and a size added to the item's: `edge` and 0 until the
    /// first repeat; after it no edge, integers near zero, and one more for
    /// each repeat, so items drawn at size 0 can still differ. At most
    /// `4n + 16` draws, so a type with fewer values ends short.
    fn distinct(
        &mut self,
        n: usize,
        ord: Option<OrdBy>,
        mut edge: Option<Edge>,
        mut item: impl FnMut(&mut Self, Option<Edge>, u64) -> Result<Value, GenError>,
    ) -> Result<Vec<Value>, GenError> {
        let mut xs = Vec::with_capacity(n);
        let mut seen = self.keys.table([]);
        let mut more = 0u64;
        let near = self.near;
        for _ in 0..n.saturating_mul(4).saturating_add(16) {
            if xs.len() >= n {
                break;
            }
            // An error ends the whole draw, so it may leave `near` set.
            let x = item(self, edge, more)?;
            if !self.insert_unique(ord, &mut xs, &mut seen, x)? {
                edge = None;
                more += 1;
                self.near = true;
            }
        }
        self.near = near;
        Ok(xs)
    }

    /// A `json.Value` (codec `c`): its kind drawn from null, boolean,
    /// number (finite), text, array and object, only the first four when
    /// `deep`; children at half the size.
    fn json_value(
        &mut self,
        c: CodecId,
        s: u64,
        edge: Option<Edge>,
        deep: bool,
        depth: u32,
    ) -> Result<Value, GenError> {
        let half = s / 2;
        let kind = self.int(0, if deep { 3 } else { 5 });
        let (name, fields) = match kind {
            0 => ("Null", Vec::new()),
            1 => {
                let t = match edge {
                    Some(Edge::Low) => false,
                    Some(_) => true,
                    None => self.int(0, 1) == 1,
                };
                ("Boolean", vec![Value::Bool(t)])
            }
            2 => {
                let finite = Bounds {
                    float: (Some(-f64::MAX), Some(f64::MAX), true),
                    ..Bounds::default()
                };
                let f = self.float_in(FloatTy::Float, &finite, s, edge);
                ("Number", vec![Value::Float(f, FloatTy::Float)])
            }
            3 => (
                "Text",
                vec![Value::string(&self.text(s, &Bounds::default(), edge)?)],
            ),
            4 => {
                let n = self.length(s, 10, &Bounds::default(), edge)?;
                let mut xs = Vec::with_capacity(n);
                for _ in 0..n {
                    xs.push(self.value(c, half, edge, Bounds::default(), depth + 1)?);
                }
                ("Array", vec![Value::list(xs)])
            }
            _ => {
                let n = self.length(s, 10, &Bounds::default(), edge)?;
                let keys = self.distinct(n, None, edge, |g, e, more| {
                    Ok(Value::string(&g.text(
                        half + more,
                        &Bounds::default(),
                        e,
                    )?))
                })?;
                let mut es = Vec::with_capacity(keys.len());
                for k in keys {
                    es.push((k, self.value(c, half, edge, Bounds::default(), depth + 1)?));
                }
                (
                    "Object",
                    vec![Value::Map(Counted::new(self.keys.table(es)))],
                )
            }
        };
        let (ty, variant) = json_variant(self.prog, name)?;
        Ok(Value::data(ty, Some(variant), fields))
    }

    /// A `String` that every check of a `matching` chain holds: a walk
    /// over `pattern` toward a length `length` draws within `b`, up to
    /// [`WALKS`] times; else no value of `name` is found.
    fn matched(
        &mut self,
        name: &str,
        pattern: &Pattern,
        b: &Bounds,
        checks: &[Refine],
        s: u64,
        edge: Option<Edge>,
    ) -> Result<Value, GenError> {
        for _ in 0..WALKS {
            let t = self.length(s, 20, b, edge)?;
            let Some(text) = pattern.walk(t, WALK_STEPS, self) else {
                continue;
            };
            let v = Value::string(&text);
            if checks.iter().all(|k| refine_holds(k, &v)) {
                return Ok(v);
            }
        }
        Err(GenError::Unmet(name.to_string()))
    }
}

/// Where `json.Value` is and which of its variants `name` is.
fn json_variant(prog: &Program, name: &str) -> Result<(TypeId, u32), GenError> {
    let missing = || GenError::Internal("internal error: no `json.Value` variant".into());
    let ty = prog.std_type("json.Value").ok_or_else(missing)?;
    let Some(agl_ir::Shape::Sum(vs)) = prog.types.get(ty as usize).map(|t| &t.shape) else {
        return Err(missing());
    };
    let k = vs.iter().position(|v| v.name == name).ok_or_else(missing)?;
    Ok((ty, u32::try_from(k).map_err(|_| missing())?))
}

/// When refinement codec `c` and the refinements under it reach a
/// `matching` check over `String`: the first pattern met on the way down,
/// the bounds every level pushes onto `b`, and every level's check.
fn matching_chain(
    prog: &Program,
    c: CodecId,
    mut b: Bounds,
) -> Option<(Arc<Pattern>, Bounds, Vec<Refine>)> {
    let mut first = None;
    let mut checks = Vec::new();
    let mut at = c;
    for _ in 0..=MAX_REFINEMENT_LEVELS {
        match prog.codecs.get(at as usize)? {
            Codec::Refine { base, check, .. } => {
                if let Refine::Matching { patterns, .. } = check
                    && first.is_none()
                {
                    first = patterns.first().cloned();
                }
                b = b.with(check);
                checks.push(check.clone());
                at = *base;
            }
            Codec::Str => return first.map(|p| (p, b, checks)),
            _ => return None,
        }
    }
    None
}

/// The largest float of `ty` below `h`.
fn below(h: f64, ty: FloatTy) -> f64 {
    match ty {
        FloatTy::Float => h.next_down(),
        #[allow(clippy::cast_possible_truncation)]
        // reason: rounding to the nearest Float32 is the point.
        FloatTy::Float32 => {
            let x = h as f32;
            let x = if f64::from(x) >= h { x.next_down() } else { x };
            f64::from(x)
        }
    }
}

/// `v` rounded to a `Float32`, kept within `lo..=top`.
fn round32(v: f64, lo: f64, top: f64) -> f64 {
    #[allow(clippy::cast_possible_truncation)]
    // reason: rounding to the nearest Float32 is the point.
    let r = f64::from(v as f32);
    if r.is_nan() || (lo <= r && r <= top) {
        r
    } else if r < lo {
        f64::from((lo as f32).next_up()).min(top)
    } else {
        f64::from((top as f32).next_down()).max(lo)
    }
}

/// Whether codec `root` reaches a `Float` no refinement bounds: its edge
/// runs then take `-inf`, `NaN` and `+inf`, three runs rather than two.
fn reaches_free_float(prog: &Program, root: CodecId) -> bool {
    let mut seen = vec![false; prog.codecs.len()];
    let mut work = vec![root];
    while let Some(id) = work.pop() {
        match seen.get_mut(id as usize) {
            Some(s) if !*s => *s = true,
            _ => continue,
        }
        match prog.codecs.get(id as usize) {
            Some(Codec::Float(_)) => return true,
            Some(Codec::Refine { check, base, .. }) => {
                if !matches!(check, Refine::Float { .. }) {
                    work.push(*base);
                }
            }
            Some(
                Codec::List(c)
                | Codec::Option { some: c, .. }
                | Codec::Newtype { inner: c, .. }
                | Codec::Set(c)
                | Codec::TreeSet { item: c, .. },
            ) => work.push(*c),
            Some(Codec::Tuple(cs) | Codec::Record { fields: cs, .. } | Codec::Union(cs)) => {
                work.extend(cs);
            }
            Some(Codec::Sum { variants, .. }) => work.extend(variants.iter().flatten()),
            Some(Codec::Map { key, value, .. } | Codec::TreeMap { key, value, .. }) => {
                work.extend([*key, *value]);
            }
            _ => {}
        }
    }
    false
}

/// The edge each of the first runs or draws takes (TS-21).
fn edges_of(prog: &Program, root: CodecId) -> &'static [Edge] {
    if reaches_free_float(prog, root) {
        &[Edge::Low, Edge::High, Edge::Top]
    } else {
        &[Edge::Low, Edge::High]
    }
}

/// The levels of a chain of refinements, each by name and check.
type Levels<'p> = Vec<(&'p str, &'p Refine)>;

/// Refinement codec `c` and the refinements under it, folded: the first
/// codec under them that is not one, the bounds every level pushes onto
/// `b`, and each level's name and check, outermost first. `None` when
/// the chain is deeper than [`MAX_REFINEMENT_LEVELS`].
fn refine_chain(
    prog: &Program,
    c: CodecId,
    mut b: Bounds,
) -> Option<(CodecId, Bounds, Levels<'_>)> {
    let mut levels = Vec::new();
    let mut at = c;
    for _ in 0..=MAX_REFINEMENT_LEVELS {
        match prog.codecs.get(at as usize)? {
            Codec::Refine { name, base, check } => {
                b = b.with(check);
                levels.push((name.as_str(), check));
                at = *base;
            }
            _ => return Some((at, b, levels)),
        }
    }
    None
}

/// A type with at least one and at most [`FEW`] values, those a record
/// invariant refuses among them (GI-5), and every one in order: the last
/// field of a value changes fastest, a sum's variants go in declaration
/// order, integers up.
pub(crate) struct Few<'p> {
    count: u64,
    values: Values<'p>,
}

/// What the values of a [`Few`] are.
enum Values<'p> {
    Unit,
    Bool,
    /// The integers from `low` up, of the integer codec `codec`.
    Ints {
        codec: &'p Codec,
        low: i128,
    },
    Tuple(Vec<Few<'p>>),
    /// A record, a newtype or one variant.
    Built {
        ty: TypeId,
        targs: TypeArgs,
        variant: Option<u32>,
        fields: Vec<Few<'p>>,
        holds: Option<&'p Holds>,
    },
    /// Those of each in turn.
    OneOf(Vec<Few<'p>>),
}

impl<'p> Few<'p> {
    pub(crate) fn new(prog: &'p Program, codec: CodecId) -> Option<Few<'p>> {
        Few::within(prog, codec, Bounds::default(), 0)
    }

    /// Those of codec `c` within `b`. `None` as soon as one part has too
    /// many, none, or a type the generators do not count, so neither a wide
    /// type nor a recursive one costs more than the way down to that part.
    fn within(prog: &'p Program, c: CodecId, b: Bounds, depth: u32) -> Option<Few<'p>> {
        if depth > MAX_DEPTH {
            return None;
        }
        let codec = prog.codecs.get(c as usize)?;
        let all = |cs: &[CodecId]| {
            let mut count = 1;
            let mut parts = Vec::new();
            for &c in cs {
                let few = Few::within(prog, c, Bounds::default(), depth + 1)?;
                count = at_most_few(few.count * count)?;
                parts.push(few);
            }
            Some((count, parts))
        };
        let built = |ty, targs, variant, cs: &[CodecId], holds| {
            let (count, fields) = all(cs)?;
            Some(Few {
                count,
                values: Values::Built {
                    ty,
                    targs,
                    variant,
                    fields,
                    holds,
                },
            })
        };
        let ints = |ty: IntTy| {
            let (lo, hi) = b.ints(ty.range());
            let count = u64::try_from(hi - lo + 1).ok().and_then(at_most_few)?;
            Some(Few {
                count,
                values: Values::Ints { codec, low: lo },
            })
        };
        match codec {
            Codec::Unit => Some(Few {
                count: 1,
                values: Values::Unit,
            }),
            Codec::Bool => Some(Few {
                count: 2,
                values: Values::Bool,
            }),
            Codec::Int(ty) => ints(*ty),
            Codec::Instant | Codec::Duration => ints(IntTy::Int),
            Codec::Tuple(cs) => {
                let (count, parts) = all(cs)?;
                Some(Few {
                    count,
                    values: Values::Tuple(parts),
                })
            }
            Codec::Record {
                ty,
                targs,
                fields,
                holds,
            } => built(*ty, *targs, None, fields, holds.as_ref()),
            Codec::Newtype { ty, targs, inner } => built(*ty, *targs, None, &[*inner], None),
            Codec::Option { some, .. } => {
                let option = |k, cs: &[CodecId]| built(prog.prelude.option, 0, Some(k), cs, None);
                one_of([option(0, &[*some]), option(1, &[])])
            }
            Codec::Sum {
                ty,
                targs,
                variants,
            } => one_of(
                (0..)
                    .zip(variants)
                    .map(|(k, cs)| built(*ty, *targs, Some(k), cs, None)),
            ),
            Codec::Union(cs) => one_of(
                cs.iter()
                    .map(|&c| Few::within(prog, c, Bounds::default(), depth + 1)),
            ),
            Codec::Refine { .. } => {
                let (root, within, _) = refine_chain(prog, c, b)?;
                match prog.codecs.get(root as usize)? {
                    Codec::Int(_) | Codec::Instant | Codec::Duration => {
                        Few::within(prog, root, within, depth + 1)
                    }
                    _ => None,
                }
            }
            Codec::Char
            | Codec::Float(_)
            | Codec::Str
            | Codec::Bytes
            | Codec::Value
            | Codec::List(_)
            | Codec::Set(_)
            | Codec::Map { .. }
            | Codec::TreeSet { .. }
            | Codec::TreeMap { .. }
            | Codec::Unsupported(_) => None,
        }
    }

    /// Value `i`, from 0 and below [`Few::count`]; [`GenError::Unmet`] when
    /// it holds a record whose invariant is false.
    fn nth(&self, mut i: u64, asks: &mut dyn Asks) -> Result<Value, GenError> {
        Ok(match &self.values {
            Values::Unit => Value::Unit,
            Values::Bool => Value::Bool(i == 1),
            Values::Ints { codec, low } => {
                let n = low + i128::from(i);
                match codec {
                    Codec::Instant => Value::Instant(n),
                    Codec::Duration => Value::Duration(n),
                    Codec::Int(ty) => Value::Int(n, *ty),
                    _ => return Err(no_such_value()),
                }
            }
            Values::Tuple(parts) => Value::Tuple(Arc::new(each_nth(parts, i, asks)?)),
            Values::Built {
                ty,
                targs,
                variant,
                fields,
                holds,
            } => {
                let xs = each_nth(fields, i, asks)?;
                if let Some(h) = holds
                    && !asks.holds(h, &xs)?
                {
                    return Err(GenError::Unmet(h.name.clone()));
                }
                Value::built(*ty, *targs, *variant, xs)
            }
            Values::OneOf(parts) => {
                for p in parts {
                    match i.checked_sub(p.count) {
                        None => return p.nth(i, asks),
                        Some(rest) => i = rest,
                    }
                }
                return Err(no_such_value());
            }
        })
    }
}

/// `n`, unless it is 0 or over [`FEW`].
fn at_most_few(n: u64) -> Option<u64> {
    (1..=FEW).contains(&n).then_some(n)
}

/// The values of each of `parts` in turn, when every part has few and so do
/// they together.
fn one_of<'p>(parts: impl IntoIterator<Item = Option<Few<'p>>>) -> Option<Few<'p>> {
    let mut count = 0;
    let mut out = Vec::new();
    for few in parts {
        let few = few?;
        count = at_most_few(few.count + count)?;
        out.push(few);
    }
    Some(Few {
        count: at_most_few(count)?,
        values: Values::OneOf(out),
    })
}

/// A value of each of `parts`, which together are number `i` of them, the
/// last changing fastest.
fn each_nth(parts: &[Few<'_>], mut i: u64, asks: &mut dyn Asks) -> Result<Vec<Value>, GenError> {
    let mut xs = Vec::with_capacity(parts.len());
    for p in parts.iter().rev() {
        let count = p.count.max(1);
        xs.push(p.nth(i % count, asks)?);
        i /= count;
    }
    xs.reverse();
    Ok(xs)
}

fn no_such_value() -> GenError {
    GenError::Internal("internal error: a value past the last of its type".into())
}

/// The nominal type of codec `c`'s values, through refinements.
fn codec_type(prog: &Program, mut c: CodecId) -> Option<(TypeId, agl_ir::TypeArgs)> {
    for _ in 0..=MAX_REFINEMENT_LEVELS {
        match prog.codecs.get(c as usize)? {
            Codec::Refine { base, .. } => c = *base,
            Codec::Record { ty, targs, .. }
            | Codec::Newtype { ty, targs, .. }
            | Codec::Sum { ty, targs, .. } => return Some((*ty, *targs)),
            _ => return None,
        }
    }
    None
}

/// Whether `xs` is strictly increasing under the built-in order.
fn strictly_sorted<'v>(mut xs: impl Iterator<Item = &'v Value>) -> bool {
    let Some(mut prev) = xs.next() else {
        return true;
    };
    for x in xs {
        if value::compare(prev, x) != Some(Ordering::Less) {
            return false;
        }
        prev = x;
    }
    true
}

/// What shrinking does with one candidate: `Ok(true)` stops the walk.
type Try<'t> = dyn FnMut(Value) -> Eval<bool> + 't;

/// Offers the smaller elements in place of one, as [`shrink_each`] offers
/// values.
type Smaller<'t, T> = dyn Fn(&T, &mut dyn FnMut(T) -> Eval<bool>) -> Eval<bool> + 't;

/// What a shrink walk reads: the program's codecs, and whether a record of
/// given fields holds its invariant.
struct Shrink<'a> {
    prog: &'a Program,
    /// How the `Map`s and `Set`s it makes place their keys.
    keys: Keys,
    holds: &'a dyn Fn(&Holds, &[Value]) -> Eval<bool>,
}

/// Offers `f`, in order, each smaller value shrinking tries in place of
/// `v`, of codec `c`, until `f` stops the walk; each holds every refinement
/// and every record invariant on the way. Candidates are made one at a time, as `f` asks. Whether `f`
/// stopped it.
fn shrink_each(
    sh: &Shrink<'_>,
    c: CodecId,
    v: &Value,
    b: Bounds,
    depth: u32,
    f: &mut Try<'_>,
) -> Eval<bool> {
    if depth > MAX_DEPTH {
        return Ok(false);
    }
    let prog = sh.prog;
    let Some(codec) = prog.codecs.get(c as usize) else {
        return Ok(false);
    };
    let ints = |ns: Vec<i128>, make: &dyn Fn(i128) -> Value, f: &mut Try<'_>| -> Eval<bool> {
        for n in ns {
            if f(make(n))? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    match (codec, v) {
        (Codec::Bool, Value::Bool(_))
        | (Codec::Char, Value::Char(_))
        | (Codec::Float(_), Value::Float(..))
        | (Codec::Str, Value::Str(_)) => leaf_each(v, &b, f),
        (Codec::Int(_), Value::Int(n, ty)) => {
            let ty = *ty;
            ints(int_steps(*n, b.ints(ty.range())), &|n| Value::Int(n, ty), f)
        }
        (Codec::Instant, Value::Instant(n)) => ints(
            int_steps(*n, b.ints(IntTy::Int.range())),
            &Value::Instant,
            f,
        ),
        (Codec::Duration, Value::Duration(n)) => ints(
            int_steps(*n, b.ints(IntTy::Int.range())),
            &Value::Duration,
            f,
        ),
        (Codec::Bytes, Value::Bytes(t)) => {
            let make = |bs: Vec<u8>| Value::Bytes(Text::new(bs));
            let smaller = |&x: &u8, g: &mut dyn FnMut(u8) -> Eval<bool>| {
                for n in int_steps(i128::from(x), (0, 255)) {
                    if let Ok(n) = u8::try_from(n)
                        && g(n)?
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            };
            seq_each(t.bytes(), &b, &make, &smaller, f)
        }
        (Codec::List(item), Value::List(xs)) => {
            let item = *item;
            let smaller = |x: &Value, g: &mut dyn FnMut(Value) -> Eval<bool>| {
                shrink_each(sh, item, x, Bounds::default(), depth + 1, g)
            };
            seq_each(xs, &b, &Value::list, &smaller, f)
        }
        (Codec::Tuple(cs), Value::Tuple(xs)) => {
            parts_each(sh, cs, xs, depth, &|xs| Value::Tuple(Arc::new(xs)), f)
        }
        (Codec::Option { some, .. }, Value::Data(d)) if d.variant == Some(0) => {
            if f(Value::data(d.ty, Some(1), Vec::new()))? {
                return Ok(true);
            }
            let Some(x) = d.fields.first() else {
                return Ok(false);
            };
            let ty = d.ty;
            shrink_each(sh, *some, x, Bounds::default(), depth + 1, &mut |y| {
                f(Value::data(ty, Some(0), vec![y]))
            })
        }
        (Codec::Record { fields, holds, .. }, Value::Data(d)) => {
            let (ty, targs, variant) = (d.ty, d.targs, d.variant);
            let make = |xs| Value::built(ty, targs, variant, xs);
            let Some(h) = holds else {
                return parts_each(sh, fields, &d.fields, depth, &make, f);
            };
            parts_each(sh, fields, &d.fields, depth, &make, &mut |y| {
                let whole = match &y {
                    Value::Data(d) => (sh.holds)(h, &d.fields)?,
                    _ => false,
                };
                if whole { f(y) } else { Ok(false) }
            })
        }
        (Codec::Newtype { inner, .. }, Value::Data(d)) => {
            let (ty, targs, variant) = (d.ty, d.targs, d.variant);
            let make = |xs| Value::built(ty, targs, variant, xs);
            parts_each(sh, &[*inner], &d.fields, depth, &make, f)
        }
        (Codec::Sum { variants, .. }, Value::Data(d)) => {
            let fields = d
                .variant
                .and_then(|k| variants.get(k as usize))
                .map(Vec::as_slice)
                .unwrap_or_default();
            let (ty, targs, variant) = (d.ty, d.targs, d.variant);
            let make = |xs| Value::built(ty, targs, variant, xs);
            parts_each(sh, fields, &d.fields, depth, &make, f)
        }
        (Codec::Refine { .. }, v) => {
            // The levels are folded here, so a refinement does not count
            // toward the value's depth.
            let Some((root, within, levels)) = refine_chain(prog, c, b) else {
                return Ok(false);
            };
            shrink_each(sh, root, v, within, depth + 1, &mut |y| {
                if levels.iter().all(|(_, k)| refine_holds(k, &y)) {
                    f(y)
                } else {
                    Ok(false)
                }
            })
        }
        (Codec::Set(item), Value::Set(xs)) => {
            let items: Vec<Value> = xs.iter().cloned().collect();
            let make = |v: Vec<Value>| Value::Set(Counted::new(sh.keys.table(v)));
            let smaller = |x: &Value, g: &mut dyn FnMut(Value) -> Eval<bool>| {
                shrink_each(sh, *item, x, Bounds::default(), depth + 1, &mut |y| {
                    // One that is there already makes a smaller set, which
                    // the steps above offered.
                    if items.iter().any(|o| equal(o, &y, sh.keys.linked)) {
                        Ok(false)
                    } else {
                        g(y)
                    }
                })
            };
            seq_each(&items, &b, &make, &smaller, f)
        }
        (Codec::TreeSet { item, ord }, Value::TreeSet(xs)) => {
            let (item, ord) = (*item, *ord);
            let items: Vec<Value> = xs.iter().cloned().collect();
            let make = |v: Vec<Value>| Value::TreeSet(Counted::new(Ordered::from_sorted(v)));
            // A shrunk item may break the order; a package `cmp` cannot
            // be asked here, so only the built-in order shrinks items.
            let smaller = |x: &Value, g: &mut dyn FnMut(Value) -> Eval<bool>| {
                if ord != OrdBy::Builtin {
                    return Ok(false);
                }
                shrink_each(sh, item, x, Bounds::default(), depth + 1, g)
            };
            seq_each(&items, &b, &make, &smaller, &mut |cand| match &cand {
                Value::TreeSet(s) if ord == OrdBy::Builtin && !strictly_sorted(s.iter()) => {
                    Ok(false)
                }
                _ => f(cand),
            })
        }
        (Codec::Map { value, .. }, Value::Map(_))
        | (Codec::TreeMap { value, .. }, Value::TreeMap(_)) => {
            let value = *value;
            let entries: Vec<(Value, Value)> = match v {
                Value::Map(es) => es.iter().cloned().collect(),
                Value::TreeMap(es) => es.iter().cloned().collect(),
                _ => Vec::new(),
            };
            let make = |es: Vec<(Value, Value)>| match v {
                Value::Map(_) => Value::Map(Counted::new(sh.keys.table(es))),
                _ => Value::TreeMap(Counted::new(Ordered::from_sorted(es))),
            };
            let smaller =
                |(k, x): &(Value, Value), g: &mut dyn FnMut((Value, Value)) -> Eval<bool>| {
                    shrink_each(sh, value, x, Bounds::default(), depth + 1, &mut |y| {
                        g((k.clone(), y))
                    })
                };
            seq_each(&entries, &b, &make, &smaller, f)
        }
        (Codec::Value, Value::Data(d)) => {
            let Ok((ty, null)) = json_variant(prog, "Null") else {
                return Ok(false);
            };
            if d.variant == Some(null) {
                return Ok(false);
            }
            if f(Value::data(ty, Some(null), Vec::new()))? {
                return Ok(true);
            }
            let variant = d.variant;
            let smaller = |x: &Value, g: &mut dyn FnMut(Value) -> Eval<bool>| {
                shrink_each(sh, c, x, Bounds::default(), depth + 1, g)
            };
            match d.fields.first() {
                Some(Value::List(xs)) => {
                    let make = |v: Vec<Value>| Value::data(ty, variant, vec![Value::list(v)]);
                    seq_each(xs, &Bounds::default(), &make, &smaller, f)
                }
                Some(Value::Map(es)) => {
                    let entries: Vec<(Value, Value)> = es.iter().cloned().collect();
                    let make = |v: Vec<(Value, Value)>| {
                        Value::data(
                            ty,
                            variant,
                            vec![Value::Map(Counted::new(sh.keys.table(v)))],
                        )
                    };
                    let smaller =
                        |(k, x): &(Value, Value),
                         g: &mut dyn FnMut((Value, Value)) -> Eval<bool>| {
                            smaller(x, &mut |y| g((k.clone(), y)))
                        };
                    seq_each(&entries, &Bounds::default(), &make, &smaller, f)
                }
                // A leaf's payload shrinks as a `Bool`, `Float` or
                // `String` does.
                Some(x) => leaf_each(x, &Bounds::default(), &mut |y| {
                    f(Value::data(ty, variant, vec![y]))
                }),
                None => Ok(false),
            }
        }
        (Codec::Union(cs), Value::Data(d)) => {
            let member = cs
                .iter()
                .find(|&&m| codec_type(prog, m) == Some((d.ty, d.targs)));
            match member {
                Some(&m) => shrink_each(sh, m, v, Bounds::default(), depth + 1, f),
                None => Ok(false),
            }
        }
        _ => Ok(false),
    }
}

/// Offers `f` the smaller values of a `Bool`, `Char`, `Float` or `String`
/// leaf `v`, as [`shrink_each`] does; none for any other value.
fn leaf_each(v: &Value, b: &Bounds, f: &mut Try<'_>) -> Eval<bool> {
    match v {
        Value::Bool(true) => f(Value::Bool(false)),
        Value::Char(c) => {
            for y in char_steps(*c) {
                if f(Value::Char(y))? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Value::Float(x, ty) => {
            for y in float_steps(*x, *ty) {
                if f(Value::Float(y, *ty))? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Value::Str(t) => {
            let chars: Vec<char> = t.str().chars().collect();
            let make = |cs: Vec<char>| Value::string(&cs.into_iter().collect::<String>());
            let smaller = |&ch: &char, g: &mut dyn FnMut(char) -> Eval<bool>| {
                if ch == 'a' { Ok(false) } else { g('a') }
            };
            seq_each(&chars, b, &make, &smaller, f)
        }
        _ => Ok(false),
    }
}

/// The integers shrinking tries for `n` in `lo..=hi`: toward 0, or the
/// bound nearest it, by halving the distance, down to one step.
fn int_steps(n: i128, (lo, hi): (i128, i128)) -> Vec<i128> {
    let target = 0i128.clamp(lo, hi.max(lo));
    let d = n.saturating_sub(target);
    let (sign, mut mag) = (d.signum(), d.saturating_abs());
    let mut out = Vec::new();
    while mag > 0 {
        let x = n.saturating_sub(sign.saturating_mul(mag));
        if lo <= x && x <= hi && x != n {
            out.push(x);
        }
        mag /= 2;
    }
    out
}

/// The characters shrinking tries for `c`: from past `a` toward it, as
/// [`int_steps`] does by code point; from before it, `a` alone.
fn char_steps(c: char) -> Vec<char> {
    if c < 'a' {
        return vec!['a'];
    }
    let code = |c: char| i128::from(u32::from(c));
    int_steps(code(c), (code('a'), code(c)))
        .into_iter()
        .filter_map(|n| char::from_u32(u32::try_from(n).ok()?))
        .collect()
}

/// The floats shrinking tries for `x`: 0, its truncation, its half, each
/// once and none equal to `x`.
fn float_steps(x: f64, ty: FloatTy) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for y in [0.0, x.trunc(), x / 2.0] {
        let y = match ty {
            FloatTy::Float => y,
            #[allow(clippy::cast_possible_truncation)]
            // reason: rounding to the nearest Float32 is the point.
            FloatTy::Float32 => f64::from(y as f32),
        };
        if y.to_bits() != x.to_bits() && !out.iter().any(|o| o.to_bits() == y.to_bits()) {
            out.push(y);
        }
    }
    out
}

/// Offers `f` the shorter and simpler sequences shrinking tries for `xs`,
/// each within the `len` bounds of `b`: without its second half, without
/// its first half, without each element, then, for a sequence of at most
/// [`SMALL_SEQ`] elements, with each element shrunk by `smaller`.
fn seq_each<T: Clone>(
    xs: &[T],
    b: &Bounds,
    make: &dyn Fn(Vec<T>) -> Value,
    smaller: &Smaller<'_, T>,
    f: &mut Try<'_>,
) -> Eval<bool> {
    let n = xs.len();
    if n == 0 {
        return Ok(false);
    }
    let mid = n / 2;
    if b.fits(mid) && f(make(xs.get(..mid).unwrap_or_default().to_vec()))? {
        return Ok(true);
    }
    if mid > 0 && b.fits(n - mid) && f(make(xs.get(mid..).unwrap_or_default().to_vec()))? {
        return Ok(true);
    }
    if n > 1 && b.fits(n - 1) {
        for k in 0..n {
            let mut v = xs.to_vec();
            v.remove(k);
            if f(make(v))? {
                return Ok(true);
            }
        }
    }
    if n <= SMALL_SEQ {
        for (k, x) in xs.iter().enumerate() {
            let stop = smaller(x, &mut |y| {
                let mut v = xs.to_vec();
                if let Some(slot) = v.get_mut(k) {
                    *slot = y;
                }
                f(make(v))
            })?;
            if stop {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Offers `f` the part lists shrinking tries for `xs`, whose codecs are
/// `cs`, each made whole by `make`: each part shrunk in turn, the others
/// kept.
fn parts_each(
    sh: &Shrink<'_>,
    cs: &[CodecId],
    xs: &[Value],
    depth: u32,
    make: &dyn Fn(Vec<Value>) -> Value,
    f: &mut Try<'_>,
) -> Eval<bool> {
    for (k, (&c, x)) in cs.iter().zip(xs).enumerate() {
        let stop = shrink_each(sh, c, x, Bounds::default(), depth + 1, &mut |y| {
            let mut v = xs.to_vec();
            if let Some(slot) = v.get_mut(k) {
                *slot = y;
            }
            f(make(v))
        })?;
        if stop {
            return Ok(true);
        }
    }
    Ok(false)
}

/// How one run of the body ended.
enum Run {
    Passed,
    /// It added a report, or stopped with `t.fail` or a trap (the stop).
    Failed(Option<Flow>),
    /// It was far and ran out of steps ([`Interp::metered`]).
    GivenUp,
}

/// The debug text of `v`, cut at [`SHOWN`] bytes.
fn shown(prog: &Program, v: &Value) -> String {
    if let Some(s) = value::debug_within(prog, v, SHOWN) {
        return s;
    }
    let mut s = value::debug(prog, v);
    let mut cut = SHOWN;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.truncate(cut);
    s.push('…');
    s
}

impl Interp<'_> {
    /// `t.forall<T>(body)`, `T`'s generator following codec `codec`.
    pub(crate) fn forall(&mut self, codec: CodecId, args: &[Value], loc: Loc) -> Eval<Value> {
        let Some(body) = args.first().cloned() else {
            return internal("`t.forall` with no body");
        };
        let prog = self.program();
        let few = Few::new(prog, codec);
        let found = match &few {
            Some(few) => self.forall_few((codec, few), &body, loc)?,
            None => self.forall_drawn(codec, &body, loc)?,
        };
        let Some((mut v, seed)) = found else {
            return Ok(Value::Unit);
        };
        let mut budget = SHRINK_RUNS;
        // Candidates are far runs with a share of their own: one too slow is
        // passed over, and does not hide the failure found (GI-8).
        let far_steps = std::mem::take(&mut self.world.sched.far_steps);
        let mut shrinks = 0u32;
        while budget > 0 {
            let mut moved = None;
            self.shrink((codec, &v), &mut budget, loc, |me, cand| {
                if let Run::Failed(_) =
                    me.forall_run(&body, cand.clone(), seed, loc, (false, true))?
                {
                    moved = Some(cand);
                    return Ok(true);
                }
                Ok(false)
            })?;
            match moved {
                Some(c) => {
                    v = c;
                    shrinks += 1;
                }
                None => break,
            }
        }
        self.world.sched.far_steps = far_steps;
        // The minimal run once more, its reports kept, then the line that
        // names the value.
        let Run::Failed(stop) = self.forall_run(&body, v.clone(), seed, loc, (true, false))? else {
            return Ok(Value::Unit);
        };
        let noun = if shrinks == 1 { "shrink" } else { "shrinks" };
        // After the run's stop, when it stopped, as a contract test's
        // line follows its trap.
        self.reports.push(Report {
            loc,
            lines: vec![format!(
                "t.forall: failed for {} after {shrinks} {noun}",
                shown(prog, &v)
            )],
            trails: stop.is_some(),
        });
        self.world.forall_failed = true;
        match stop {
            Some(stop) => Err(stop),
            None => Ok(Value::Unit),
        }
    }

    /// The first value of `few`, those of codec `codec`, that `body` fails
    /// for, and the seed of its run's world.
    fn forall_few(
        &mut self,
        (codec, few): (CodecId, &Few<'_>),
        body: &Value,
        loc: Loc,
    ) -> Eval<Option<(Value, u64)>> {
        let mut tried = false;
        for i in 0..few.count {
            let Some(v) = self.nth(few, i, loc, FORALL)? else {
                continue;
            };
            tried = true;
            let seed = self.world.forall.next();
            if let Run::Failed(_) = self.forall_run(body, v.clone(), seed, loc, (false, false))? {
                return Ok(Some((v, seed)));
            }
        }
        if !tried {
            return self.no_value(codec, loc, FORALL);
        }
        Ok(None)
    }

    /// The first of [`RUNS`] drawn values of codec `codec` that `body`
    /// fails for, and the seed of its run's world.
    fn forall_drawn(
        &mut self,
        codec: CodecId,
        body: &Value,
        loc: Loc,
    ) -> Eval<Option<(Value, u64)>> {
        let edges = edges_of(self.program(), codec);
        let consts = match self.world.test {
            Some(func) => self.constants_of(func),
            None => Vec::new(),
        };
        let mut k = 0;
        while k < RUNS {
            let pick = Pick {
                size: k,
                edge: usize::try_from(k).ok().and_then(|k| edges.get(k)).copied(),
                consts: &consts,
                near: self.far_left() == 0,
            };
            let (seed, v, far) = self.draw(codec, pick, loc, FORALL)?;
            match self.forall_run(body, v.clone(), seed, loc, (false, far))? {
                Run::Failed(_) => return Ok(Some((v, seed))),
                Run::Passed => k += 1,
                // Nothing is left for a far run, so the one in its place is
                // near.
                Run::GivenUp => {}
            }
        }
        Ok(None)
    }

    /// The constants generated integers of a test of `func` meet.
    fn constants_of(&mut self, func: FuncId) -> Vec<i128> {
        constants::of(
            self.program(),
            func,
            &mut |id| match self.aside(|me| me.constant(id)) {
                Ok(Value::Int(n, _)) => Some(n),
                _ => None,
            },
        )
    }

    /// What `f` gives; the steps it spends and the reports it makes are not
    /// the test's. In a far run its steps count, as they may be many.
    fn aside<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let (steps, before) = (self.meter.steps(), self.reports.len());
        let r = f(self);
        if !self.meter.far {
            self.meter.set(steps);
        }
        self.reports.truncate(before);
        r
    }

    /// Whether a generated record made of `fields` holds its invariant `h`:
    /// not when the clause traps (TI-7), and run [`Self::aside`].
    fn keeps(&mut self, h: &Holds, fields: &[Value], loc: Loc) -> Eval<bool> {
        match self.aside(|me| me.holds(h, fields, loc)) {
            Err(Flow::Fail(f)) if matches!(f.stop, Stop::Trap(..)) => Ok(false),
            r => r,
        }
    }

    /// The walk over the values shrinking tries in place of `v`, of codec
    /// `codec`: `run` tries one and says whether it takes it. A run, and a
    /// value a false invariant refuses, each spend one of `budget`; the walk
    /// ends when none is left.
    fn shrink(
        &mut self,
        (codec, v): (CodecId, &Value),
        budget: &mut u32,
        loc: Loc,
        mut run: impl FnMut(&mut Self, Value) -> Eval<bool>,
    ) -> Eval<()> {
        let prog = self.program();
        let left = Cell::new(*budget);
        let spend = || left.replace(left.get().saturating_sub(1)) > 0;
        // The walk asks one thing at a time, so the two never overlap.
        let me = RefCell::new(self);
        let holds = |h: &Holds, fields: &[Value]| {
            let ok = left.get() > 0 && me.borrow_mut().keeps(h, fields, loc)?;
            if !ok {
                spend();
            }
            Ok(ok)
        };
        let keys = me.borrow().keys();
        let sh = Shrink {
            prog,
            keys,
            holds: &holds,
        };
        let r = shrink_each(&sh, codec, v, Bounds::default(), 0, &mut |cand| {
            if !spend() {
                return Ok(true);
            }
            run(&mut me.borrow_mut(), cand)
        });
        *budget = left.get();
        r.map(|_| ())
    }

    /// How many steps the test's far runs may still take.
    fn far_left(&self) -> u64 {
        let all = self.budget.limits.test_steps / FAR_SHARE;
        all.saturating_sub(self.world.sched.far_steps)
    }

    /// What `f` gives, which is one run of a `t.forall` body or one call of
    /// a contract test. An outermost run has the whole step budget, and the
    /// test is charged a [`FEW`]th of what it took, so a test still ends;
    /// one inside another shares that one's (GI-7). A `far` run, unless it
    /// is inside one, has no more than [`Self::far_left`]: `None` when that
    /// was too little (GI-8).
    fn metered<T>(&mut self, far: bool, f: impl FnOnce(&mut Self) -> Eval<T>) -> Eval<Option<T>> {
        let outer = Arc::clone(&self.meter);
        let far = far && !outer.far;
        if outer.run && !far {
            return f(self).map(Some);
        }
        let limit = self.budget.limits.test_steps;
        let from = if outer.run { outer.steps() } else { 0 };
        // A far run begins with what it may not take counted already.
        let start = if far {
            from.max(limit.saturating_sub(self.far_left()))
        } else {
            from
        };
        let meter = Arc::new(Meter::of_run(start, far));
        self.meter = Arc::clone(&meter);
        let r = f(self);
        self.meter = outer;
        let took = meter.steps().saturating_sub(start);
        let charge = if self.meter.run {
            took
        } else {
            took.div_ceil(FEW)
        };
        self.meter.add(charge);
        if far {
            let all = &mut self.world.sched.far_steps;
            *all = all.saturating_add(took);
        }
        match r {
            // Its own steps ran out, not those of the run around it.
            Err(Flow::Fail(f))
                if matches!(f.stop, Stop::Steps { .. })
                    && start > from
                    && meter.steps() > limit =>
            {
                Ok(None)
            }
            r => r.map(Some),
        }
    }

    /// One run of `body` over `v`, with its own `Test` and a fresh world
    /// seeded with `seed`, its steps counted by [`Self::metered`]. A stop
    /// other than `t.fail` or a trap ends the test. Its reports are dropped
    /// unless `keep`.
    fn forall_run(
        &mut self,
        body: &Value,
        v: Value,
        seed: u64,
        loc: Loc,
        (keep, far): (bool, bool),
    ) -> Eval<Run> {
        let before = self.reports.len();
        let was = self.world.switch(WorldRef::default());
        let mut fresh = World::new(seed);
        self.world.trade_observed(&mut fresh);
        let r = self.metered(far, |me| me.call_value(body, vec![Value::Test, v], loc));
        self.world.trade_observed(&mut fresh);
        self.world.switch(was);
        let reported = self.reports.len() > before;
        if !keep {
            self.reports.truncate(before);
        }
        match r {
            Ok(None) => Ok(Run::GivenUp),
            Ok(Some(_)) if reported => Ok(Run::Failed(None)),
            Ok(Some(_)) => Ok(Run::Passed),
            Err(Flow::Fail(f)) if matches!(f.stop, Stop::Fail(_) | Stop::Trap(..)) => {
                Ok(Run::Failed(Some(Flow::Fail(f))))
            }
            Err(e) => Err(e),
        }
    }

    /// A seed for a run's world, then a value of codec `codec` as `pick`
    /// says, both from the test's generator stream, and whether a run over
    /// it is a far one. A far value takes the steps of its invariants and
    /// orderings from what far runs have: one that runs out of them is drawn
    /// again as a near one. A value no generator can make stops the test
    /// ([`Self::drawn`]).
    fn draw(
        &mut self,
        codec: CodecId,
        pick: Pick<'_>,
        loc: Loc,
        what: &str,
    ) -> Eval<(u64, Value, bool)> {
        let prog = self.program();
        let mut rng = self.world.forall.clone();
        let seed = rng.next();
        let make = |me: &mut Self| {
            let mut generator = Gen {
                prog,
                keys: me.keys(),
                rng,
                consts: pick.consts,
                near: pick.near,
                nodes: 0,
                wasted: 0,
                asks: &mut Runner { interp: me, loc },
            };
            let made = generator.value(codec, pick.size, pick.edge, Bounds::default(), 0);
            let rng = generator.rng;
            me.world.forall = rng;
            match made {
                Err(GenError::Stopped(f)) => Err(Flow::Fail(f)),
                made => Ok(made),
            }
        };
        let far = pick.edge.is_none() && !pick.near;
        let made = if far {
            self.metered(true, make)
        } else {
            make(self).map(Some)
        };
        let made = match made {
            Ok(Some(made)) => made,
            Ok(None) => return self.draw(codec, Pick { near: true, ..pick }, loc, what),
            Err(Flow::Fail(f)) => Err(GenError::Stopped(f)),
            Err(e) => return Err(e),
        };
        Ok((seed, self.drawn(made, loc, what)?, far))
    }

    /// Value `i` of `few`; `None` when it breaks a record's invariant.
    fn nth(&mut self, few: &Few<'_>, i: u64, loc: Loc, what: &str) -> Eval<Option<Value>> {
        match few.nth(i, &mut Runner { interp: self, loc }) {
            Err(GenError::Unmet(_)) => Ok(None),
            made => self.drawn(made, loc, what).map(Some),
        }
    }

    /// The stop of a test whose type, of codec `codec`, has few values and
    /// none that holds its invariants: that of a draw, which names the
    /// record none was found of.
    fn no_value<T>(&mut self, codec: CodecId, loc: Loc, what: &str) -> Eval<T> {
        let pick = Pick {
            size: 0,
            edge: None,
            consts: &[],
            near: true,
        };
        self.draw(codec, pick, loc, what)?;
        internal("a value drawn of a type with none")
    }

    /// The value the generators made. When they made none, the stop of the
    /// test, at `loc`; `what` names the caller in the text of an unmet
    /// refinement.
    fn drawn(&mut self, made: Result<Value, GenError>, loc: Loc, what: &str) -> Eval<Value> {
        match made {
            Ok(v) => Ok(v),
            Err(GenError::Internal(why)) => internal(&why),
            Err(GenError::NotBuilt(why)) => fail(Stop::Unsupported(why), loc),
            Err(GenError::Unmet(name)) => {
                self.world.forall_failed = true;
                fail(
                    Stop::Generation(format!("{what}: no value of `{name}` found")),
                    loc,
                )
            }
            Err(GenError::Stopped(f)) => {
                // The package `cmp`'s trap, then what it interrupted.
                self.world.forall_failed = true;
                self.reports.push(Report {
                    loc,
                    lines: vec![format!("{what}: trapped while generating a value")],
                    trails: true,
                });
                Err(Flow::Fail(f))
            }
        }
    }

    /// Contract or law test `ct` (designs 427, 438, 1091): every argument
    /// set when there are few ([`Self::every_set`]; with no parameters,
    /// one), else drawn ones ([`Self::drawn_sets`]). It passes when one set
    /// of the few, or [`RUNS`] of one round of drawn ones, satisfy `requires`
    /// and none fails; with fewer it is E0830. A law has no `requires`, and fails
    /// when it yields `false` as well as when it traps, except that a prose
    /// law discards a set that traps `Overflow` as `requires` would. The
    /// first set that fails is shrunk.
    pub(crate) fn contract(&mut self, ct: &ContractTest) -> Eval<Contracted> {
        let prog = self.program();
        let Some(f) = prog.funcs.get(ct.func as usize) else {
            return internal("an unknown function");
        };
        let clauses = f
            .contract
            .as_ref()
            .map_or(&[][..], |c| c.requires.as_slice());
        let what = what(ct);
        let mut tally = Tally::new(clauses.len());
        let few = Few::new(prog, ct.args);
        // Trying every set hides nothing, however many are refused (GI-4).
        let (found, enough) = match &few {
            Some(few) => (self.every_set(ct, few, &mut tally)?, 1),
            None => (self.drawn_sets(ct, &mut tally)?, RUNS),
        };
        let Some((mut args, mut stop)) = found else {
            let Tally {
                tried,
                accepted,
                overflowed,
                discards,
            } = tally;
            if accepted >= enough {
                return Ok(Contracted::Passed);
            }
            if overflowed > 0 {
                return Ok(Contracted::Overflowed(format!(
                    "{what}: {overflowed} of {tried} generated draws overflowed"
                )));
            }
            // The first of the clauses most often false.
            let most = discards.iter().copied().max().unwrap_or(0);
            let clause = discards
                .iter()
                .position(|&n| n == most)
                .and_then(|k| clauses.get(k))
                .map_or_else(String::new, |c| c.text.clone());
            return Ok(Contracted::Discarded(
                format!(
                    "test-inputs-unsatisfiable: {} of {tried} generated argument sets failed `requires`: use a \
                     refinement type that holds what `requires` checks",
                    tried - accepted
                ),
                format!("most often false: {clause}"),
            ));
        };
        let mut budget = SHRINK_RUNS;
        // Candidates are far runs with a share of their own: one too slow is
        // passed over, and does not hide the failure found (GI-8).
        self.world.sched.far_steps = 0;
        let mut shrinks = 0u32;
        while budget > 0 {
            let mut moved = None;
            self.shrink((ct.args, &args), &mut budget, ct.loc, |me, cand| {
                match me.contract_run(ct, &cand, true)? {
                    Call::Failed(s) => moved = Some((cand, Some(s))),
                    Call::False => moved = Some((cand, None)),
                    Call::Passed | Call::Discarded(_) | Call::Overflowed | Call::GivenUp => {
                        return Ok(false);
                    }
                }
                Ok(true)
            })?;
            match moved {
                Some((c, s)) => {
                    (args, stop) = (c, s);
                    shrinks += 1;
                }
                None => break,
            }
        }
        let shown_args = match &args {
            Value::Tuple(xs) if xs.len() == 1 => xs.first().map(|x| shown(prog, x)),
            v => Some(shown(prog, v)),
        }
        .unwrap_or_default();
        let noun = if shrinks == 1 { "shrink" } else { "shrinks" };
        let outcome = if stop.is_some() { "failed" } else { "false" };
        Ok(Contracted::Failed(
            stop,
            format!("{what}: {outcome} for {shown_args} after {shrinks} {noun}"),
        ))
    }

    /// Calls `ct`'s function with each argument set of `few`, but those
    /// with a record that breaks its invariant, until one fails.
    fn every_set(
        &mut self,
        ct: &ContractTest,
        few: &Few<'_>,
        tally: &mut Tally,
    ) -> Eval<Option<Failing>> {
        for i in 0..few.count {
            if let Some(args) = self.nth(few, i, ct.loc, what(ct))?
                && let Some(found) = self.try_set(ct, args, false, tally)?
            {
                return Ok(Some(found));
            }
        }
        if tally.tried == 0 {
            return self.no_value(ct.args, ct.loc, what(ct));
        }
        Ok(None)
    }

    /// Calls `ct`'s function with argument sets drawn in a round of
    /// [`DRAWS`], until [`RUNS`] are accepted or one fails. The first sets
    /// are the edges; set `d` has size `min(d, 99)`. A round that accepts
    /// fewer is followed by one of near sets, for a clause or a law that few
    /// others satisfy (GI-3). `tally` is the last round's.
    fn drawn_sets(&mut self, ct: &ContractTest, tally: &mut Tally) -> Eval<Option<Failing>> {
        let edges = edges_of(self.program(), ct.args);
        let consts = self.constants_of(ct.func);
        for near in [false, true] {
            *tally = Tally::new(tally.discards.len());
            for d in 0..DRAWS {
                if tally.accepted >= RUNS {
                    break;
                }
                let edge = usize::try_from(d).ok().and_then(|d| edges.get(d)).copied();
                let pick = Pick {
                    size: d.min(RUNS - 1),
                    edge: edge.filter(|_| !near),
                    consts: &consts,
                    near: near || self.far_left() == 0,
                };
                let (_, args, far) = self.draw(ct.args, pick, ct.loc, what(ct))?;
                if let Some(found) = self.try_set(ct, args, far, tally)? {
                    return Ok(Some(found));
                }
            }
            if tally.accepted >= RUNS {
                break;
            }
        }
        Ok(None)
    }

    /// Calls `ct`'s function with argument set `args`, drawn `far` or not,
    /// and counts how it went, or gives the set back when it failed.
    fn try_set(
        &mut self,
        ct: &ContractTest,
        args: Value,
        far: bool,
        tally: &mut Tally,
    ) -> Eval<Option<Failing>> {
        let call = self.contract_run(ct, &args, far)?;
        tally.tried += 1;
        match call {
            // As if it had not been drawn.
            Call::GivenUp => tally.tried -= 1,
            Call::Passed => tally.accepted += 1,
            Call::Discarded(k) => {
                if let Some(n) = tally.discards.get_mut(k) {
                    *n += 1;
                }
            }
            Call::Overflowed => tally.overflowed += 1,
            Call::Failed(stop) => return Ok(Some((args, Some(stop)))),
            Call::False => return Ok(Some((args, None))),
        }
        Ok(None)
    }

    /// One call of `ct`'s function with the argument tuple `args`, its steps
    /// counted by [`Self::metered`].
    fn contract_run(&mut self, ct: &ContractTest, args: &Value, far: bool) -> Eval<Call> {
        let Value::Tuple(xs) = args else {
            return internal("contract test arguments that are no tuple");
        };
        // The number of calls is bounded, so the test is charged for none.
        self.meter.set(0);
        let call = self.metered(far, |me| me.contract_call(ct, xs))?;
        Ok(call.unwrap_or(Call::GivenUp))
    }

    /// Whether arguments `xs` satisfy `requires`, then the call.
    fn contract_call(&mut self, ct: &ContractTest, xs: &[Value]) -> Eval<Call> {
        let trapped = |r: Flow| match r {
            Flow::Fail(f) if ct.discard_overflow && matches!(f.stop, Stop::Trap("Overflow", _)) => {
                Ok(Call::Overflowed)
            }
            Flow::Fail(f) if matches!(f.stop, Stop::Trap(..)) => Ok(Call::Failed(f)),
            e => Err(e),
        };
        match self.requires_fail(ct.func, xs.to_vec(), ct.loc) {
            Ok(Some(k)) => return Ok(Call::Discarded(k)),
            Ok(None) => {}
            Err(e) => return trapped(e),
        }
        match self.call_out(ct.func, xs.to_vec(), ct.loc, &[]) {
            Ok((v, _)) if ct.kind == TestKind::Law => match v {
                Value::Bool(true) => Ok(Call::Passed),
                Value::Bool(false) => Ok(Call::False),
                _ => internal("a law that yields no `Bool`"),
            },
            Ok(_) => Ok(Call::Passed),
            Err(e) => trapped(e),
        }
    }
}

/// What a contract or law test is called in its failure lines.
fn what(ct: &ContractTest) -> &'static str {
    match ct.kind {
        TestKind::Contract => "contract test",
        TestKind::Law => "law test",
    }
}

/// An argument set that failed, and the trap, unless a law yielded `false`.
type Failing = (Value, Option<eval::Failure>);

/// How the argument sets of a contract or law test went, or those of its
/// last round, until one failed.
struct Tally {
    tried: u64,
    accepted: u64,
    overflowed: u64,
    /// How many sets each `requires` clause was the first to refuse.
    discards: Vec<u64>,
}

impl Tally {
    /// Nothing counted yet, of a function with `clauses` `requires` clauses.
    fn new(clauses: usize) -> Tally {
        Tally {
            tried: 0,
            accepted: 0,
            overflowed: 0,
            discards: vec![0; clauses],
        }
    }
}

/// How one call of a contract or law test went.
enum Call {
    Passed,
    /// `requires` clause `k` was false.
    Discarded(usize),
    /// A trap, in `requires` or in the call.
    Failed(eval::Failure),
    /// An `Overflow` trap in a prose law, which discards the draw.
    Overflowed,
    /// A law yielded `false`.
    False,
    /// It was far and ran out of steps ([`Interp::metered`]).
    GivenUp,
}

/// How a contract or law test ended.
pub(crate) enum Contracted {
    Passed,
    /// A set failed: the minimal set's trap, if it trapped (a law may
    /// yield `false` instead), and the line naming it.
    Failed(Option<eval::Failure>, String),
    /// Too few accepted (E0830): the message and the clause most often
    /// false.
    Discarded(String, String),
    /// Too few accepted, as a prose law's calls overflowed: the message.
    Overflowed(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::tests::keys;

    /// Whether the first of `fields` is an `Int` of at least 20: the
    /// invariant of every record of these tests that has one.
    fn at_least_20(fields: &[Value]) -> bool {
        matches!(fields.first(), Some(Value::Int(n, _)) if *n >= 20)
    }

    fn some_holds() -> Option<Holds> {
        Some(Holds {
            func: 0,
            reads: vec![0],
            name: "Big".into(),
            text: "ensures n >= 20".into(),
        })
    }

    fn shrink_of(prog: &Program) -> Shrink<'_> {
        Shrink {
            prog,
            keys: keys(1),
            holds: &|_, fields| Ok(at_least_20(fields)),
        }
    }

    /// Every candidate `shrink_each` offers for `v` of codec `c`.
    fn all(prog: &Program, c: CodecId, v: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        let _ = shrink_each(&shrink_of(prog), c, v, Bounds::default(), 0, &mut |x| {
            out.push(x);
            Ok(false)
        });
        out
    }

    fn debug_all(prog: &Program, c: CodecId, v: &Value) -> Vec<String> {
        all(prog, c, v)
            .iter()
            .map(|x| value::debug(prog, x))
            .collect()
    }

    /// The built-in order, for values with one, and [`at_least_20`].
    struct Stub;

    impl Asks for Stub {
        fn order(&mut self, _: OrdBy, a: &Value, b: &Value) -> Result<Ordering, GenError> {
            value::compare(a, b).ok_or_else(|| GenError::Internal("no built-in order".into()))
        }

        fn holds(&mut self, _: &Holds, fields: &[Value]) -> Result<bool, GenError> {
            Ok(at_least_20(fields))
        }
    }

    fn gen_of(prog: &Program) -> Gen<'_, 'static> {
        gen_seeded(prog, 1)
    }

    fn gen_seeded(prog: &Program, seed: u64) -> Gen<'_, 'static> {
        Gen {
            prog,
            keys: keys(1),
            rng: SplitMix64::new(seed),
            consts: &[],
            near: false,
            nodes: 0,
            wasted: 0,
            asks: Box::leak(Box::new(Stub)),
        }
    }

    fn int(n: i128) -> Value {
        Value::Int(n, IntTy::Int)
    }

    #[test]
    fn int_steps_halve_toward_zero_then_step_once() {
        assert_eq!(
            int_steps(100, (i128::MIN, i128::MAX)),
            vec![0, 50, 75, 88, 94, 97, 99]
        );
        assert_eq!(int_steps(-5, (i128::MIN, i128::MAX)), vec![0, -3, -4]);
        assert!(int_steps(0, (-10, 10)).is_empty());
    }

    #[test]
    fn int_steps_head_for_the_bound_nearest_zero() {
        // 10..=20 holds no 0: 20 shrinks toward 10.
        assert_eq!(int_steps(20, (10, 20)), vec![10, 15, 18, 19]);
        assert_eq!(int_steps(-20, (-30, -10)), vec![-10, -15, -18, -19]);
    }

    #[test]
    fn float_steps_skip_what_equals_the_value() {
        assert_eq!(float_steps(7.5, FloatTy::Float), vec![0.0, 7.0, 3.75]);
        assert_eq!(float_steps(f64::NAN, FloatTy::Float).len(), 1);
        assert_eq!(float_steps(f64::INFINITY, FloatTy::Float), vec![0.0]);
        assert!(float_steps(0.0, FloatTy::Float).is_empty());
    }

    #[test]
    fn candidates_of_scalars() {
        let prog = Program {
            codecs: vec![
                Codec::Bool,
                Codec::Int(IntTy::Int),
                Codec::Str,
                Codec::Bytes,
                Codec::Duration,
                Codec::Char,
            ],
            ..Program::default()
        };
        assert_eq!(debug_all(&prog, 5, &Value::Char('\0')), vec!["'a'"]);
        assert_eq!(
            debug_all(&prog, 5, &Value::Char('e')),
            vec!["'a'", "'c'", "'d'"]
        );
        assert!(all(&prog, 5, &Value::Char('a')).is_empty());
        assert_eq!(debug_all(&prog, 0, &Value::Bool(true)), vec!["false"]);
        assert!(all(&prog, 0, &Value::Bool(false)).is_empty());
        assert_eq!(debug_all(&prog, 1, &int(4)), vec!["0", "2", "3"]);
        assert_eq!(
            debug_all(&prog, 2, &Value::string("xb")),
            vec![r#""x""#, r#""b""#, r#""b""#, r#""x""#, r#""ab""#, r#""xa""#]
        );
        assert_eq!(all(&prog, 3, &Value::Bytes(Text::new(vec![2]))).len(), 3);
        assert_eq!(all(&prog, 4, &Value::Duration(2)).len(), 2);
    }

    #[test]
    fn candidates_of_compounds_shrink_each_part_in_turn() {
        let prog = Program {
            codecs: vec![
                Codec::Tuple(vec![1, 2]),
                Codec::Int(IntTy::Int),
                Codec::Option {
                    some: 1,
                    wrap: false,
                },
                Codec::Sum {
                    ty: 1,
                    targs: 0,
                    variants: vec![vec![], vec![1]],
                },
                Codec::Record {
                    ty: 2,
                    targs: 0,
                    fields: vec![1],
                    holds: None,
                },
                Codec::Newtype {
                    ty: 3,
                    targs: 0,
                    inner: 1,
                },
                Codec::Refine {
                    name: "Mid".into(),
                    base: 1,
                    check: Refine::Int {
                        low: Some(10),
                        high: Some(20),
                    },
                },
            ],
            ..Program::default()
        };
        let some = |n| Value::data(0, Some(0), vec![int(n)]);
        let pair = Value::Tuple(Arc::new(vec![int(2), some(1)]));
        // The Int part first (0, 1), then the Option (None, Some(0)).
        assert_eq!(all(&prog, 0, &pair).len(), 4);
        let sum = Value::built(1, 0, Some(1), vec![int(2)]);
        let got = all(&prog, 3, &sum);
        assert_eq!(got.len(), 2);
        assert!(
            got.iter()
                .all(|v| matches!(v, Value::Data(d) if d.variant == Some(1)))
        );
        assert_eq!(
            all(&prog, 4, &Value::built(2, 0, None, vec![int(3)])).len(),
            2
        );
        assert_eq!(
            all(&prog, 5, &Value::built(3, 0, None, vec![int(3)])).len(),
            2
        );
        // A refinement keeps its candidates within its bounds.
        let mid: Vec<String> = debug_all(&prog, 6, &int(20));
        assert_eq!(mid, vec!["10", "15", "18", "19"]);
    }

    #[test]
    fn long_sequences_shrink_by_halves_and_drops_only() {
        let prog = Program {
            codecs: vec![Codec::List(1), Codec::Int(IntTy::Int)],
            ..Program::default()
        };
        let xs = Value::list((0..40).map(|_| int(5)).collect());
        // Two halves and forty drops; no element is shrunk.
        assert_eq!(all(&prog, 0, &xs).len(), 42);
        let short = Value::list((0..4).map(|_| int(5)).collect());
        assert!(all(&prog, 0, &short).len() > 6);
    }

    #[test]
    fn a_len_bound_leaves_out_every_length_it_refuses() {
        let prog = Program {
            codecs: vec![
                Codec::Refine {
                    name: "Ten".into(),
                    base: 1,
                    check: Refine::Len {
                        low: Some(10),
                        high: Some(10),
                    },
                },
                Codec::Str,
            ],
            ..Program::default()
        };
        let got = debug_all(&prog, 0, &Value::string("bbbbbbbbbb"));
        // Only the per-scalar shrinks keep the length.
        assert_eq!(got.len(), 10);
    }

    #[test]
    fn greedy_shrinking_takes_a_list_to_one_zero() {
        // `xs.len() < 1` fails for any non-empty list: the first failing
        // candidate is taken until none fails.
        let prog = Program {
            codecs: vec![Codec::List(1), Codec::Int(IntTy::Int)],
            ..Program::default()
        };
        let ints = |ns: &[i128]| Value::list(ns.iter().map(|&n| int(n)).collect());
        let mut v = ints(&[40, -7, 3, 12]);
        let mut steps = 0;
        loop {
            let mut moved = None;
            let _ = shrink_each(&shrink_of(&prog), 0, &v, Bounds::default(), 0, &mut |c| {
                if matches!(&c, Value::List(xs) if !xs.is_empty()) {
                    moved = Some(c);
                    return Ok(true);
                }
                Ok(false)
            });
            match moved {
                Some(c) => {
                    v = c;
                    steps += 1;
                }
                None => break,
            }
        }
        assert!(
            value::equal(&v, &ints(&[0]), value::Linked::default()),
            "{v:?}"
        );
        assert!(steps >= 3);
    }

    #[test]
    fn seq_bounds_intersect_refinements() {
        let b = Bounds::default()
            .with(&Refine::Int {
                low: Some(10),
                high: Some(20),
            })
            .with(&Refine::Int {
                low: Some(0),
                high: Some(15),
            });
        assert_eq!(b.ints(IntTy::Int8.range()), (10, 15));
        let f = Bounds::default().with(&Refine::Float {
            low: Some(0.0),
            high: Some(1.0),
            high_inclusive: false,
        });
        assert!(!f.unrefined_float());
        assert_eq!(f.float, (Some(0.0), Some(1.0), false));
    }

    #[test]
    fn generated_ints_near_zero_stay_in_the_window_of_their_size() {
        let prog = Program::default();
        let mut g = gen_of(&prog);
        g.near = true;
        g.consts = &[400_000];
        let ends = |n, (lo, hi)| n == lo || n == hi || n == 0;
        for s in 0..100u64 {
            let w = i128::from(s * s + s);
            // Around zero, or above the low end when that misses the range.
            for (range, window) in [
                ((-1_000_000, 1_000_000), (-w, w)),
                ((50, 1_000_000), (50, if w < 50 { 50 + w } else { w })),
                (
                    (-1_000_000, -50),
                    if w < 50 {
                        (-1_000_000, -1_000_000 + w)
                    } else {
                        (-w, -50)
                    },
                ),
            ] {
                let n = g.int_in(range, s, None);
                assert!((range.0..=range.1).contains(&n), "{n} in {range:?}");
                assert!(
                    (window.0..=window.1).contains(&n) || ends(n, range),
                    "{n} at size {s} of {range:?}"
                );
            }
        }
        assert_eq!(g.int_in((3, 9), 5, Some(Edge::Low)), 3);
        assert_eq!(g.int_in((3, 9), 5, Some(Edge::Top)), 9);
    }

    /// One in ten is an end, half the rest a constant, half of what is left
    /// from the whole range. At size 0 the window is 0 alone.
    #[test]
    fn generated_ints_come_from_the_constants_and_the_whole_range() {
        let prog = Program::default();
        let mut g = gen_of(&prog);
        g.consts = &[-5_000, 7_000, 7_001, 2_000_000];
        let range = (-1_000, 1_000_000);
        let (mut consts, mut ends, mut zeros, mut wide) = (0, 0, 0, 0);
        for _ in 0..10_000 {
            match g.int_in(range, 0, None) {
                7_000 | 7_001 => consts += 1,
                -1_000 | 1_000_000 => ends += 1,
                0 => zeros += 1,
                n => {
                    assert!((range.0..=range.1).contains(&n), "{n}");
                    wide += 1;
                }
            }
        }
        // 0 is one of the three ends, and now and then a wide draw.
        assert!((4_300..4_700).contains(&consts), "{consts}");
        assert!((550..800).contains(&ends), "{ends}");
        assert!((2_450..2_950).contains(&zeros), "{zeros}");
        assert!((1_850..2_250).contains(&wide), "{wide}");
    }

    #[test]
    fn a_wide_draw_reaches_every_magnitude_of_every_integer_type() {
        let prog = Program::default();
        let mut g = gen_of(&prog);
        for ty in [
            IntTy::Int8,
            IntTy::Int16,
            IntTy::Int32,
            IntTy::Int,
            IntTy::UInt8,
            IntTy::UInt16,
            IntTy::UInt32,
            IntTy::UInt64,
        ] {
            let (lo, hi) = ty.range();
            let mut seen = std::collections::BTreeSet::new();
            for _ in 0..4_000 {
                let n = g.wide((lo, hi), 0);
                assert!((lo..=hi).contains(&n), "{n} of {ty:?}");
                seen.insert((n < 0, u128::BITS - n.unsigned_abs().leading_zeros()));
            }
            let bits = i128::BITS - hi.leading_zeros();
            for b in 1..=bits {
                assert!(seen.contains(&(false, b)), "{b} bits of {ty:?}");
                assert!(lo == 0 || seen.contains(&(true, b)), "-{b} bits of {ty:?}");
            }
        }
        // A range on one side of zero, and one of a single integer.
        for _ in 0..100 {
            assert!((-900..=-50).contains(&g.wide((-900, -50), -50)));
            assert!((50..=900).contains(&g.wide((50, 900), 50)));
            assert_eq!(g.wide((7, 7), 7), 7);
        }
    }

    /// A program whose codec 0 is `codecs[0]`.
    fn program(codecs: Vec<Codec>) -> Program {
        Program {
            codecs,
            ..Program::default()
        }
    }

    fn int_within(base: CodecId, low: i128, high: i128) -> Codec {
        Codec::Refine {
            name: "Within".into(),
            base,
            check: Refine::Int {
                low: Some(low),
                high: Some(high),
            },
        }
    }

    fn every(prog: &Program) -> Option<Vec<String>> {
        let few = Few::new(prog, 0)?;
        let text = |v| value::debug(prog, &v);
        Some(
            (0..few.count)
                .map(|i| few.nth(i, &mut Stub).map_or("-".into(), text))
                .collect(),
        )
    }

    #[test]
    fn a_thousand_values_are_few_and_one_more_is_not() {
        let ints = |high| program(vec![int_within(1, 0, high), Codec::Int(IntTy::Int)]);
        let all = every(&ints(999)).unwrap();
        assert_eq!(all.len(), 1_000);
        assert_eq!((all[0].as_str(), all[999].as_str()), ("0", "999"));
        assert!(Few::new(&ints(1_000), 0).is_none());
        // No value at all.
        assert!(Few::new(&ints(-1), 0).is_none());
        // 256 × 4 pairs, and 1_001 variants.
        let pairs = |n| {
            program(vec![
                Codec::Tuple(vec![1, 2]),
                Codec::Int(IntTy::UInt8),
                int_within(1, 0, n),
            ])
        };
        assert!(Few::new(&pairs(2), 0).is_some());
        assert!(Few::new(&pairs(3), 0).is_none());
        let sum = |n| {
            program(vec![Codec::Sum {
                ty: 0,
                targs: 0,
                variants: vec![Vec::new(); n],
            }])
        };
        assert!(Few::new(&sum(1_000), 0).is_some());
        assert!(Few::new(&sum(1_001), 0).is_none());
        assert!(Few::new(&sum(0), 0).is_none());
    }

    #[test]
    fn few_values_come_in_order() {
        let prog = program(vec![
            Codec::Tuple(vec![1, 2]),
            Codec::Bool,
            Codec::Union(vec![4, 3]),
            Codec::Int(IntTy::Int),
            Codec::Unit,
        ]);
        assert!(Few::new(&prog, 0).is_none(), "an `Int` has too many");
        let prog = program(vec![
            Codec::Tuple(vec![1, 2]),
            Codec::Bool,
            Codec::Union(vec![4, 3]),
            int_within(5, -1, 0),
            Codec::Unit,
            int_within(6, -9, 9),
            Codec::Duration,
        ]);
        let pair = |b, v| Value::Tuple(Arc::new(vec![Value::Bool(b), v]));
        let want: Vec<String> = [false, true]
            .iter()
            .flat_map(|&b| {
                [Value::Unit, Value::Duration(-1), Value::Duration(0)].map(|v| pair(b, v))
            })
            .map(|v| value::debug(&prog, &v))
            .collect();
        assert_eq!(every(&prog).unwrap(), want);
    }

    /// A record whose invariant is false counts, but is no value (GI-5).
    #[test]
    fn a_record_that_breaks_its_invariant_is_counted_and_unmet() {
        let prog = program(vec![
            Codec::Record {
                ty: 0,
                targs: 0,
                fields: vec![1],
                holds: some_holds(),
            },
            int_within(2, 18, 21),
            Codec::Int(IntTy::Int),
        ]);
        let few = Few::new(&prog, 0).unwrap();
        let held: Vec<bool> = (0..few.count)
            .map(|i| match few.nth(i, &mut Stub) {
                Ok(_) => true,
                Err(GenError::Unmet(name)) if name == "Big" => false,
                Err(e) => panic!("{e:?}"),
            })
            .collect();
        assert_eq!(held, [false, false, true, true]);
    }

    /// A recursive type is not few, and finding that out is quick though
    /// each level has two of the next.
    #[test]
    fn a_recursive_type_is_not_few() {
        let prog = program(vec![Codec::Sum {
            ty: 0,
            targs: 0,
            variants: vec![Vec::new(), vec![0, 0]],
        }]);
        assert!(Few::new(&prog, 0).is_none());
    }

    /// Refuses every record, and keeps the integer in the newtype that is
    /// its first field.
    struct Refuse {
        asked: u32,
        fields: Vec<i128>,
    }

    impl Asks for Refuse {
        fn order(&mut self, _: OrdBy, _: &Value, _: &Value) -> Result<Ordering, GenError> {
            Ok(Ordering::Equal)
        }

        fn holds(&mut self, _: &Holds, fields: &[Value]) -> Result<bool, GenError> {
            self.asked += 1;
            if let Some(Value::Data(d)) = fields.first()
                && let Some(Value::Int(n, _)) = d.fields.first()
            {
                self.fields.push(*n);
            }
            Ok(false)
        }
    }

    #[test]
    fn redraws_of_a_record_turn_near_zero_after_ten_inside_it_too() {
        // A record with an invariant, of a newtype of an `Int`.
        let prog = program(vec![
            Codec::Record {
                ty: 0,
                targs: 0,
                fields: vec![1],
                holds: some_holds(),
            },
            Codec::Newtype {
                ty: 1,
                targs: 0,
                inner: 2,
            },
            int_within(3, -1, 1_000_000_000),
            Codec::Int(IntTy::Int),
        ]);
        let mut far = 0;
        for seed in 0..50 {
            let mut asks = Refuse {
                asked: 0,
                fields: Vec::new(),
            };
            let mut g = Gen {
                prog: &prog,
                keys: keys(1),
                rng: SplitMix64::new(seed),
                consts: &[500_000_000],
                near: false,
                nodes: 0,
                wasted: 0,
                asks: &mut asks,
            };
            let r = g.value(0, 5, None, Bounds::default(), 0);
            assert!(matches!(r, Err(GenError::Unmet(_))));
            assert_eq!(asks.asked, 110);
            let (first, rest) = asks.fields.split_at(11);
            far += first.iter().filter(|n| **n == 500_000_000).count();
            let w = 99 * 99 + 99;
            assert!(rest.iter().all(|n| *n <= w || *n == 1_000_000_000));
        }
        assert!((200..300).contains(&far), "{far}");
    }

    /// The first repeat turns the draws near zero, and they turn back after.
    #[test]
    fn distinct_items_turn_near_zero_at_the_first_repeat() {
        let prog = Program::default();
        let mut g = gen_of(&prog);
        let mut nears = Vec::new();
        let mut n = 0;
        let xs = g.distinct(3, None, None, |g, _, more| {
            nears.push((g.near, more));
            n += 1;
            Ok(int([1, 1, 2, 3][n - 1]))
        });
        assert_eq!(xs.unwrap().len(), 3);
        assert_eq!(nears, [(false, 0), (false, 0), (true, 1), (true, 1)]);
        assert!(!g.near);
    }

    #[test]
    fn float_edges_follow_the_total_order() {
        let prog = Program::default();
        let mut g = gen_of(&prog);
        let b = Bounds::default();
        assert_eq!(
            g.float_in(FloatTy::Float, &b, 0, Some(Edge::Low)),
            f64::NEG_INFINITY
        );
        assert!(g.float_in(FloatTy::Float, &b, 1, Some(Edge::High)).is_nan());
        assert_eq!(
            g.float_in(FloatTy::Float, &b, 2, Some(Edge::Top)),
            f64::INFINITY
        );
        let open = b.with(&Refine::Float {
            low: Some(0.0),
            high: Some(1.0),
            high_inclusive: false,
        });
        let top = g.float_in(FloatTy::Float, &open, 1, Some(Edge::High));
        assert!(top < 1.0 && top > 0.99);
        for s in 3..100 {
            let x = g.float_in(FloatTy::Float, &open, s, None);
            assert!((0.0..1.0).contains(&x), "{x}");
            let y = g.float_in(FloatTy::Float32, &open, s, None);
            assert!((0.0..1.0).contains(&y), "{y}");
        }
    }

    #[test]
    fn edge_runs_take_some_so_its_leaves_reach_their_edges() {
        let prog = Program {
            codecs: vec![
                Codec::Option {
                    some: 1,
                    wrap: false,
                },
                Codec::Int(IntTy::Int8),
            ],
            ..Program::default()
        };
        let mut g = gen_of(&prog);
        let low = g.value(0, 0, Some(Edge::Low), Bounds::default(), 0);
        let Ok(Value::Data(d)) = &low else {
            panic!("not an option: {low:?}");
        };
        assert_eq!(d.variant, Some(0));
        assert!(matches!(
            d.fields.first(),
            Some(Value::Int(-128, IntTy::Int8))
        ));
    }

    #[test]
    fn a_float_draw_is_the_top_53_bits() {
        let mut raw = SplitMix64::new(9);
        let want = (raw.next() >> 11) as f64 / (1u64 << 53) as f64;
        assert_eq!(SplitMix64::new(9).float(), want);
    }

    #[test]
    fn an_int_draw_is_unbiased_by_rejection() {
        // A span of 3: outputs at or above 2^64 - 2^64 mod 3 are drawn
        // again; every value below is taken modulo 3.
        let zone = (1u128 << 64) - (1u128 << 64) % 3;
        let mut raw = SplitMix64::new(4);
        let mut r = SplitMix64::new(4);
        for _ in 0..1000 {
            let want = loop {
                let x = u128::from(raw.next());
                if x < zone {
                    break i128::try_from(x % 3).unwrap();
                }
            };
            assert_eq!(r.int(5, 7), Some(5 + want));
        }
    }

    #[test]
    fn a_recursive_sum_ends_at_its_smallest_variant() {
        // `type L = | Nil | Cons(Int, L)`: past depth 8 only `Nil` is drawn.
        let prog = Program {
            codecs: vec![
                Codec::Sum {
                    ty: 0,
                    targs: 0,
                    variants: vec![vec![], vec![1, 0]],
                },
                Codec::Int(IntTy::Int),
            ],
            ..Program::default()
        };
        for s in 0..100 {
            let mut g = gen_of(&prog);
            assert!(g.value(0, s, None, Bounds::default(), 0).is_ok());
        }
    }

    #[test]
    fn a_sum_with_many_recursive_fields_stays_small() {
        // `| Leaf | Node(T, T, T, T, T, T, T, T)` would reach 8^8 nodes.
        let prog = Program {
            codecs: vec![Codec::Sum {
                ty: 0,
                targs: 0,
                variants: vec![vec![], vec![0; 8]],
            }],
            ..Program::default()
        };
        for seed in 0..20 {
            let mut g = gen_seeded(&prog, seed);
            assert!(g.value(0, 99, None, Bounds::default(), 0).is_ok());
            assert!(g.nodes < MAX_NODES + 8 * DEEP * 8);
        }
    }

    /// A recursive record whose clause holds for few draws ends, at any
    /// size, and every record in the value holds it.
    #[test]
    fn a_recursive_record_with_an_invariant_ends() {
        // `type Big = { n: Int, next: Option<Big> } ensures n >= 20`.
        let prog = Program {
            codecs: vec![
                Codec::Record {
                    ty: 0,
                    targs: 0,
                    fields: vec![1, 2],
                    holds: some_holds(),
                },
                Codec::Int(IntTy::Int),
                Codec::Option {
                    some: 0,
                    wrap: false,
                },
            ],
            ..Program::default()
        };
        for s in 0..RUNS {
            for edge in [None, Some(Edge::Low)] {
                let mut v = gen_seeded(&prog, s + 1)
                    .value(0, s, edge, Bounds::default(), 0)
                    .unwrap();
                for _ in 0..=MAX_DEPTH {
                    let Value::Data(d) = &v else {
                        panic!("no record")
                    };
                    assert!(at_least_20(&d.fields));
                    match d.fields.get(1) {
                        Some(Value::Data(o)) if o.variant == Some(0) => {
                            v = o.fields.first().unwrap().clone();
                        }
                        _ => break,
                    }
                }
            }
        }
    }

    /// Shrinking stops at the smallest value that holds the clause, inside
    /// a list as well.
    #[test]
    fn a_shrunk_record_holds_its_invariant_at_every_depth() {
        let prog = Program {
            codecs: vec![
                Codec::List(1),
                Codec::Record {
                    ty: 0,
                    targs: 0,
                    fields: vec![2],
                    holds: some_holds(),
                },
                Codec::Int(IntTy::Int),
            ],
            ..Program::default()
        };
        let big = |n| Value::built(0, 0, None, vec![int(n)]);
        let got = all(&prog, 0, &Value::list(vec![big(45)]));
        let first = |v: &Value| match v {
            Value::List(xs) => match xs.first() {
                Some(Value::Data(d)) => match d.fields.first() {
                    Some(Value::Int(n, _)) => Some(*n),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        let ns: Vec<i128> = got.iter().filter_map(first).collect();
        assert!(ns.contains(&23) && ns.iter().all(|n| *n >= 20), "{ns:?}");
    }

    #[test]
    fn a_type_with_no_shallow_value_is_not_built() {
        // `type Only = | Only(x: Only)`.
        let prog = Program {
            codecs: vec![Codec::Sum {
                ty: 0,
                targs: 0,
                variants: vec![vec![0]],
            }],
            ..Program::default()
        };
        let got = gen_of(&prog).value(0, 5, None, Bounds::default(), 0);
        assert!(matches!(got, Err(GenError::NotBuilt(m)) if m.contains("no value this shallow")));
    }

    #[test]
    fn a_length_past_the_cap_is_not_built() {
        let prog = Program {
            codecs: vec![
                Codec::Refine {
                    name: "Huge".into(),
                    base: 1,
                    check: Refine::Len {
                        low: Some(20_000),
                        high: None,
                    },
                },
                Codec::Str,
            ],
            ..Program::default()
        };
        let got = gen_of(&prog).value(0, 5, None, Bounds::default(), 0);
        assert!(matches!(got, Err(GenError::NotBuilt(m)) if m.contains("over 10000")));
    }

    #[test]
    fn an_empty_refinement_is_not_built_rather_than_a_panic() {
        let prog = Program {
            codecs: vec![
                Codec::Refine {
                    name: "Odd".into(),
                    base: 1,
                    check: Refine::Int {
                        low: Some(200),
                        high: Some(300),
                    },
                },
                Codec::Int(IntTy::Int8),
            ],
            ..Program::default()
        };
        for s in 0..10 {
            let got = gen_of(&prog).value(0, s, None, Bounds::default(), 0);
            assert!(matches!(got, Err(GenError::NotBuilt(_))));
        }
    }

    #[test]
    fn a_refinement_chain_with_no_root_or_too_deep_is_not_built() {
        let level = |base: usize| Codec::Refine {
            name: "L".into(),
            base: CodecId::try_from(base).unwrap_or_default(),
            check: Refine::Len {
                low: Some(1),
                high: None,
            },
        };
        // `n` levels over a `String`.
        let over_str = |n: usize| {
            let mut codecs: Vec<Codec> = (1..=n).map(level).collect();
            codecs.push(Codec::Str);
            Program {
                codecs,
                ..Program::default()
            }
        };
        assert!(refine_chain(&over_str(MAX_REFINEMENT_LEVELS), 0, Bounds::default()).is_some());
        // A level that is its own base, and 130 levels: two past the limit.
        let looped = Program {
            codecs: vec![level(0)],
            ..Program::default()
        };
        let deep = over_str(MAX_REFINEMENT_LEVELS + 2);
        for prog in [&looped, &deep] {
            for s in 0..4 {
                let got = gen_of(prog).value(0, s, None, Bounds::default(), 0);
                assert!(matches!(got, Err(GenError::NotBuilt(_))));
            }
            assert!(all(prog, 0, &int(5)).is_empty());
            assert!(matching_chain(prog, 0, Bounds::default()).is_none());
            assert!(refine_chain(prog, 0, Bounds::default()).is_none());
        }
        assert_eq!(codec_type(&looped, 0), None);
    }

    #[test]
    fn an_unknown_codec_is_internal() {
        let prog = Program::default();
        let got = gen_of(&prog).value(3, 0, None, Bounds::default(), 0);
        assert!(matches!(got, Err(GenError::Internal(_))));
    }

    #[test]
    fn the_stream_is_seeded_as_split_seeds_a_child() {
        let w = World::new(7);
        let mut parent = SplitMix64::new(7);
        assert_eq!(w.forall.state(), parent.next());
    }

    #[test]
    fn generated_sets_and_maps_take_every_length() {
        let prog = Program {
            codecs: vec![
                Codec::Set(2),
                Codec::Map {
                    key: 2,
                    value: 2,
                    object: false,
                },
                Codec::Int(IntTy::Int8),
            ],
            ..Program::default()
        };
        // A length is drawn first, and a repeat drawn again, so each of the
        // eleven lengths comes up, in either.
        let mut lengths = [[0; 11]; 2];
        for seed in 0..200 {
            let mut g = gen_seeded(&prog, seed);
            let Ok(Value::Set(ref s)) = g.value(0, 60, None, Bounds::default(), 0) else {
                panic!("no set");
            };
            lengths[0][s.len()] += 1;
            let Ok(Value::Map(ref m)) = g.value(1, 60, None, Bounds::default(), 0) else {
                panic!("no map");
            };
            lengths[1][m.len()] += 1;
        }
        assert!(lengths.iter().flatten().all(|n| *n > 5), "{lengths:?}");
    }

    #[test]
    fn a_long_set_compares_each_draw_at_most_once_or_so() {
        let prog = Program {
            codecs: vec![Codec::Set(1), Codec::Int(IntTy::Int)],
            ..Program::default()
        };
        let b = Bounds {
            len: (Some(4000), Some(4000)),
            ..Bounds::default()
        };
        let before = crate::probe::compared();
        let Ok(Value::Set(ref s)) = gen_seeded(&prog, 1).value(0, 60, None, b, 0) else {
            panic!("no set");
        };
        assert_eq!(s.len(), 4000);
        // At most `4n + 16` draws; a scan of the earlier ones takes millions.
        let calls = crate::probe::compared() - before;
        assert!(calls < 20_000, "{calls}");
    }

    #[test]
    fn a_shrunk_set_has_no_repeat_and_a_map_keeps_its_keys() {
        let prog = Program {
            codecs: vec![
                Codec::Set(2),
                Codec::Map {
                    key: 2,
                    value: 2,
                    object: false,
                },
                Codec::Int(IntTy::Int),
            ],
            ..Program::default()
        };
        let set = Value::Set(Counted::new(keys(1).table([int(0), int(4)])));
        // `{0, 4}`: each half, each drop, then 4 toward 0 but not onto it.
        let mut got = debug_all(&prog, 0, &set);
        got.sort_unstable();
        let one = ["Set.from([0])", "Set.from([4])"];
        let two = ["Set.from([0, 2])", "Set.from([0, 3])"];
        assert_eq!(got, [two[0], two[1], one[0], one[0], one[1], one[1]]);
        let map = Value::Map(Counted::new(keys(1).table([(int(3), int(2))])));
        let got = debug_all(&prog, 1, &map);
        assert_eq!(got.first().map(String::as_str), Some("Map.from([])"));
        assert!(got.iter().skip(1).all(|m| m.starts_with("Map.from([(3, ")));
    }

    /// The trees of a `SortedSet<Float>` and a `SortedMap<Float, Int>`.
    fn trees() -> Program {
        let ord = OrdBy::Builtin;
        Program {
            codecs: vec![
                Codec::TreeSet { item: 2, ord },
                Codec::TreeMap {
                    key: 2,
                    value: 3,
                    ord,
                },
                Codec::Float(FloatTy::Float),
                Codec::Int(IntTy::Int),
            ],
            ..Program::default()
        }
    }

    #[test]
    fn a_generated_tree_is_sorted_and_takes_its_items_edges() {
        let prog = trees();
        assert_eq!([0, 1].map(|c| edges_of(&prog, c).len()), [3, 3]);
        for seed in 0..50 {
            let mut g = gen_seeded(&prog, seed);
            let Ok(Value::TreeSet(ref s)) = g.value(0, 60, None, Bounds::default(), 0) else {
                panic!("no tree of items");
            };
            assert!(strictly_sorted(s.iter()));
            let Ok(Value::TreeMap(ref m)) = g.value(1, 60, None, Bounds::default(), 0) else {
                panic!("no tree of entries");
            };
            assert!(strictly_sorted(m.iter().map(|(k, _)| k)));
        }
    }

    #[test]
    fn a_shrunk_tree_stays_a_sorted_tree() {
        let prog = Program {
            codecs: vec![
                Codec::TreeSet {
                    item: 2,
                    ord: OrdBy::Builtin,
                },
                Codec::TreeMap {
                    key: 2,
                    value: 2,
                    ord: OrdBy::Builtin,
                },
                Codec::Int(IntTy::Int),
            ],
            ..Program::default()
        };
        let set = Value::TreeSet(Counted::new(Ordered::from_sorted(vec![int(0), int(4)])));
        let got = all(&prog, 0, &set);
        // As the `Set` above.
        assert_eq!(got.len(), 2 + 2 + 2);
        for c in got {
            let Value::TreeSet(ref s) = c else {
                panic!("no tree of items")
            };
            assert!(strictly_sorted(s.iter()));
        }
        let map = Value::TreeMap(Counted::new(Ordered::from_sorted(vec![(int(3), int(2))])));
        let got = debug_all(&prog, 1, &map);
        assert_eq!(got.first().map(String::as_str), Some("[]"));
        assert!(got.len() > 1 && got.iter().skip(1).all(|m| m.starts_with("[(3, ")));
    }

    #[test]
    fn a_union_value_shrinks_as_its_own_member() {
        let prog = Program {
            codecs: vec![
                Codec::Union(vec![1, 2]),
                Codec::Record {
                    ty: 0,
                    targs: 0,
                    fields: vec![3],
                    holds: None,
                },
                Codec::Record {
                    ty: 1,
                    targs: 0,
                    fields: vec![3],
                    holds: None,
                },
                Codec::Int(IntTy::Int),
            ],
            ..Program::default()
        };
        let late = Value::built(1, 0, None, vec![int(6)]);
        let got = all(&prog, 0, &late);
        assert!(!got.is_empty());
        assert!(got.iter().all(|v| matches!(v, Value::Data(d) if d.ty == 1)));
        let mut seen = [false, false];
        for seed in 0..40 {
            if let Ok(Value::Data(ref d)) =
                gen_seeded(&prog, seed).value(0, 5, None, Bounds::default(), 0)
                && let Some(s) = seen.get_mut(d.ty as usize)
            {
                *s = true;
            }
        }
        assert_eq!(seen, [true, true]);
    }

    fn matching(src: &str, low: Option<i128>, high: Option<i128>) -> Program {
        Program {
            codecs: vec![
                Codec::Refine {
                    name: "Word".into(),
                    base: 1,
                    check: Refine::Matching {
                        patterns: vec![Arc::new(Pattern::parse(src).unwrap())],
                        low,
                        high,
                    },
                },
                Codec::Str,
            ],
            ..Program::default()
        }
    }

    #[test]
    fn matching_values_meet_the_pattern_and_the_length() {
        let prog = matching("[a-z]+", Some(30), Some(40));
        for seed in 0..20 {
            let Ok(Value::Str(ref t)) =
                gen_seeded(&prog, seed).value(0, 7, None, Bounds::default(), 0)
            else {
                panic!("no string");
            };
            let n = t.str().chars().count();
            assert!((30..=40).contains(&n), "{}", t.str());
        }
    }

    #[test]
    fn a_matching_refinement_no_walk_meets_is_unmet() {
        // Every text of `(ab)+` has an even length.
        let prog = matching("(ab)+", Some(3), Some(3));
        let got = gen_of(&prog).value(0, 5, None, Bounds::default(), 0);
        assert!(matches!(got, Err(GenError::Unmet(n)) if n == "Word"));
    }
}
