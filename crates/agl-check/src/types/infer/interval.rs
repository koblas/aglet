//! Interval proofs (spec section 12): E0700 at a value accepted at a
//! refined type without a proof, E0710 at an integer divisor whose
//! interval holds zero (spec section 9), and E0701 at a call whose
//! arguments make a `requires` clause of its callee certainly false.
//! Designs 058 and 286.
//!
//! Every integer expression has an interval over the mathematical
//! integers, intersected with the range of its type: a value outside it
//! has trapped with `Overflow` (spec section 4). Where no rule applies the
//! interval is the type's range, never narrower (IMP-13). A local is
//! narrowed by the comparisons and patterns that guard it; a `var` only
//! until the next thing that can change it (design 612).

use super::origins::Origins;
use super::{Def, Diagnostic, Keyword, Prim, Punct, SyntaxKind, TokenKind, Ty, Walk, WalkEvent};
use crate::items::{Item, ItemKind};
use crate::syntax::Ast;
use crate::types::invariant::Invariant;
use crate::types::ty::CODE_POINTS;
use agl_syntax::diag::{Edit, Fix};
use agl_syntax::{Applicability, Span};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

mod ensures;
mod invariant;
mod why;

pub(super) use why::written_back;

/// Deeper nesting than this, other than an operator chain, gets its type's
/// range (decision IV-12): sound, and the walk cannot overflow the stack.
const MAX_NEST: usize = 256;
/// How many ancestors and earlier statements narrowing looks at for one
/// read (decision IV-12).
const MAX_LOOK: usize = 1024;

/// An inclusive interval of integers; empty when `lo > hi` (dead code).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Iv {
    pub(super) lo: i128,
    pub(super) hi: i128,
}

impl Iv {
    fn new(lo: i128, hi: i128) -> Iv {
        Iv { lo, hi }
    }

    fn point(v: i128) -> Iv {
        Iv { lo: v, hi: v }
    }

    fn is_empty(self) -> bool {
        self.lo > self.hi
    }

    fn within(self, o: Iv) -> bool {
        self.is_empty() || (o.lo <= self.lo && self.hi <= o.hi)
    }

    fn holds(self, v: i128) -> bool {
        self.lo <= v && v <= self.hi
    }

    fn meet(self, o: Iv) -> Iv {
        Iv::new(self.lo.max(o.lo), self.hi.min(o.hi))
    }

    fn hull(self, o: Iv) -> Iv {
        if self.is_empty() {
            return o;
        }
        if o.is_empty() {
            return self;
        }
        Iv::new(self.lo.min(o.lo), self.hi.max(o.hi))
    }

    fn corners(self, o: Iv, f: impl Fn(i128, i128) -> i128) -> Iv {
        if self.is_empty() || o.is_empty() {
            return Iv::new(1, 0);
        }
        let cs = [
            f(self.lo, o.lo),
            f(self.lo, o.hi),
            f(self.hi, o.lo),
            f(self.hi, o.hi),
        ];
        let lo = cs.iter().copied().min().unwrap_or(i128::MIN);
        let hi = cs.iter().copied().max().unwrap_or(i128::MAX);
        Iv::new(lo, hi)
    }

    /// [`Iv::corners`] with an operation that may fail: `None` when it
    /// fails at a corner, or either side is empty.
    fn checked_corners(self, o: Iv, f: impl Fn(i128, i128) -> Option<i128>) -> Option<Iv> {
        if self.is_empty() || o.is_empty() {
            return None;
        }
        let cs = [
            f(self.lo, o.lo)?,
            f(self.lo, o.hi)?,
            f(self.hi, o.lo)?,
            f(self.hi, o.hi)?,
        ];
        let lo = cs.iter().copied().min()?;
        let hi = cs.iter().copied().max()?;
        Some(Iv::new(lo, hi))
    }

    fn add(self, o: Iv) -> Iv {
        self.corners(o, i128::saturating_add)
    }

    fn sub(self, o: Iv) -> Iv {
        self.corners(o, i128::saturating_sub)
    }

    fn mul(self, o: Iv) -> Iv {
        self.corners(o, i128::saturating_mul)
    }

    fn neg(self) -> Iv {
        if self.is_empty() {
            return self;
        }
        Iv::new(self.hi.saturating_neg(), self.lo.saturating_neg())
    }

    /// The parts of `self` below and above zero.
    fn without_zero(self) -> [Option<Iv>; 2] {
        let neg = Iv::new(self.lo, self.hi.min(-1));
        let pos = Iv::new(self.lo.max(1), self.hi);
        [
            (!neg.is_empty()).then_some(neg),
            (!pos.is_empty()).then_some(pos),
        ]
    }

    /// Truncating division by `o` with zero removed; `None` when `o` is
    /// zero alone.
    fn div(self, o: Iv) -> Option<Iv> {
        let mut out: Option<Iv> = None;
        for part in o.without_zero().into_iter().flatten() {
            let q = self.corners(part, |a, b| a.checked_div(b).unwrap_or(i128::MAX));
            out = Some(out.map_or(q, |x| x.hull(q)));
        }
        out
    }

    /// The remainder by `o` with zero removed (decision IV-6): its sign
    /// follows the dividend's.
    fn rem(self, o: Iv) -> Option<Iv> {
        let m = o
            .without_zero()
            .into_iter()
            .flatten()
            .map(|p| p.lo.saturating_abs().max(p.hi.saturating_abs()))
            .max()?;
        let r = m - 1;
        Some(if self.lo >= 0 {
            Iv::new(0, r)
        } else if self.hi <= 0 {
            Iv::new(-r, 0)
        } else {
            Iv::new(-r, r)
        })
    }

    fn min(self, o: Iv) -> Iv {
        Iv::new(self.lo.min(o.lo), self.hi.min(o.hi))
    }

    fn max(self, o: Iv) -> Iv {
        Iv::new(self.lo.max(o.lo), self.hi.max(o.hi))
    }

    fn abs(self) -> Iv {
        if self.lo >= 0 {
            self
        } else if self.hi <= 0 {
            self.neg()
        } else {
            Iv::new(0, self.lo.saturating_neg().max(self.hi))
        }
    }
}

/// How a refinement level is proved.
enum Level {
    /// An integer range; `None` when a bound is not a literal (IV-9).
    Int(Option<Iv>),
    Float {
        low: Option<f64>,
        high: Option<f64>,
        high_inclusive: bool,
    },
    Len(Option<i128>, Option<i128>),
    /// A `matching` check: a string literal is proved by running it
    /// (design 278).
    Matching(agl_ir::Refine),
    /// A form with no check: a `len` or `Float` bound that is not a
    /// literal, or a range over a type DOC-SPEC 12 does not list (IV-9).
    Unchecked,
    /// Nothing to prove: `in ..`, which bounds nothing, or a type that
    /// is not a refinement.
    Unknown,
}

/// A fact a condition gives about one local.
#[derive(Clone, Copy)]
enum Fact {
    In(Iv),
    Not(i128),
}

/// Why a leaf is not proved.
enum Fail {
    Int {
        range: Iv,
        root: Iv,
        got: Option<Iv>,
    },
    NoRange,
    Literal {
        literal: bool,
    },
    /// A string literal that pattern `source`, of level `owner`, does not
    /// match.
    Pattern {
        owner: Ty,
        source: String,
    },
}

/// An interval, and whether it is tainted: computed from a value whose
/// type chain holds a bound with an error, which is then the root cause
/// of anything it fails to prove (decision IV-19b).
type Tiv = (Iv, bool);

/// [`Tiv`] for a node that may have no interval (a type with no range,
/// such as a refinement whose chain meets a cycle) but is still tainted.
type Val = (Option<Iv>, bool);

/// The value a node of a type with no range computes with: it is only
/// read for its taint.
const ALL: Iv = Iv {
    lo: i128::MIN,
    hi: i128::MAX,
};

/// What the prover reads: the walker, and the facts it settles once.
pub(super) struct Prover<'w, 'e, 'a> {
    w: &'w Walk<'e, 'a>,
    /// Empty for a literal alone ([`Prover::literal_fits`]).
    origins: Rc<Origins>,
    tys: HashMap<u32, Ty>,
    memo: HashMap<u32, Val>,
    bind_memo: HashMap<usize, Val>,
    /// `arm_interval` per arm.
    arm_memo: HashMap<u32, Val>,
    /// [`Prover::bad_chain`] per type.
    bad_memo: HashMap<Ty, bool>,
    depth: usize,
    /// Whether a refinement whose bound has an error takes its widened
    /// range ([`Walk::widened_range`]): set while [`Prover::wide_iv`]
    /// runs, with the memos of the other mode in `other`.
    widen: bool,
    other: Memos,
    /// Each `+ - * /`, prefix `-` and `abs` computed in the normal mode:
    /// its result over the mathematical integers, before it is met with
    /// its type's range (design 437).
    raw: HashMap<u32, Iv>,
    /// [`Prover::block_guards`] per block.
    guards: HashMap<u32, Rc<Guards>>,
    /// [`Prover::changes`], built at the first `var` read narrowed.
    changes: Option<Rc<HashMap<usize, VarChanges>>>,
    /// A `var` read at this interval, with no narrowing: set while the
    /// declare-the-type fix tries the type (design 612).
    assume: Option<(usize, Iv)>,
    /// Per `var` and refused type, whether declaring the `var` at the
    /// type leaves every value written to it in range (VN-6).
    declares: HashMap<(usize, Ty), bool>,
    /// Set while [`Prover::why_divisor`] explains a divisor, so a trace
    /// cites a guard whose only fact is "not 0" (decision NZ-1).
    divisor_trace: bool,
    /// Set while [`Prover::why_refused`] explains a local read, to the
    /// range its position needs, so a trace prefers the dead guard whose
    /// fact covered it (IX-11, as amended).
    need_trace: Option<Iv>,
}

/// One place where a `var` may change (design 612): the point from which
/// the change has happened, the node that makes it, and the right side
/// when it is an assignment to the bare name.
#[derive(Clone, Copy)]
struct Change {
    point: u32,
    node: u32,
    how: How,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    /// An assignment, with its right side when the target is the bare
    /// name (not a field of it).
    Assign(Option<u32>),
    /// A `mut` argument or a `mut self` receiver. A `take` is not one: it
    /// is refused on an `Int`, the only type narrowed.
    Pass,
}

/// Which facts about a `var` read hold (design 612).
enum Live {
    /// None: a function literal changes the `var` with no E0420 (VN-3).
    Never,
    /// Those of sources that start after this change's point; all of them
    /// when there is none.
    After(Option<Change>),
}

/// The changes of one `var`.
#[derive(Default)]
struct VarChanges {
    /// Those outside a function literal that captures the `var`, sorted
    /// by point.
    flow: Vec<Change>,
    /// Those inside one. Each assignment and `mut` pass there is E0420
    /// at the literal, so narrowing ignores them (VN-3).
    closure: Vec<Change>,
    /// Whether one inside a literal carries no E0420: the `var` is then
    /// never narrowed.
    unreported: bool,
    /// Reads where the `var`'s type would flow into another inferred
    /// type ([`Prover::sealed`]), two at most: the declare-the-type fix
    /// is offered only when none but the refused read is (VN-6).
    flowing: Vec<u32>,
}

/// A block's statements by position, and those of them that teach the
/// statements after them something, in order (#489).
#[derive(Default)]
struct Guards {
    pos: HashMap<u32, usize>,
    conds: Vec<Taught>,
}

/// What the statement at position `at` of a block teaches the statements
/// after it: that `cond` was `truth` there. A diagnostic cites it as
/// `what`.
#[derive(Clone, Copy)]
struct Taught {
    at: usize,
    cond: u32,
    truth: bool,
    what: &'static str,
}

/// The memos that depend on [`Prover::widen`] or [`Prover::assume`];
/// [`Prover::swap_memos`] swaps each of them, so a new one is added there
/// too.
#[derive(Default)]
struct Memos {
    memo: HashMap<u32, Val>,
    bind_memo: HashMap<usize, Val>,
    arm_memo: HashMap<u32, Val>,
}

/// A call to a function that has a `requires` clause (designs 286, 436):
/// the call, the callee node, whose `Item` or `StdContract` reach the call
/// records, the callee, and the argument expression of each parameter by
/// name, `self` for a receiver.
pub(super) struct ReqSite {
    pub(super) call: u32,
    pub(super) at: u32,
    pub(super) callee: Callee,
    pub(super) args: Vec<(String, u32)>,
}

/// A call, and for each `requires` clause of its callee, whether the call
/// proves it.
pub(super) type Mask = (u32, Box<[bool]>);

/// The callee of a [`ReqSite`].
#[derive(Clone, Copy, Debug)]
pub(super) enum Callee {
    /// A package function, summarised from its own syntax.
    Fn(Item),
    /// A std function of `STD_REQUIRES`, by the name a message shows
    /// (`Seeded.int`): its clause is hand-summarised (decision RQ-8).
    Std(&'static str),
    /// A record with an invariant, its fields the parameters (design 937):
    /// judged by [`Prover::invariants`].
    Record(Invariant, Touch),
}

/// What a site does with a record that has an invariant.
#[derive(Clone, Copy, Debug)]
pub(super) enum Touch {
    Made,
    Assigned,
    Passed,
}

impl Callee {
    /// What the summary memo keys on.
    fn key(self) -> (usize, u32, &'static str) {
        match self {
            Callee::Fn(it) => (it.unit, it.node, ""),
            Callee::Std(name) => (usize::MAX, u32::MAX, name),
            Callee::Record(inv, _) => (inv.unit, inv.decl, ""),
        }
    }
}

/// An integer term of a `requires` clause over the callee's parameters,
/// by index (design 286).
enum Term {
    Point(i128),
    Param(usize),
    Neg(Box<Term>),
    Bin(Punct, Box<Term>, Box<Term>),
    Abs(Box<Term>),
    Min(Box<Term>, Box<Term>),
    Max(Box<Term>, Box<Term>),
    /// `x.clamp(low: a, high: b)`.
    Clamp(Box<Term>, Box<Term>, Box<Term>),
}

/// A `requires` clause as the judge reads it (decision RQ-2): any other
/// part is `Unknown`.
enum Clause {
    Bool(bool),
    /// A comparison, with the range of its terms' root integer type.
    Cmp(Punct, Term, Term, Iv),
    Not(Box<Clause>),
    And(Box<Clause>, Box<Clause>),
    Or(Box<Clause>, Box<Clause>),
    Unknown,
}

/// What a clause is for every value the arguments may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Truth {
    True,
    False,
    Unknown,
}

/// One callee's `requires` clauses, read once per file.
struct Summary {
    name: String,
    /// Each parameter's name and its root integer type's range.
    params: Vec<(String, Option<Iv>)>,
    /// What parameter `i` holds when a site gives it no argument: the
    /// interval and the type of a record's field. Empty for a function.
    declared: Vec<(Option<Iv>, Ty)>,
    /// Each clause's text, the parameters it reads, and its reading.
    clauses: Vec<(String, Vec<usize>, Clause)>,
}

/// What a site makes of a [`Summary`]'s clauses.
struct Judged {
    /// Whether each clause is proved.
    proved: Vec<bool>,
    /// The first clause that is certainly false.
    refuted: Option<usize>,
    /// Each parameter's interval, and its argument.
    args: Vec<Option<Iv>>,
    nodes: Vec<Option<u32>>,
}

impl<'w, 'e, 'a> Prover<'w, 'e, 'a> {
    pub(super) fn new(w: &'w Walk<'e, 'a>) -> Self {
        let tys = w
            .node_tys
            .iter()
            .map(|(n, t)| (*n, w.tab.settle(t)))
            .collect();
        Self::over(w, Rc::clone(w.origins()), tys)
    }

    /// Whether literal `leaf` is proved to fit refinement `t`: what a proof
    /// at the end of the file finds, asked while the file is typed.
    pub(super) fn literal_fits(w: &'w Walk<'e, 'a>, leaf: u32, t: &Ty) -> bool {
        // A literal is judged by its own text, so nothing around it counts.
        let tys = HashMap::from([(leaf, w.env.root(t))]);
        let mut p = Self::over(w, Rc::default(), tys);
        p.judge(leaf, &w.refinement_chain(t)).is_none()
    }

    fn over(w: &'w Walk<'e, 'a>, origins: Rc<Origins>, tys: HashMap<u32, Ty>) -> Self {
        Prover {
            w,
            origins,
            tys,
            memo: HashMap::new(),
            bind_memo: HashMap::new(),
            arm_memo: HashMap::new(),
            bad_memo: HashMap::new(),
            depth: 0,
            widen: false,
            other: Memos::default(),
            raw: HashMap::new(),
            guards: HashMap::new(),
            changes: None,
            assume: None,
            declares: HashMap::new(),
            divisor_trace: false,
            need_trace: None,
        }
    }

    /// Records `v` as operation `n`'s unclipped result, in the normal mode
    /// only: a widened interval proves nothing about the program as it is.
    fn note_raw(&mut self, n: u32, v: Iv) {
        if !self.widen {
            self.raw.insert(n, v);
        }
    }

    fn parent(&self, n: u32) -> Option<u32> {
        self.origins.parent(n)
    }

    fn kind(&self, n: u32) -> Option<SyntaxKind> {
        self.w.ast.kind(n)
    }

    fn ty(&self, n: u32) -> Option<&Ty> {
        self.tys.get(&n)
    }

    fn is_never(&self, n: u32) -> bool {
        matches!(self.ty(n), Some(Ty::Never))
    }

    fn op(&self, n: u32) -> Option<Punct> {
        self.w
            .ast
            .tokens(n)
            .find_map(|t| match self.w.ast.token(t)?.kind {
                TokenKind::Punct(p) => Some(p),
                _ => None,
            })
    }

    // ---- types ----

    /// The range of integer type `t`: a refinement's own range within its
    /// base's when known, else its root's.
    fn type_range(&self, t: &Ty) -> Option<Iv> {
        if self.widen && self.bad_level(t) {
            return self.w.widened_range(t);
        }
        if let Some((lo, hi)) = self.w.refined_range(t, 0) {
            return Some(Iv::new(lo, hi));
        }
        self.w.root_range(t)
    }

    fn node_range(&self, n: u32) -> Option<Iv> {
        let t = self.ty(n)?.clone();
        self.type_range(&t)
    }

    fn level(&self, t: &Ty) -> Level {
        match t {
            Ty::Named(Def::Prelude(_), _) => Level::Int(self.int_level(t)),
            Ty::Named(Def::Std(m, n), _) => match self.w.env.std.refinement_check(m, n) {
                Some(agl_ir::Refine::Int { .. }) => Level::Int(self.int_level(t)),
                Some(r) => other_level(r),
                None => Level::Unknown,
            },
            Ty::Named(Def::Pkg { module, name }, _) => {
                let Some((unit, decl)) = self.w.env.type_decl(*module, name) else {
                    return Level::Unknown;
                };
                let Some(ast) = self.w.env.ast(unit) else {
                    return Level::Unknown;
                };
                let Some(rd) = ast.node_of(decl, SyntaxKind::RefineDef) else {
                    return Level::Unknown;
                };
                // The root, a walk of the whole chain, only for an `in` level.
                if ast.has_keyword(rd, Keyword::In)
                    && matches!(self.w.env.root(t), Ty::Prim(p) if p.is_int())
                {
                    return Level::Int(self.int_level(t));
                }
                match crate::lower::refinement(self.w.env, unit, decl) {
                    Some(r) => other_level(r),
                    None => {
                        // `in ..` bounds nothing; any other form with no
                        // check (a bound that is not a literal, or a range
                        // over a type the table does not list) proves
                        // nothing (IV-9).
                        let sp = ast.span(rd);
                        let text: String = ast
                            .src
                            .get(sp.start as usize..sp.end as usize)
                            .unwrap_or("")
                            .split_whitespace()
                            .collect();
                        if text.ends_with("in..") {
                            return Level::Unknown;
                        }
                        // A level below with no check is named, not this
                        // one: this level is judged on its own check
                        // (decision IV-9b).
                        crate::lower::own_check(self.w.env, unit, decl)
                            .map_or(Level::Unchecked, other_level)
                    }
                }
            }
            _ => Level::Unknown,
        }
    }

    /// Whether `t` or a refinement it refines has a bound with an error.
    fn bad_chain(&mut self, t: &Ty) -> bool {
        if self.w.env.bad_bounds.is_empty() {
            return false;
        }
        if let Some(&b) = self.bad_memo.get(t) {
            return b;
        }
        let b = self.bad_level(t) || self.w.refinement_chain(t).iter().any(|l| self.bad_level(l));
        self.bad_memo.insert(t.clone(), b);
        b
    }

    /// Whether node `n`'s type chain holds a bad level.
    fn bad_node(&mut self, n: u32) -> bool {
        match self.ty(n).cloned() {
            Some(t) => self.bad_chain(&t),
            None => false,
        }
    }

    /// The range of node `n`'s root integer type.
    fn node_root(&self, n: u32) -> Option<Iv> {
        self.ty(n).and_then(|t| self.w.root_range(t))
    }

    /// Whether package refinement `t`'s bound has an error.
    fn bad_level(&self, t: &Ty) -> bool {
        let Ty::Named(Def::Pkg { module, name }, _) = t else {
            return false;
        };
        self.w
            .env
            .type_decl(*module, name)
            .is_some_and(|key| self.w.env.bad_bounds.contains(&key))
    }

    fn int_level(&self, t: &Ty) -> Option<Iv> {
        self.w.refined_range(t, 0).map(|(lo, hi)| Iv::new(lo, hi))
    }

    // ---- intervals ----

    /// The interval of integer expression `n`; `None` for any other.
    pub(super) fn iv(&mut self, n: u32) -> Option<Iv> {
        self.ivt(n).0
    }

    /// The interval of `n` with each refinement whose bound has an error
    /// at its widened range: it holds every value `n` may take whatever
    /// fix the bound gets (decision IV-19c).
    fn wide_iv(&mut self, n: u32) -> Option<Iv> {
        self.swap_mode();
        let v = self.iv(n);
        self.swap_mode();
        v
    }

    fn swap_mode(&mut self) {
        self.widen = !self.widen;
        let mut other = std::mem::take(&mut self.other);
        self.swap_memos(&mut other);
        self.other = other;
    }

    /// Swaps the prover's [`Memos`] with `m`.
    fn swap_memos(&mut self, m: &mut Memos) {
        std::mem::swap(&mut self.memo, &mut m.memo);
        std::mem::swap(&mut self.bind_memo, &mut m.bind_memo);
        std::mem::swap(&mut self.arm_memo, &mut m.arm_memo);
    }

    /// Whether node `n` is tainted, an interval or not.
    fn tainted(&mut self, n: u32) -> bool {
        self.ivt(n).1
    }

    /// [`Prover::iv`], and whether it is tainted: `n`'s type chain holds a
    /// bad level, or its value is computed from a tainted operand. A node
    /// whose type has no range (a refinement whose chain meets a cycle,
    /// or what is computed from one) has no interval, but may be tainted.
    fn ivt(&mut self, n: u32) -> Val {
        if let Some(v) = self.memo.get(&n) {
            return *v;
        }
        let range = self.node_range(n);
        // With no bad level in the package nothing is tainted, so a node
        // with no range has nothing to compute.
        if range.is_none() && self.w.env.bad_bounds.is_empty() {
            return (None, false);
        }
        let own = self.bad_node(n);
        if self.depth > MAX_NEST {
            return (range, own);
        }
        // A cycle, which the tree should not hold, gets the type's range.
        self.memo.insert(n, (range, own));
        self.depth += 1;
        let v = self.compute(n, range.unwrap_or(ALL));
        self.depth -= 1;
        let v = match (range, v) {
            (Some(range), Some((v, t))) => (Some(fit(v, range, self.node_root(n))), t || own),
            (range, v) => (range, own || v.is_some_and(|(_, t)| t)),
        };
        self.memo.insert(n, v);
        v
    }

    fn compute(&mut self, n: u32, range: Iv) -> Option<Tiv> {
        let w = self.w;
        match self.kind(n)? {
            SyntaxKind::Literal => w.const_int(&w.ast, n).map(|v| (Iv::point(v), false)),
            SyntaxKind::ParenExpr => {
                let (v, t) = self.ivt(w.ast.nodes(n).next()?);
                Some((v.unwrap_or(range), t))
            }
            SyntaxKind::PrefixExpr if self.op(n) == Some(Punct::Minus) => {
                let inner = w.ast.nodes(n).next()?;
                // A negated literal is one value: its magnitude may lie
                // outside the type (`-128` at `Int8`), so it is not met
                // with the type's range first.
                if let Some(v) = w.const_int(&w.ast, inner) {
                    let v = Iv::point(v).neg();
                    self.note_raw(n, v);
                    return Some((v, false));
                }
                let (v, t) = self.ivt(inner);
                let v = v.map(Iv::neg);
                if let Some(v) = v {
                    self.note_raw(n, v);
                }
                Some((v.unwrap_or(range), t))
            }
            SyntaxKind::BinExpr => self.chain(n),
            SyntaxKind::NameExpr => self.name(n),
            SyntaxKind::CallExpr => self.call(n, range),
            // `T.min_value` and `T.max_value` are known points (IV-18).
            SyntaxKind::FieldExpr => w
                .facts
                .int_consts
                .get(&n)
                .map(|&(v, _)| (Iv::point(v), false)),
            SyntaxKind::Block => {
                let (v, t) = self.ivt(self.tail(n)?);
                Some((v.unwrap_or(range), t))
            }
            SyntaxKind::IfExpr | SyntaxKind::MatchExpr => {
                let mut out: Option<Tiv> = None;
                for b in self.branches(n) {
                    if self.is_never(b) {
                        continue;
                    }
                    let (v, t) = self.ivt(b);
                    let v = v.unwrap_or(range);
                    out = Some(out.map_or((v, t), |(o, ot)| (o.hull(v), ot || t)));
                }
                out
            }
            _ => None,
        }
    }

    /// An arithmetic operator chain, along its left spine without
    /// recursion, so its length is unbounded.
    fn chain(&mut self, n: u32) -> Option<Tiv> {
        let w = self.w;
        let mut spine = Vec::new();
        let mut cur = n;
        while self.kind(cur) == Some(SyntaxKind::BinExpr)
            && matches!(
                self.op(cur),
                Some(Punct::Plus | Punct::Minus | Punct::Star | Punct::Slash | Punct::Percent)
            )
            && (cur == n || !self.memo.contains_key(&cur))
        {
            spine.push(cur);
            cur = w.ast.nodes(cur).next()?;
        }
        if spine.is_empty() {
            return None;
        }
        let (mut acc, mut taint) = self.ivt(cur);
        while let Some(b) = spine.pop() {
            let range = self.node_range(b);
            let (right, rt) = match w.ast.nodes(b).nth(1) {
                Some(r) => self.ivt(r),
                None => (None, false),
            };
            taint = taint || rt || self.bad_node(b);
            let v = match (acc, right, self.op(b)) {
                (Some(a), Some(r), Some(op)) => {
                    let raw = match op {
                        Punct::Plus => Some(a.add(r)),
                        Punct::Minus => Some(a.sub(r)),
                        Punct::Star => Some(a.mul(r)),
                        Punct::Slash => a.div(r),
                        _ => None,
                    };
                    if let Some(raw) = raw {
                        self.note_raw(b, raw);
                    }
                    match op {
                        // A divisor that is zero alone has its E0710; the
                        // dividend's interval stands in, so nothing cascades.
                        Punct::Slash => Some(raw.unwrap_or(a)),
                        Punct::Percent => Some(a.rem(r).unwrap_or(a)),
                        _ => raw,
                    }
                }
                _ => None,
            };
            let v = match (v, range) {
                (Some(v), Some(r)) => Some(fit(v, r, self.node_root(b))),
                (_, r) => r,
            };
            if b != n {
                self.memo.insert(b, (v, taint));
            }
            acc = v;
        }
        Some((acc.unwrap_or(ALL), taint))
    }

    /// `min`, `max`, `abs` and `clamp` on an integer, and a lossless
    /// conversion `T(x)`, which keeps its operand's interval (IV-5); the
    /// call's `range` when an operand has none.
    fn call(&mut self, n: u32, range: Iv) -> Option<Tiv> {
        let w = self.w;
        let callee = w.ast.nodes(n).next()?;
        let args: Vec<u32> = w
            .ast
            .node_of(n, SyntaxKind::ArgList)
            .map(|l| {
                w.ast
                    .nodes(l)
                    .filter_map(|a| w.ast.nodes(a).last())
                    .collect()
            })
            .unwrap_or_default();
        if self.kind(callee) == Some(SyntaxKind::NameExpr)
            && w.res.conversions.contains_key(&callee)
        {
            return match args.as_slice() {
                [x] => {
                    let (v, t) = self.ivt(*x);
                    Some((v.or_else(|| self.code_points(*x)).unwrap_or(range), t))
                }
                _ => None,
            };
        }
        if self.kind(callee) != Some(SyntaxKind::FieldExpr) || !w.facts.std.contains_key(&callee) {
            return None;
        }
        let member = w.ast.lower(callee).map(|t| w.ast.text(t))?;
        if !matches!(
            (member, args.len()),
            ("min" | "max", 1) | ("abs", 0) | ("clamp", 2)
        ) {
            return None;
        }
        let (recv, mut taint) = self.ivt(w.ast.nodes(callee).next()?);
        let mut vals = Vec::with_capacity(args.len());
        for &a in &args {
            let (v, t) = self.ivt(a);
            taint |= t;
            vals.push(v);
        }
        let arg = |i: usize| vals.get(i).copied().flatten();
        let v = (|| {
            let recv = recv?;
            Some(match member {
                "min" => recv.min(arg(0)?),
                "max" => recv.max(arg(0)?),
                // `max(low, min(x, high))`, as the native computes it, so
                // `low > high` stays sound.
                "clamp" => arg(0)?.max(recv.min(arg(1)?)),
                _ => recv.abs(),
            })
        })();
        if let (Some(v), "abs") = (v, member) {
            self.note_raw(n, v);
        }
        Some((v.unwrap_or(range), taint))
    }

    /// What `T(x)` may be of a `Char` `x`: a literal's own code point, or
    /// any there is. `None` when `x` is no `Char`.
    fn code_points(&self, x: u32) -> Option<Iv> {
        if let [c] = self.w.ast.chars_of(x).as_slice() {
            return Some(Iv::point(i128::from(u32::from(*c))));
        }
        let root = self.w.env.root(self.ty(x)?);
        (root == Ty::Prim(Prim::Char)).then(|| Iv::new(CODE_POINTS.0, CODE_POINTS.1))
    }

    /// A name: a local's interval, narrowed where it is read, or a
    /// constant's (IV-3).
    fn name(&mut self, n: u32) -> Option<Tiv> {
        let w = self.w;
        if let Some(&id) = w.res.locals.get(&n) {
            if let Some((a, v)) = self.assume
                && a == id
            {
                return Some((v, false));
            }
            let ((base, taint), immutable) = self.binding(id);
            let Some(base) = base else {
                return Some((ALL, taint));
            };
            // A `var` is narrowed until it changes (D-53); a `mut`
            // parameter is not (VN-5).
            let var = !immutable && self.is_var(id);
            if !immutable && !var {
                return Some((base, taint));
            }
            let (v, narrowed) = self.narrow(n, id, base, var, None);
            return Some((v, taint || narrowed));
        }
        let it = w.facts.items.get(&n)?;
        if it.kind != ItemKind::Const {
            return None;
        }
        let init = |ast: &crate::syntax::Ast<'_>| ast.nodes(it.node).last();
        if it.unit == w.unit {
            let (v, t) = self.ivt(init(&w.ast)?);
            return v.map(|v| (v, t));
        }
        let ast = w.env.ast(it.unit)?;
        let i = init(&ast)?;
        w.const_int(&ast, i).map(|v| (Iv::point(v), false))
    }

    /// The interval a local starts with, tainted when its initializer or
    /// `match` scrutinee is, and whether it is immutable.
    fn binding(&mut self, id: usize) -> (Val, bool) {
        let w = self.w;
        let Some(bn) = self.origins.binder(id) else {
            return ((None, false), false);
        };
        let ty = w.bindings.get(&id).map(|t| w.tab.settle(t));
        let range = ty.as_ref().and_then(|t| self.type_range(t));
        let immutable = match self.kind(bn) {
            Some(SyntaxKind::VarStmt) => false,
            Some(SyntaxKind::Param | SyntaxKind::LamParam) => !w.ast.has_keyword(bn, Keyword::Mut),
            _ => true,
        };
        if !immutable {
            return ((range, false), false);
        }
        if let Some(v) = self.bind_memo.get(&id) {
            return (*v, true);
        }
        self.bind_memo.insert(id, (range, false));
        let parent = self.parent(bn);
        let (v, taint) = match parent.and_then(|p| self.kind(p).map(|k| (p, k))) {
            Some((p, SyntaxKind::LetStmt)) if self.kind(bn) == Some(SyntaxKind::BindPat) => {
                match w.ast.nodes(p).last().filter(|&i| i != bn) {
                    Some(init) => self.ivt(init),
                    None => (None, false),
                }
            }
            // A bare binding pattern of a `match` arm gets what the arm
            // leaves of the scrutinee (IV-4).
            Some((arm, SyntaxKind::MatchArm)) if w.ast.nodes(arm).next() == Some(bn) => {
                self.arm_interval(arm)
            }
            Some((f, SyntaxKind::ForStmt)) if self.kind(bn) == Some(SyntaxKind::BindPat) => {
                self.loop_interval(f)
            }
            _ => (None, false),
        };
        // A value at a refined binding type was judged against it where
        // it was bound (IV-21): only a root type keeps one outside it.
        let root = ty
            .as_ref()
            .filter(|t| w.env.refinement_base(t).is_none())
            .and_then(|t| w.root_range(t));
        let v = match (v, range) {
            (Some(v), Some(r)) => (Some(fit(v, r, root)), taint),
            (v, r) => (v.or(r), taint),
        };
        self.bind_memo.insert(id, v);
        (v, true)
    }

    /// The interval of the loop name of `for` `f` over a range (DOC-SPEC
    /// 12): from the start's low to the end's high under `..=`, or one
    /// below it under `..<`. `None` for a `for` over a collection, and when
    /// that interval is empty: the body never runs, and the name keeps its
    /// type's range (R-2, IMP-13).
    fn loop_interval(&mut self, f: u32) -> Val {
        let w = self.w;
        let mut inclusive = false;
        let mut range = false;
        for t in w.ast.tokens(f) {
            if let Some(TokenKind::Punct(op)) = w.ast.token(t).map(|k| k.kind)
                && op.is_range_op()
            {
                (range, inclusive) = (true, op.range_is_inclusive());
            }
        }
        let mut bounds = w.ast.nodes(f).skip(1);
        let (Some(start), Some(end)) = (bounds.next(), bounds.next()) else {
            return (None, false);
        };
        if !range {
            return (None, false);
        }
        let (a, ta) = self.ivt(start);
        let (b, tb) = self.ivt(end);
        let taint = ta || tb;
        let (Some(a), Some(b)) = (a, b) else {
            return (None, taint);
        };
        let top = if inclusive {
            b.hi
        } else {
            b.hi.saturating_sub(1)
        };
        if a.is_empty() || b.is_empty() || top < a.lo {
            return (None, taint);
        }
        (Some(Iv::new(a.lo, top)), taint)
    }

    /// What arm `arm` leaves of its `match`'s integer scrutinee: a literal
    /// or range pattern's values, or for any other pattern the scrutinee
    /// with earlier literal and range arms trimmed off its ends (IV-4);
    /// tainted when the scrutinee is.
    fn arm_interval(&mut self, arm: u32) -> Val {
        if let Some(v) = self.arm_memo.get(&arm) {
            return *v;
        }
        let scrutinee = self.parent(arm).and_then(|m| self.w.ast.nodes(m).next());
        let (s, taint) = match scrutinee {
            Some(s) => self.ivt(s),
            None => (None, false),
        };
        let v = (s.and_then(|s| self.arm_trim(arm, s)), taint);
        self.arm_memo.insert(arm, v);
        v
    }

    /// What arm `arm` leaves of scrutinee interval `s`.
    fn arm_trim(&self, arm: u32, s: Iv) -> Option<Iv> {
        let w = self.w;
        let m = self.parent(arm)?;
        let pat = w.ast.nodes(arm).next()?;
        if let Some(p) = self.pattern_iv(pat) {
            return Some(p.meet(s));
        }
        let earlier: Vec<Iv> = w
            .ast
            .nodes(m)
            .filter(|&a| self.kind(a) == Some(SyntaxKind::MatchArm))
            .take_while(|&a| a != arm)
            .filter_map(|a| self.pattern_iv(w.ast.nodes(a).next()?))
            .collect();
        let mut r = s;
        loop {
            let before = r;
            for p in &earlier {
                if p.lo <= r.lo && r.lo <= p.hi {
                    r.lo = p.hi.saturating_add(1);
                }
                if p.lo <= r.hi && r.hi <= p.hi {
                    r.hi = p.lo.saturating_sub(1);
                }
            }
            if r == before || r.is_empty() {
                break;
            }
        }
        Some(r)
    }

    fn pattern_iv(&self, p: u32) -> Option<Iv> {
        match self.kind(p)? {
            SyntaxKind::LiteralPat => match self.w.int_values(p).as_slice() {
                [v] => Some(Iv::point(*v)),
                _ => None,
            },
            SyntaxKind::RangePat => self.w.range_bounds(p).map(|(lo, hi)| Iv::new(lo, hi)),
            _ => None,
        }
    }

    /// `base` narrowed by what the code around use `n` of local `id` has
    /// tested. The walk looks at no more than `MAX_LOOK` ancestors and
    /// earlier statements: a fact it does not reach only leaves the
    /// interval wider, which stays sound (decision IV-12). Tainted when a
    /// fact comes from a tainted operand (`if n < r`). When `var`, a fact
    /// holds only while nothing can have changed the `var` since its
    /// source ran (design 612).
    ///
    /// With `trace`, each source it reads is cited there, and so is each
    /// dead guard's fact and what ended it; nothing traced is a fact, so
    /// the interval returned is the same with or without it (IMP-13).
    fn narrow(
        &mut self,
        n: u32,
        id: usize,
        base: Iv,
        var: bool,
        trace: Option<&mut why::Trace>,
    ) -> (Iv, bool) {
        let (facts, taint) = self.narrow_facts(n, id, var, trace);
        (apply(base, &facts), taint)
    }

    /// The facts [`Prover::narrow`] applies at read `n` of local `id`,
    /// each live there, and whether one comes from a tainted operand.
    fn narrow_facts(
        &mut self,
        n: u32,
        id: usize,
        var: bool,
        mut trace: Option<&mut why::Trace>,
    ) -> (Vec<Fact>, bool) {
        let w = self.w;
        // For a `var`, the facts of a source that starts at or before the
        // last change that can run before `n` are dead (design 612).
        let last = if var {
            match self.last_change(n, id) {
                Live::After(last) => last,
                // Only a function literal's change gives `Never`, and that
                // is E0420, which leaves no refusal to explain.
                Live::Never => return (Vec::new(), false),
            }
        } else {
            None
        };
        let live = |k: u32| last.is_none_or(|c| w.ast.span(k).start > c.point);
        let mut facts: Vec<Fact> = Vec::new();
        let mut taint = false;
        let mut child = n;
        let mut look = 0usize;
        // A condition's facts, cited as `what` when tracing; a dead one's
        // are read only then, into a vector that is thrown away.
        let guard = |this: &mut Self,
                     trace: &mut Option<&mut why::Trace>,
                     facts: &mut Vec<Fact>,
                     taint: &mut bool,
                     cond: u32,
                     truth: bool,
                     what: &str| {
            if live(cond) {
                let from = facts.len();
                this.cond(cond, truth, id, facts, taint);
                if let Some(t) = trace.as_deref_mut() {
                    this.trace_guard(t, cond, what, facts.get(from..).unwrap_or_default(), true);
                }
            } else if let Some(t) = trace.as_deref_mut()
                && t.wants_dead()
            {
                let (mut dead, mut dead_taint) = (Vec::new(), false);
                this.cond(cond, truth, id, &mut dead, &mut dead_taint);
                this.trace_guard(t, cond, what, &dead, false);
            }
        };
        while let Some(p) = self.parent(child) {
            look += 1;
            if look > MAX_LOOK {
                break;
            }
            match self.kind(p) {
                Some(SyntaxKind::IfExpr) => {
                    let mut kids = w.ast.nodes(p);
                    if let (Some(cond), Some(then)) = (kids.next(), kids.next()) {
                        if child == then {
                            guard(
                                self,
                                &mut trace,
                                &mut facts,
                                &mut taint,
                                cond,
                                true,
                                "the guard",
                            );
                        } else if kids.next() == Some(child) {
                            let what = "the `else` of the guard";
                            guard(self, &mut trace, &mut facts, &mut taint, cond, false, what);
                        }
                    }
                }
                // A deferred call reads its arguments at block exit, after
                // whatever follows it (VN-8); a loop that changes the `var`
                // runs the change before the read on a later pass. A `for`
                // reads its range once, before its body.
                Some(SyntaxKind::DeferStmt) if var => {
                    if let Some(t) = trace.as_deref_mut() {
                        self.trace_defer(t, p);
                    }
                    break;
                }
                Some(SyntaxKind::ForStmt)
                    if var && w.ast.nodes(p).last() == Some(child) && self.changed_in(p, id) =>
                {
                    if let Some(t) = trace.as_deref_mut() {
                        self.trace_loop(t, p);
                    }
                    break;
                }
                // A `while` condition holds on entry to each pass of the
                // body, and dies at a change before the read (WN-1); a read
                // in the condition gets nothing from it.
                Some(SyntaxKind::WhileStmt) => {
                    // Whether a guard inside the loop was already cited
                    // dead, read before the condition's own `guard`: only a
                    // dead condition cited here, with none before it, makes
                    // the loop line below say nothing new.
                    let was_dead = trace.as_deref().is_some_and(why::Trace::cited_dead);
                    let mut kids = w.ast.nodes(p);
                    if let (Some(cond), Some(body)) = (kids.next(), kids.last())
                        && child == body
                    {
                        let what = "the loop condition";
                        guard(self, &mut trace, &mut facts, &mut taint, cond, true, what);
                    }
                    if var && self.changed_in(p, id) {
                        // A dead condition ends every fact from before the
                        // loop too, so the change that ended it says it all.
                        if let Some(t) = trace.as_deref_mut()
                            && (was_dead || !t.cited_dead())
                        {
                            self.trace_loop(t, p);
                        }
                        break;
                    }
                }
                Some(SyntaxKind::WhileLetStmt | SyntaxKind::LoopStmt)
                    if var && self.changed_in(p, id) =>
                {
                    if let Some(t) = trace.as_deref_mut() {
                        self.trace_loop(t, p);
                    }
                    break;
                }
                Some(SyntaxKind::BinExpr) => {
                    let side = match self.op(p) {
                        Some(Punct::AndAnd) => Some(true),
                        Some(Punct::OrOr) => Some(false),
                        _ => None,
                    };
                    if let Some(side) = side {
                        let mut kids = w.ast.nodes(p);
                        if let (Some(left), Some(right)) = (kids.next(), kids.next())
                            && child == right
                        {
                            guard(
                                self,
                                &mut trace,
                                &mut facts,
                                &mut taint,
                                left,
                                side,
                                "the guard",
                            );
                        }
                    }
                }
                Some(SyntaxKind::MatchArm) => {
                    if let Some(m) = self.parent(p)
                        && let Some(s) = w.ast.nodes(m).next()
                        && self.names(s) == Some(id)
                        && w.ast.nodes(p).next() != Some(child)
                        && (live(s) || trace.is_some())
                        && let (Some(v), t) = self.arm_interval(p)
                    {
                        let pat = w.ast.nodes(p).next().unwrap_or(p);
                        // An arm after one that matches 0 leaves 0 out,
                        // though zero may sit inside `v` (NZ-3).
                        let got = if self.arm_skips_zero(p) {
                            vec![Fact::In(v), Fact::Not(0)]
                        } else {
                            vec![Fact::In(v)]
                        };
                        if live(s) {
                            facts.extend_from_slice(&got);
                            taint |= t;
                        }
                        if let Some(tr) = trace.as_deref_mut() {
                            self.trace_guard(tr, pat, "the arm", &got, live(s));
                        }
                    }
                }
                Some(SyntaxKind::Block) => {
                    // Each statement before `child` counts against
                    // `MAX_LOOK`; only the guards among them give facts.
                    let g = self.block_guards(p);
                    let at = g.pos.get(&child).copied().unwrap_or(g.pos.len());
                    let reach = at.min(MAX_LOOK.saturating_sub(look));
                    let conds = g
                        .conds
                        .get(..g.conds.partition_point(|c| c.at < reach))
                        .unwrap_or_default();
                    // Facts are read in source order; a trace cites
                    // nearest first, so it walks the same guards back.
                    let mut read = Vec::new();
                    for &Taught { cond, truth, .. } in conds {
                        if live(cond) {
                            let from = facts.len();
                            self.cond(cond, truth, id, &mut facts, &mut taint);
                            if trace.is_some() {
                                read.push((from, facts.len()));
                            }
                        }
                    }
                    if let Some(t) = trace.as_deref_mut() {
                        let mut read = read.into_iter().rev();
                        for &Taught {
                            cond, truth, what, ..
                        } in conds.iter().rev()
                        {
                            if live(cond) {
                                let Some((from, to)) = read.next() else { break };
                                let got = facts.get(from..to).unwrap_or_default();
                                self.trace_guard(t, cond, what, got, true);
                            } else if t.wants_dead() {
                                let (mut dead, mut dead_taint) = (Vec::new(), false);
                                self.cond(cond, truth, id, &mut dead, &mut dead_taint);
                                self.trace_guard(t, cond, what, &dead, false);
                            } else {
                                break;
                            }
                        }
                    }
                    look += at;
                }
                _ => {}
            }
            child = p;
        }
        if let Some(t) = trace {
            if let Some(c) = last {
                self.trace_end(t, c);
            }
            self.trace_more(t);
        }
        (facts, taint)
    }

    /// Whether divisor `d` is a local read where a live guard says it is
    /// not zero (`!= 0`, or `== 0` when false): the ruling on #662 keeps
    /// that fact beside the interval, which has no gap (decision NZ-1).
    /// Only the divisor rule reads it (NZ-2).
    fn nonzero(&mut self, d: u32) -> bool {
        let Some((d, id, var)) = self.guardable(d) else {
            return false;
        };
        // A name bound by an arm after one that matches 0 (NZ-3).
        if !var
            && let Some(bn) = self.origins.binder(id)
            && let Some(arm) = self.parent(bn)
            && self.kind(arm) == Some(SyntaxKind::MatchArm)
            && self.w.ast.nodes(arm).next() == Some(bn)
            && self.arm_skips_zero(arm)
        {
            return true;
        }
        let (facts, taint) = self.narrow_facts(d, id, var, None);
        !taint && facts.iter().any(|f| matches!(f, Fact::Not(0)))
    }

    /// Divisor `d` without its parentheses, when it is a local that
    /// narrowing reads, with the local and whether it is a `var`: a
    /// `mut` parameter is not narrowed (VN-5).
    pub(super) fn guardable(&mut self, d: u32) -> Option<(u32, usize, bool)> {
        let d = self.unparen(d);
        let &id = self.w.res.locals.get(&d)?;
        let (_, immutable) = self.binding(id);
        let var = !immutable && self.is_var(id);
        (immutable || var).then_some((d, id, var))
    }

    /// Whether `arm` has a pattern with no interval of its own (a
    /// wildcard or a binding) and an earlier arm's pattern holds 0.
    fn arm_skips_zero(&self, arm: u32) -> bool {
        let w = self.w;
        let Some(m) = self.parent(arm) else {
            return false;
        };
        if w.ast
            .nodes(arm)
            .next()
            .and_then(|p| self.pattern_iv(p))
            .is_some()
        {
            return false;
        }
        w.ast
            .nodes(m)
            .filter(|&a| self.kind(a) == Some(SyntaxKind::MatchArm))
            .take_while(|&a| a != arm)
            .filter_map(|a| self.pattern_iv(w.ast.nodes(a).next()?))
            .any(|p| p.holds(0))
    }

    /// Block `b`'s [`Guards`], worked out once: `narrow` asks for them at
    /// each use of a local, and a long block would otherwise be read
    /// statement by statement every time.
    fn block_guards(&mut self, b: u32) -> Rc<Guards> {
        if let Some(g) = self.guards.get(&b) {
            return Rc::clone(g);
        }
        let mut g = Guards::default();
        for (i, s) in self.w.ast.nodes(b).enumerate() {
            g.pos.insert(s, i);
            // The statements after an `if` that never falls through run
            // only when its condition was false, and those after an
            // `assert` only when its condition was true.
            let taught = if self.kind(s) == Some(SyntaxKind::AssertStmt) {
                self.w
                    .ast
                    .nodes(s)
                    .next()
                    .map(|cond| (cond, true, "the assertion"))
            } else {
                self.never_guard(s)
                    .map(|(cond, _)| (cond, false, "the guard"))
            };
            if let Some((cond, truth, what)) = taught {
                g.conds.push(Taught {
                    at: i,
                    cond,
                    truth,
                    what,
                });
            }
        }
        let g = Rc::new(g);
        self.guards.insert(b, Rc::clone(&g));
        g
    }

    /// The condition and block of statement `s` when it is an `if` whose
    /// block has type `Never`: the rest of the block runs only when the
    /// condition was false, and never after the block.
    fn never_guard(&self, s: u32) -> Option<(u32, u32)> {
        let w = self.w;
        if self.kind(s) != Some(SyntaxKind::ExprStmt) {
            return None;
        }
        let e = w.ast.nodes(s).next()?;
        if self.kind(e) != Some(SyntaxKind::IfExpr) {
            return None;
        }
        let mut kids = w.ast.nodes(e);
        let cond = kids.next()?;
        let then = kids.next()?;
        self.is_never(then).then_some((cond, then))
    }

    /// Whether local `id` is a `var`.
    fn is_var(&self, id: usize) -> bool {
        (self.origins.binder(id)).is_some_and(|b| self.kind(b) == Some(SyntaxKind::VarStmt))
    }

    /// Every `var`'s changes (design 612), found in one walk of the file
    /// the first time they are asked for: each assignment whose place
    /// starts at the `var`, from the end of the statement (its right side
    /// is read before the write, VN-1), and each `mut` argument and `mut
    /// self` receiver that starts at it, from the start of the place
    /// (VN-10). With them, each `var`'s first reads that are not
    /// [`Prover::sealed`].
    fn changes(&mut self) -> Rc<HashMap<usize, VarChanges>> {
        if let Some(c) = &self.changes {
            return Rc::clone(c);
        }
        let w = self.w;
        let mut all: HashMap<usize, VarChanges> = HashMap::new();
        // `reported`: whether a change inside a literal that captures the
        // `var` is E0420 there.
        let mut add = |place: u32, node: u32, point: u32, how: How, reported: bool| {
            let root = super::capture::root_node(w.ast, place);
            if w.ast.kind(root) != Some(SyntaxKind::NameExpr) {
                return;
            }
            let Some(&id) = w.res.locals.get(&root) else {
                return;
            };
            if !self.is_var(id) {
                return;
            }
            let how = match how {
                How::Assign(rhs) => How::Assign(rhs.filter(|_| root == place)),
                How::Pass => How::Pass,
            };
            let c = Change { point, node, how };
            let e = all.entry(id).or_default();
            if w.res.captures.contains_key(&root) {
                e.closure.push(c);
                e.unreported |= !reported;
            } else {
                e.flow.push(c);
            }
        };
        // Each read of a `var` that is not sealed, with the `var`.
        let mut flowing: Vec<(usize, u32)> = Vec::new();
        for ev in w.ast.tree().preorder() {
            let WalkEvent::Enter(n) = ev else { continue };
            match w.ast.kind(n) {
                Some(SyntaxKind::AssignStmt) => {
                    let mut kids = w.ast.nodes(n);
                    if let Some(target) = kids.next() {
                        let how = How::Assign(kids.last());
                        add(target, n, w.ast.span(n).end, how, true);
                    }
                }
                Some(SyntaxKind::Arg) => {
                    if w.ast.has_keyword(n, Keyword::Mut)
                        && let Some(e) = w.ast.nodes(n).next()
                    {
                        add(e, e, w.ast.span(e).start, How::Pass, true);
                    }
                }
                Some(SyntaxKind::NameExpr) => {
                    if let Some(&id) = w.res.locals.get(&n)
                        && self.is_var(id)
                        && !self.sealed(n)
                    {
                        flowing.push((id, n));
                    }
                }
                _ => {}
            }
        }
        for &r in &w.mut_receivers {
            // A `mut self` call on a captured `var` is E0420 when the name
            // pass marked it.
            let root = super::capture::root_node(w.ast, r);
            let reported = w.res.captured_mut.contains_key(&root);
            add(r, r, w.ast.span(r).start, How::Pass, reported);
        }
        for (id, n) in flowing {
            let e = all.entry(id).or_default();
            if e.flowing.len() < 2 {
                e.flowing.push(n);
            }
        }
        for c in all.values_mut() {
            c.flow.sort_by_key(|c| (c.point, c.node));
            c.closure.sort_by_key(|c| (c.point, c.node));
        }
        let all = Rc::new(all);
        self.changes = Some(Rc::clone(&all));
        all
    }

    /// For read `u` of `var` `id`, which facts hold: none when a literal
    /// changes the `var` with no E0420 (VN-3), else those after the last
    /// change that can run between a fact source and `u`, if any. One
    /// [`Prover::apart`] from `u` cannot. Past `MAX_LOOK` changes or
    /// ancestors the change met counts, which only drops facts.
    fn last_change(&mut self, u: u32, id: usize) -> Live {
        let all = self.changes();
        let Some(c) = all.get(&id) else {
            return Live::After(None);
        };
        if c.unreported {
            return Live::Never;
        }
        let w = self.w;
        let at = w.ast.span(u).start;
        let before = c.flow.partition_point(|c| c.point < at);
        let earlier = c.flow.get(..before).unwrap_or_default();
        if earlier.is_empty() {
            return Live::After(None);
        }
        // Each ancestor of `u`, with its child on the way to `u`.
        let mut toward: HashMap<u32, u32> = HashMap::new();
        let mut x = u;
        while let Some(p) = self.parent(x)
            && toward.len() < MAX_LOOK
        {
            toward.insert(p, x);
            x = p;
        }
        for (i, ch) in earlier.iter().rev().enumerate() {
            if i >= MAX_LOOK || !self.apart(ch.node, &toward) {
                return Live::After(Some(*ch));
            }
        }
        Live::After(None)
    }

    /// Whether change node `c` sits where it cannot run on the way to the
    /// read whose ancestors `toward` maps to their child on its side: in
    /// the other branch of their lowest common `if`, in the body of
    /// another arm of their lowest common `match` (VN-9), or in the block
    /// of a [`Prover::never_guard`] statement of their lowest common block,
    /// which does not reach the statements after it.
    fn apart(&self, c: u32, toward: &HashMap<u32, u32>) -> bool {
        let w = self.w;
        let mut side = c;
        let mut look = 0usize;
        let (top, read_side) = loop {
            let Some(p) = self.parent(side) else {
                return false;
            };
            look += 1;
            if look > MAX_LOOK {
                return false;
            }
            if let Some(&r) = toward.get(&p) {
                break (p, r);
            }
            side = p;
        };
        if side == read_side {
            return false;
        }
        match self.kind(top) {
            Some(SyntaxKind::IfExpr) => {
                let cond = w.ast.nodes(top).next();
                cond != Some(side) && cond != Some(read_side)
            }
            Some(SyntaxKind::MatchExpr) => {
                self.kind(side) == Some(SyntaxKind::MatchArm)
                    && self.kind(read_side) == Some(SyntaxKind::MatchArm)
                    && w.ast
                        .nodes(side)
                        .last()
                        .is_some_and(|body| self.holds(body, c))
            }
            Some(SyntaxKind::Block) => self
                .never_guard(side)
                .is_some_and(|(_, then)| self.holds(then, c)),
            _ => false,
        }
    }

    /// Whether node `outer`'s span holds node `inner`'s.
    fn holds(&self, outer: u32, inner: u32) -> bool {
        let (o, i) = (self.w.ast.span(outer), self.w.ast.span(inner));
        o.start <= i.start && i.end <= o.end
    }

    /// Whether `var` read `r` sits where its type cannot flow into another
    /// inferred type (VN-6): an operand of an arithmetic or comparison
    /// operator, or an argument of a call to a package function that is
    /// not generic. An assignment's target is a write, so sealed too.
    fn sealed(&self, r: u32) -> bool {
        let w = self.w;
        let mut x = r;
        let p = loop {
            match self.parent(x) {
                Some(p) if self.kind(p) == Some(SyntaxKind::ParenExpr) => x = p,
                Some(p) => break p,
                None => return false,
            }
        };
        match self.kind(p) {
            Some(SyntaxKind::AssignStmt) => w.ast.nodes(p).next() == Some(x),
            Some(SyntaxKind::BinExpr) => matches!(
                self.op(p),
                Some(
                    Punct::Plus
                        | Punct::Minus
                        | Punct::Star
                        | Punct::Slash
                        | Punct::Percent
                        | Punct::EqEq
                        | Punct::NotEq
                        | Punct::Lt
                        | Punct::Le
                        | Punct::Gt
                        | Punct::Ge
                )
            ),
            Some(SyntaxKind::PrefixExpr) => self.op(p) == Some(Punct::Minus),
            Some(SyntaxKind::Arg) => self
                .parent(p)
                .and_then(|l| self.parent(l))
                .filter(|&c| self.kind(c) == Some(SyntaxKind::CallExpr))
                .and_then(|c| w.ast.nodes(c).next())
                .is_some_and(|f| w.facts.items.contains_key(&f) && !w.facts.targs.contains_key(&f)),
            _ => false,
        }
    }

    /// Whether loop `l` holds a change of `var` `id` that narrowing does
    /// not ignore, anywhere in it.
    fn changed_in(&mut self, l: u32, id: usize) -> bool {
        let all = self.changes();
        let Some(c) = all.get(&id) else {
            return false;
        };
        let span = self.w.ast.span(l);
        let from = c.flow.partition_point(|c| c.point < span.start);
        c.flow
            .get(from..)
            .unwrap_or_default()
            .iter()
            .take_while(|c| c.point <= span.end)
            .any(|c| {
                let s = self.w.ast.span(c.node);
                span.start <= s.start && s.end <= span.end
            })
    }

    /// The local `e` names, through parentheses.
    fn names(&self, mut e: u32) -> Option<usize> {
        while self.kind(e) == Some(SyntaxKind::ParenExpr) {
            e = self.w.ast.nodes(e).next()?;
        }
        if self.kind(e) != Some(SyntaxKind::NameExpr) {
            return None;
        }
        self.w.res.locals.get(&e).copied()
    }

    /// The facts condition `c` gives about local `id` when it is `truth`;
    /// sets `taint` when one comes from a tainted operand.
    fn cond(&mut self, c: u32, truth: bool, id: usize, out: &mut Vec<Fact>, taint: &mut bool) {
        let w = self.w;
        let mut work = vec![(c, truth)];
        while let Some((c, truth)) = work.pop() {
            match self.kind(c) {
                Some(SyntaxKind::ParenExpr) => {
                    if let Some(i) = w.ast.nodes(c).next() {
                        work.push((i, truth));
                    }
                }
                Some(SyntaxKind::PrefixExpr) if self.op(c) == Some(Punct::Bang) => {
                    if let Some(i) = w.ast.nodes(c).next() {
                        work.push((i, !truth));
                    }
                }
                Some(SyntaxKind::BinExpr) => {
                    let kids: Vec<u32> = w.ast.nodes(c).collect();
                    let [l, r] = kids.as_slice() else { continue };
                    match self.op(c) {
                        Some(Punct::AndAnd) if truth => work.extend([(*l, true), (*r, true)]),
                        Some(Punct::OrOr) if !truth => work.extend([(*l, false), (*r, false)]),
                        Some(op @ (Punct::Lt | Punct::Le | Punct::Gt | Punct::Ge))
                        | Some(op @ (Punct::EqEq | Punct::NotEq)) => {
                            let (op, other) =
                                if self.names(*l) == Some(id) && self.names(*r) != Some(id) {
                                    (op, *r)
                                } else if self.names(*r) == Some(id) && self.names(*l) != Some(id) {
                                    (flip(op), *l)
                                } else {
                                    continue;
                                };
                            let op = if truth { op } else { negate(op) };
                            let (o, t) = self.ivt(other);
                            *taint |= t;
                            if let Some(o) = o
                                && !o.is_empty()
                            {
                                out.push(compare(op, o));
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    // ---- the value a site judges ----

    /// The tail of block `b`, when its last statement is an expression.
    fn tail(&self, b: u32) -> Option<u32> {
        let last = self.w.ast.nodes(b).last()?;
        if self.kind(last) != Some(SyntaxKind::ExprStmt) {
            return None;
        }
        self.w.ast.nodes(last).next()
    }

    /// The branches of an `if` or the arm bodies of a `match`.
    fn branches(&self, n: u32) -> Vec<u32> {
        let w = self.w;
        match self.kind(n) {
            Some(SyntaxKind::IfExpr) => w.ast.nodes(n).skip(1).collect(),
            Some(SyntaxKind::MatchExpr) => w
                .ast
                .nodes(n)
                .filter(|&a| self.kind(a) == Some(SyntaxKind::MatchArm))
                .filter_map(|a| w.ast.nodes(a).last())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The values node `n` passes on: itself, or through parentheses, a
    /// block's tail and each branch that is not `Never`.
    fn leaves(&self, n: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut work = vec![n];
        while let Some(n) = work.pop() {
            if self.is_never(n) {
                continue;
            }
            match self.kind(n) {
                Some(SyntaxKind::ParenExpr) => work.extend(self.w.ast.nodes(n).next()),
                Some(SyntaxKind::Block) => work.extend(self.tail(n)),
                Some(SyntaxKind::IfExpr | SyntaxKind::MatchExpr) => {
                    work.extend(self.branches(n));
                }
                _ => out.push(n),
            }
        }
        out
    }

    /// Whether `leaf` lies in each level of `chain`, outermost first; the
    /// first that fails, with its type.
    fn judge(&mut self, leaf: u32, chain: &[Ty]) -> Option<(Ty, Fail)> {
        let a = self.ty(leaf).cloned()?;
        if matches!(a, Ty::Never | Ty::Unknown) {
            return None;
        }
        // A generic call whose bound use a set-aside operator `impl`
        // excused returns its arguments' refinement (decision OP-R2c).
        if let (Some(met), Some(top)) = (self.excused(leaf), chain.first())
            && met.iter().all(|m| self.w.refinement_chain_has(m, top))
        {
            return None;
        }
        // A level whose bound has an error makes that error the root
        // cause of every value at the type, and of every value of such a
        // type, whose range is not known either (IV-19), or computed from
        // one (IV-19b), unless no fix to the bound helps (IV-19c).
        if chain.iter().any(|t| self.bad_level(t)) {
            return None;
        }
        if self.bad_chain(&a) || self.tainted(leaf) {
            return self.judge_wide(leaf, &a, chain);
        }
        // `a`'s own chain once, so the walk is linear in the two chains.
        let held = self.w.refinement_chain(&a);
        for level in chain {
            if a == *level || held.contains(level) {
                return None;
            }
            let fail = match self.level(level) {
                Level::Unknown => None,
                Level::Int(None) | Level::Unchecked => Some(Fail::NoRange),
                Level::Int(Some(range)) => {
                    let got = self.iv(leaf);
                    let root = self.w.root_range(level).unwrap_or(range);
                    (!got.is_some_and(|g| g.within(range))).then_some(Fail::Int {
                        range,
                        root,
                        got,
                    })
                }
                Level::Float {
                    low,
                    high,
                    high_inclusive,
                } => match self.float_literal(leaf, level) {
                    Some(v) => {
                        let fits = !v.is_nan()
                            && low.is_none_or(|l| v >= l)
                            && high.is_none_or(|h| if high_inclusive { v <= h } else { v < h });
                        (!fits).then_some(Fail::Literal { literal: true })
                    }
                    None => Some(Fail::Literal { literal: false }),
                },
                Level::Len(low, high) => match self.len_literal(leaf) {
                    Some(len) => {
                        let fits = low.is_none_or(|l| len >= l) && high.is_none_or(|h| len <= h);
                        (!fits).then_some(Fail::Literal { literal: true })
                    }
                    None => Some(Fail::Literal { literal: false }),
                },
                Level::Matching(check) => match self.str_literal(leaf) {
                    Some(text) if !check.length_fits(text.chars().count()) => {
                        Some(Fail::Literal { literal: true })
                    }
                    Some(text) => check
                        .patterns()
                        .iter()
                        .find(|p| !p.is_match(&text))
                        .map(|p| Fail::Pattern {
                            owner: self.pattern_owner(level, p.source()),
                            source: p.source().to_string(),
                        }),
                    None => Some(Fail::Literal { literal: false }),
                },
            };
            if let Some(f) = fail {
                return Some((level.clone(), f));
            }
        }
        None
    }

    /// The refinements an excused generic call's result is read at
    /// ([`Walk::excused_calls`]), when `leaf` is that call, through
    /// parentheses and the initializers of `let` bindings with no type.
    fn excused(&self, leaf: u32) -> Option<&[Ty]> {
        let w = self.w;
        let mut n = leaf;
        for _ in 0..=crate::types::MAX_DEPTH {
            match self.kind(n)? {
                SyntaxKind::ParenExpr => n = w.ast.nodes(n).next()?,
                SyntaxKind::CallExpr => {
                    return w
                        .excused_calls
                        .get(&w.ast.nodes(n).next()?)
                        .map(Vec::as_slice);
                }
                SyntaxKind::NameExpr => {
                    let bn = self.origins.binder(*w.res.locals.get(&n)?)?;
                    let p = self.parent(bn)?;
                    let typed = w
                        .ast
                        .nodes(p)
                        .any(|c| self.kind(c).is_some_and(SyntaxKind::is_type));
                    if self.kind(p) != Some(SyntaxKind::LetStmt)
                        || self.kind(bn) != Some(SyntaxKind::BindPat)
                        || typed
                    {
                        return None;
                    }
                    n = w.ast.nodes(p).last().filter(|&i| i != bn)?;
                }
                _ => return None,
            }
        }
        None
    }

    /// [`Prover::judge`] for a tainted `leaf` of type `a`: a failure only
    /// where its widened interval lies wholly outside an integer level, so
    /// that no fix to the bad bound brings it in (decision IV-19c).
    fn judge_wide(&mut self, leaf: u32, a: &Ty, chain: &[Ty]) -> Option<(Ty, Fail)> {
        let held = self.w.refinement_chain(a);
        for level in chain {
            if a == level || held.contains(level) {
                return None;
            }
            let Level::Int(Some(range)) = self.level(level) else {
                continue;
            };
            let got = self.wide_iv(leaf)?;
            if !got.is_empty() && (got.hi < range.lo || got.lo > range.hi) {
                let root = self.w.root_range(level).unwrap_or(range);
                let got = Some(got);
                return Some((level.clone(), Fail::Int { range, root, got }));
            }
        }
        None
    }

    /// A float literal, possibly negated and parenthesised, as a value of
    /// `level`'s root: a `Float32` reads its text rounded once to binary32
    /// (BK-89), as lowering rounds the level's bounds.
    fn float_literal(&self, n: u32, level: &Ty) -> Option<f64> {
        if matches!(self.w.env.root(level), Ty::Prim(Prim::Float32)) {
            return crate::lower::float32_literal(&self.w.ast, n);
        }
        self.float64_literal(n)
    }

    /// A float literal, possibly negated and parenthesised, read as a
    /// `Float`.
    fn float64_literal(&self, n: u32) -> Option<f64> {
        let w = self.w;
        match self.kind(n)? {
            SyntaxKind::ParenExpr => self.float64_literal(w.ast.nodes(n).next()?),
            SyntaxKind::PrefixExpr if self.op(n) == Some(Punct::Minus) => {
                Some(-self.float64_literal(w.ast.nodes(n).next()?)?)
            }
            SyntaxKind::Literal => {
                let t = w.ast.tokens(n).next()?;
                let tok = w.ast.token(t)?;
                if !matches!(tok.kind, TokenKind::Float | TokenKind::Int) {
                    return None;
                }
                crate::lower::literal_text(&w.ast, t)?.parse().ok()
            }
            _ => None,
        }
    }

    /// The level of `level`'s refinement chain whose own pattern is
    /// `source`; `level` when none is found.
    fn pattern_owner(&self, level: &Ty, source: &str) -> Ty {
        let env = self.w.env;
        let own = |t: &Ty| {
            let Ty::Named(Def::Pkg { module, name }, _) = t else {
                return false;
            };
            let Some((unit, decl)) = env.type_decl(*module, name) else {
                return false;
            };
            let Some(ast) = env.ast(unit) else {
                return false;
            };
            ast.node_of(decl, SyntaxKind::RefineDef)
                .filter(|&rd| crate::lower::is_matching(&ast, rd))
                .and_then(|rd| ast.node_of(rd, SyntaxKind::StringLit))
                .and_then(|lit| crate::lower::plain_string(&ast, lit))
                .is_some_and(|text| text == source)
        };
        self.w
            .refinement_chain(level)
            .into_iter()
            .find(own)
            .unwrap_or_else(|| level.clone())
    }

    /// The decoded text of a string literal without placeholders, possibly
    /// parenthesised (IV-10, design 278).
    fn str_literal(&self, n: u32) -> Option<String> {
        match self.kind(n)? {
            SyntaxKind::ParenExpr => self.str_literal(self.w.ast.nodes(n).next()?),
            _ => crate::lower::plain_string(&self.w.ast, n),
        }
    }

    /// The length of a string literal without placeholders, in scalars of
    /// its decoded text, or of a list literal (IV-10).
    fn len_literal(&self, n: u32) -> Option<i128> {
        let w = self.w;
        match self.kind(n)? {
            SyntaxKind::ParenExpr => self.len_literal(w.ast.nodes(n).next()?),
            SyntaxKind::ListExpr => i128::try_from(w.ast.nodes(n).count()).ok(),
            SyntaxKind::StringLit => {
                if w.ast.node_of(n, SyntaxKind::Interp).is_some() {
                    return None;
                }
                let mut len = 0usize;
                for t in w.ast.tokens(n) {
                    let tok = w.ast.token(t)?;
                    match tok.kind {
                        TokenKind::StrStart(_) | TokenKind::StrEnd => {}
                        TokenKind::StrPart => {
                            len += tok
                                .value
                                .as_deref()
                                .unwrap_or_else(|| w.ast.text(t))
                                .chars()
                                .count();
                        }
                        _ => return None,
                    }
                }
                i128::try_from(len).ok()
            }
            _ => None,
        }
    }

    // ---- the checks ----

    /// E0700 at each value that sites `sites` pass on and no rule proves:
    /// one per value, none where E0200, E0201 or E0197 already stands.
    pub(super) fn sites(&mut self, sites: &[(u32, Vec<Ty>)], out: &mut Vec<Diagnostic>) {
        // The spans of the diagnostics that explain a value inside them,
        // sorted by start; each E0700 pushed below joins them, since it
        // explains a value nested in its own.
        let mut causes: BTreeSet<(u32, u32)> = out
            .iter()
            .chain(self.w.out.iter())
            .filter(|d| {
                // A name or type error inside the value is its root cause.
                d.code == "contract-refinement-not-proved"
                    || agl_syntax::codes::NOT_VISIBLE.contains(&d.code)
                    || agl_syntax::codes::NAME_AND_TYPE.contains(&d.code)
            })
            .map(|d| (d.span.start, d.span.end))
            .collect();
        let mut seen: HashSet<u32> = HashSet::new();
        for (n, chain) in sites {
            for leaf in self.leaves(*n) {
                if !seen.insert(leaf) || self.covered(leaf, &causes) {
                    continue;
                }
                if let Some((level, fail)) = self.judge(leaf, chain) {
                    let d = self.e0700(*n, leaf, chain.first().unwrap_or(&level), &level, fail);
                    causes.insert((d.span.start, d.span.end));
                    out.push(d);
                }
            }
        }
    }

    /// Whether `leaf` already has a diagnostic that explains it: one of
    /// `causes` lies within it.
    fn covered(&self, leaf: u32, causes: &BTreeSet<(u32, u32)>) -> bool {
        let span = self.w.ast.span(leaf);
        self.w.inside_mismatch(leaf)
            || causes
                .range((span.start, 0)..=(span.end, u32::MAX))
                .any(|&(_, end)| end <= span.end)
    }

    /// E0700 at `leaf`, a value that site `site` passes on at type
    /// `expected` and that no rule proves lies in `level`, the level
    /// blamed. The message, the needed range and the `clamp` fix name the
    /// level; the `.of` fix names `expected`, offered only when its `.of`
    /// is built (decision IV-19e). An integer failure carries what was
    /// known, needed and why (design 633).
    fn e0700(&mut self, site: u32, leaf: u32, expected: &Ty, level: &Ty, fail: Fail) -> Diagnostic {
        let w = self.w;
        let name = w.name_of(level);
        let span = w.ast.span(leaf);
        let text = w
            .ast
            .src
            .get(span.start as usize..span.end as usize)
            .unwrap_or("x");
        let simple = matches!(
            self.kind(leaf),
            Some(
                SyntaxKind::NameExpr
                    | SyntaxKind::Literal
                    | SyntaxKind::CallExpr
                    | SyntaxKind::FieldExpr
                    | SyntaxKind::ParenExpr
            )
        );
        let operand = if simple {
            text.to_string()
        } else {
            format!("({text})")
        };
        let mut fixes = Vec::new();
        // The call names the type without its arguments, which a path
        // does not take: `Few.of(ys)`. A local that hides the path's
        // qualifier at the use would take the call (decision SG-11).
        let path = w.head_name(expected);
        let qualifier = path.split('.').next().unwrap_or("");
        let hidden = path.contains('.') && w.res.local_visible(qualifier, span.start);
        if !hidden && crate::lower::of_built(w.env, expected) {
            let of = w.name_of(expected);
            fixes.push(fix(
                format!("check it with `{path}.of`, which returns an `Option<{of}>`"),
                span,
                format!("{path}.of({text})"),
            ));
        }
        let mut why = None;
        let message = match fail {
            Fail::Int { range, root, got } => {
                if let Some(f) = self.declare_fix(leaf, expected) {
                    fixes.insert(0, f);
                }
                let into = match (range.lo > root.lo, range.hi < root.hi) {
                    (true, true) => Some(format!("clamp(low: {}, high: {})", range.lo, range.hi)),
                    (true, false) => Some(format!("max({})", range.lo)),
                    (false, true) => Some(format!("min({})", range.hi)),
                    (false, false) => None,
                };
                if let Some(into) = into {
                    fixes.push(fix(
                        format!("clamp it into `{name}`"),
                        span,
                        format!("{operand}.{into}"),
                    ));
                }
                let (message, iw) = self.why_refused(site, leaf, expected, range, root, got);
                why = Some(Box::new(iw));
                message
            }
            Fail::NoRange => {
                fixes.truncate(1);
                format!(
                    "`{name}` has a bound that is not a literal, or a form with no check, so nothing proves a value lies in it"
                )
            }
            Fail::Literal { literal: true } => format!("this literal does not fit `{name}`"),
            Fail::Literal { literal: false } => {
                format!("only a literal is proved to fit `{name}`, and this value is not one")
            }
            Fail::Pattern { owner, source } => format!(
                "this literal does not match `{}`'s pattern {source:?}",
                w.name_of(&owner)
            ),
        };
        let mut d = Diagnostic::error("contract-refinement-not-proved", span, message);
        d.fixes = fixes;
        d.interval = why;
        d
    }

    /// The fix that declares `var` `leaf` names at `expected` (design 612,
    /// VN-6), when the `var` is an `Int` declared with no type or with
    /// `Int`, and the type leaves no new error: every read but `leaf` is
    /// [`Prover::sealed`], and [`Prover::fits_all`] holds at `expected`'s
    /// range, memoized per `var` and type.
    fn declare_fix(&mut self, leaf: u32, expected: &Ty) -> Option<Fix> {
        let w = self.w;
        if self.kind(leaf) != Some(SyntaxKind::NameExpr) {
            return None;
        }
        let id = *w.res.locals.get(&leaf)?;
        let bn = self.origins.binder(id)?;
        if self.kind(bn) != Some(SyntaxKind::VarStmt)
            || w.bindings.get(&id).map(|t| w.tab.settle(t)) != Some(Ty::Prim(Prim::Int))
        {
            return None;
        }
        let r = self.type_range(expected)?;
        let typed = w
            .ast
            .tokens(bn)
            .any(|t| w.ast.token(t).map(|k| k.kind) == Some(TokenKind::Punct(Punct::Colon)));
        let mut kids = w.ast.nodes(bn);
        let written = if typed { kids.next() } else { None };
        let init = kids.next()?;
        let name = w.name_of(expected);
        let (span, replace) = match written {
            Some(t) => {
                let span = w.ast.span(t);
                let text = w.ast.src.get(span.start as usize..span.end as usize)?;
                if text != "Int" {
                    return None;
                }
                (span, name.clone())
            }
            None => {
                let at = w.ast.token_span(w.ast.lower(bn)?).end;
                (Span { start: at, end: at }, format!(": {name}"))
            }
        };
        let all = self.changes();
        let changes = all.get(&id);
        if changes.is_some_and(|c| c.flowing.iter().any(|&r| r != leaf)) {
            return None;
        }
        let key = (id, expected.clone());
        let fits = match self.declares.get(&key) {
            Some(&fits) => fits,
            None => {
                let fits = self.fits_all(id, r, init, changes);
                self.declares.insert(key, fits);
                fits
            }
        };
        let var = w.ast.text(w.ast.lower(bn)?);
        fits.then(|| fix(format!("declare `{var}` as `{name}`"), span, replace))
    }

    /// Whether `var` `id`, read at `r`, is only ever given values in `r`:
    /// its initializer `init` and each assignment's right side, with no
    /// other change.
    fn fits_all(&mut self, id: usize, r: Iv, init: u32, changes: Option<&VarChanges>) -> bool {
        let mut values = vec![init];
        for c in changes
            .into_iter()
            .flat_map(|c| c.flow.iter().chain(&c.closure))
        {
            match c.how {
                How::Assign(Some(rhs)) => values.push(rhs),
                How::Assign(None) | How::Pass => return false,
            }
        }
        self.assuming(id, r, |p| {
            values
                .iter()
                .all(|&v| matches!(p.ivt(v), (Some(v), false) if v.within(r)))
        })
    }

    /// `f` run with `var` `id` read at `v` and fresh memos, which are put
    /// back after: what it computes depends on the assumption.
    fn assuming<T>(&mut self, id: usize, v: Iv, f: impl FnOnce(&mut Self) -> T) -> T {
        let mut saved = Memos::default();
        self.swap_memos(&mut saved);
        let other = std::mem::take(&mut self.other);
        let raw = std::mem::take(&mut self.raw);
        let assume = self.assume.replace((id, v));
        let out = f(self);
        self.swap_memos(&mut saved);
        self.other = other;
        self.raw = raw;
        self.assume = assume;
        out
    }

    /// The operations of `ops` (each `+ - * /` and prefix `-`) and the
    /// `abs` calls at `abs_callees` whose result the interval rules prove
    /// lies in its type's root range, so they run no check (DOC-SPEC 4;
    /// design 437). The root range, never a refinement's: an operation
    /// that overflows traps, whatever type its value enters next. A site
    /// that is tainted, or whose result was not computed (an operand with
    /// no interval, a divisor that is zero alone), is not proved.
    pub(super) fn fits(&mut self, ops: &[u32], abs_callees: &[u32]) -> HashSet<u32> {
        let calls = abs_callees.iter().filter_map(|&c| {
            let call = self.parent(c)?;
            let first = self.w.ast.nodes(call).next();
            (self.kind(call) == Some(SyntaxKind::CallExpr) && first == Some(c)).then_some(call)
        });
        let sites: Vec<u32> = ops
            .iter()
            .copied()
            .chain(calls.collect::<Vec<_>>())
            .collect();
        let mut out = HashSet::new();
        for n in sites {
            let (_, taint) = self.ivt(n);
            let (Some(raw), Some(root)) = (self.raw.get(&n).copied(), self.node_root(n)) else {
                continue;
            };
            if !taint && raw.within(root) {
                out.insert(n);
            }
        }
        out
    }

    /// The interval of each node of `nodes` that has one and is not
    /// tainted: an integer divisor or shift count whose guard code
    /// generation drops where the interval excludes what it guards
    /// against (design 716).
    pub(super) fn known(&mut self, nodes: &[u32]) -> HashMap<u32, (i128, i128)> {
        let mut out = HashMap::new();
        for &n in nodes {
            // An empty interval is no fact: the guard stays.
            if let (Some(iv), false) = self.ivt(n)
                && !iv.is_empty()
            {
                out.insert(n, (iv.lo, iv.hi));
            }
        }
        out
    }

    /// The right operand of `/` or `%` node `n` when its left operand is
    /// an integer: the divisor both E0710 and the dropped guards are
    /// about (design 716).
    fn int_divisor(&self, n: u32) -> Option<u32> {
        let w = self.w;
        let kids: Vec<u32> = w.ast.nodes(n).collect();
        let [l, r] = kids.as_slice() else {
            return None;
        };
        self.ty(*l)
            .is_some_and(|t| matches!(w.env.root(t), Ty::Prim(p) if p.is_int()))
            .then_some(*r)
    }

    /// The right operand of each integer `/` and `%` of `ops`, then the
    /// count of each shift call whose callee is in `shift_callees`.
    pub(super) fn guarded(&mut self, ops: &[u32], shift_callees: &[u32]) -> Vec<u32> {
        let w = self.w;
        let mut out = Vec::new();
        for &c in shift_callees {
            let Some(call) = self.parent(c) else { continue };
            if self.kind(call) != Some(SyntaxKind::CallExpr) || w.ast.nodes(call).next() != Some(c)
            {
                continue;
            }
            out.extend(w.ast.first_arg(call));
        }
        out.extend(ops.iter().filter_map(|&n| self.int_divisor(n)));
        out
    }

    /// E0710 at each integer divisor whose interval holds zero and is not
    /// tainted.
    pub(super) fn divisors(&mut self, ops: &[u32], out: &mut Vec<Diagnostic>) {
        let w = self.w;
        for &n in ops {
            let Some(r) = self.int_divisor(n) else {
                continue;
            };
            let (Some(d), taint) = self.ivt(r) else {
                continue;
            };
            if taint || !d.holds(0) || self.nonzero(r) {
                continue;
            }
            let (message, why) = self.why_divisor(r, d);
            let mut e = Diagnostic::error("contract-divisor-zero", w.ast.span(r), message);
            e.interval = Some(Box::new(why));
            out.push(e);
        }
    }

    /// E0701 at each call of `sites` whose arguments make a `requires`
    /// clause of its callee false for every value they may hold: one per
    /// call, for its first such clause (decision RQ-4). A call with an
    /// argument typed `Unknown`, or with a diagnostic of the kinds
    /// [`Prover::sites`] defers to (or E0710) inside an argument, is not
    /// judged: that diagnostic is the root cause.
    ///
    /// Returns, for each judged call to a package function that proves a
    /// clause ([`decide`]), the call and one entry per `requires` clause
    /// of its callee in declaration order: whether the call proves it, so
    /// its run-time check is dropped (decisions RQ-6, RQ-7). Apart, the
    /// callee node and callee of each judged call, std ones included,
    /// that proves every clause, so it passes on no `Contract` for them
    /// (decision API-6).
    pub(super) fn requires(
        &mut self,
        sites: &[ReqSite],
        out: &mut Vec<Diagnostic>,
    ) -> (Vec<Mask>, Vec<(u32, Callee)>) {
        let causes = self.causes(out);
        let mut summaries: HashMap<(usize, u32, &str), Option<Summary>> = HashMap::new();
        let mut proofs = Vec::new();
        let mut all_proved = Vec::new();
        for site in sites {
            if self.skips(site, &causes) {
                continue;
            }
            let summary = summaries
                .entry(site.callee.key())
                .or_insert_with(|| match site.callee {
                    Callee::Fn(it) => self.w.summary(&it),
                    Callee::Std(name) => Some(std_summary(name)),
                    Callee::Record(..) => None,
                });
            let Some(summary) = summary else { continue };
            let Judged {
                proved,
                refuted,
                args,
                nodes,
            } = self.judge_clauses(site, summary);
            if let Some((text, read, _)) = refuted.and_then(|i| summary.clauses.get(i)) {
                let span = self.w.ast.span(site.call);
                let mut e = e0701(span, summary, text, read, &args);
                let read_args: Vec<(u32, Option<Iv>)> = read
                    .iter()
                    .filter_map(|&i| Some((nodes.get(i).copied()??, args.get(i).copied()?)))
                    .collect();
                e.interval = Some(Box::new(self.why_requires(
                    span,
                    &summary.name,
                    text,
                    &read_args,
                )));
                out.push(e);
            }
            if !proved.is_empty() && !proved.contains(&false) {
                all_proved.push((site.at, site.callee));
            }
            // A std call is never elided: the native checks its own
            // condition (decision RQ-8).
            if matches!(site.callee, Callee::Fn(_)) && proved.contains(&true) {
                proofs.push((site.call, proved.into_boxed_slice()));
            }
        }
        (proofs, all_proved)
    }

    /// The spans of the errors reported so far, `out`'s included, that are
    /// the root cause of what a clause makes of the value there.
    fn causes(&self, out: &[Diagnostic]) -> BTreeSet<(u32, u32)> {
        out.iter()
            .chain(self.w.out.iter())
            .filter(|d| {
                matches!(
                    d.code,
                    "contract-refinement-not-proved" | "contract-divisor-zero"
                ) || agl_syntax::codes::NOT_VISIBLE.contains(&d.code)
                    || agl_syntax::codes::NAME_AND_TYPE.contains(&d.code)
            })
            .map(|d| (d.span.start, d.span.end))
            .collect()
    }

    /// Whether an argument of `site` has an error of its own, so that the
    /// site is not judged.
    fn skips(&self, site: &ReqSite, causes: &BTreeSet<(u32, u32)>) -> bool {
        site.args
            .iter()
            .any(|&(_, a)| matches!(self.ty(a), Some(Ty::Unknown)) || self.covered(a, causes))
    }

    /// What `site` makes of each clause of `summary`.
    fn judge_clauses(&mut self, site: &ReqSite, summary: &Summary) -> Judged {
        let mut args: Vec<Option<Iv>> = Vec::with_capacity(summary.params.len());
        let mut tainted: Vec<bool> = Vec::with_capacity(summary.params.len());
        let mut nodes: Vec<Option<u32>> = Vec::with_capacity(summary.params.len());
        for (i, (name, _)) in summary.params.iter().enumerate() {
            let arg = site.args.iter().find(|(p, _)| p == name).map(|&(_, a)| a);
            let declared = summary.declared.get(i).and_then(|&(v, _)| v);
            let (v, t) = arg.map_or((declared, false), |a| self.ivt(a));
            args.push(v);
            tainted.push(t);
            nodes.push(arg);
        }
        let mut proved = Vec::with_capacity(summary.clauses.len());
        let mut refuted = None;
        for (i, (_, read, clause)) in summary.clauses.iter().enumerate() {
            // An empty interval is dead code: anything holds there
            // (decision RQ-5). A tainted one has its bound's error as
            // its root cause (decision IV-19b).
            let skip = read.iter().any(|&i| {
                tainted.get(i).copied().unwrap_or(false)
                    || args.get(i).copied().flatten().is_some_and(Iv::is_empty)
            });
            proved.push(!skip && decide(clause, &args) == Some(true));
            if !skip && refuted.is_none() && truth(clause, &args) == Truth::False {
                refuted = Some(i);
            }
        }
        Judged {
            proved,
            refuted,
            args,
            nodes,
        }
    }
}

/// The summary of std function `name` of `STD_REQUIRES`: DOC-SPEC 13
/// gives each `requires low <= high` over its labelled `low` and `high`,
/// after the receiver (decision RQ-8).
fn std_summary(name: &str) -> Summary {
    let int = Prim::Int.int_range().map(|(lo, hi)| Iv::new(lo, hi));
    Summary {
        name: name.to_string(),
        params: vec![
            ("self".to_string(), None),
            ("low".to_string(), int),
            ("high".to_string(), int),
        ],
        declared: Vec::new(),
        clauses: vec![(
            "requires low <= high".to_string(),
            vec![1, 2],
            Clause::Cmp(
                Punct::Le,
                Term::Param(1),
                Term::Param(2),
                int.unwrap_or(ALL),
            ),
        )],
    }
}

/// What clause `c` is, decided strictly, when parameter `i` holds the
/// values `args[i]` (decision RQ-6): `Some(b)` only when it is `b` at
/// every value and evaluates without a trap, each side of `&&` and `||`
/// included (no Kleene shortcut, since the left side runs first).
/// `Some(true)` implies [`truth`] is `True`, never the reverse.
fn decide(c: &Clause, args: &[Option<Iv>]) -> Option<bool> {
    match c {
        Clause::Bool(b) => Some(*b),
        Clause::Cmp(op, l, r, root) => {
            match cmp(*op, strict(l, args, *root)?, strict(r, args, *root)?) {
                Truth::True => Some(true),
                Truth::False => Some(false),
                Truth::Unknown => None,
            }
        }
        Clause::Not(x) => decide(x, args).map(|b| !b),
        Clause::And(x, y) => {
            let (x, y) = (decide(x, args)?, decide(y, args)?);
            Some(x && y)
        }
        Clause::Or(x, y) => {
            let (x, y) = (decide(x, args)?, decide(y, args)?);
            Some(x || y)
        }
        Clause::Unknown => None,
    }
}

/// The values term `t` takes when parameter `i` holds `args[i]`, when no
/// operation of it can trap: every result lies wholly inside the root
/// range `root` (no meet cuts it), and no divisor holds zero. `None`
/// otherwise, and for a parameter with no interval or an empty one.
fn strict(t: &Term, args: &[Option<Iv>], root: Iv) -> Option<Iv> {
    let v = match t {
        Term::Point(v) => Iv::point(*v),
        Term::Param(i) => args.get(*i).copied().flatten()?,
        Term::Neg(a) => strict(a, args, root)?.neg(),
        Term::Bin(op, a, b) => {
            let (a, b) = (strict(a, args, root)?, strict(b, args, root)?);
            match op {
                Punct::Plus => a.checked_corners(b, i128::checked_add)?,
                Punct::Minus => a.checked_corners(b, i128::checked_sub)?,
                Punct::Star => a.checked_corners(b, i128::checked_mul)?,
                Punct::Slash | Punct::Percent if b.holds(0) => return None,
                Punct::Slash => a.checked_corners(b, i128::checked_div)?,
                Punct::Percent => a.rem(b)?,
                _ => return None,
            }
        }
        Term::Abs(a) => strict(a, args, root)?.abs(),
        Term::Min(a, b) => strict(a, args, root)?.min(strict(b, args, root)?),
        Term::Max(a, b) => strict(a, args, root)?.max(strict(b, args, root)?),
        Term::Clamp(x, low, high) => {
            strict(low, args, root)?.max(strict(x, args, root)?.min(strict(high, args, root)?))
        }
    };
    (!v.is_empty() && v.within(root)).then_some(v)
}

/// E0701 at call `span`, which makes clause `text` of `summary`'s callee
/// false: it names each parameter the clause reads, `read`, with its
/// argument's interval.
fn e0701(
    span: Span,
    summary: &Summary,
    text: &str,
    read: &[usize],
    args: &[Option<Iv>],
) -> Diagnostic {
    let shown: Vec<String> = read
        .iter()
        .filter_map(|&i| {
            let (name, root) = summary.params.get(i)?;
            let v = args.get(i).copied().flatten()?;
            Some(format!("`{name}` is {}", show(v, root.unwrap_or(v))))
        })
        .collect();
    let text = clip(text, 80);
    let name = &summary.name;
    let message = if read.is_empty() {
        format!(
            "`{text}` of `{name}` reads no parameter and is false at every call, this one included; fix the clause, or remove the call"
        )
    } else if shown.is_empty() {
        format!(
            "this call makes `{text}` of `{name}` false; guard the call, or pass a value the clause allows"
        )
    } else {
        format!(
            "this call makes `{text}` of `{name}` false: {} here; guard the call, or pass a value the clause allows",
            shown.join(" and ")
        )
    };
    Diagnostic::error("contract-requires-violated", span, message)
}

/// `text` cut to at most `max` characters, an ellipsis marking the cut.
pub(super) fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// What clause `c` is when parameter `i` holds the values `args[i]`, by
/// Kleene logic: `Unknown && False` is false, since the clause is then
/// false or traps at every value.
fn truth(c: &Clause, args: &[Option<Iv>]) -> Truth {
    match c {
        Clause::Bool(true) => Truth::True,
        Clause::Bool(false) => Truth::False,
        Clause::Cmp(op, l, r, root) => match (eval(l, args, *root), eval(r, args, *root)) {
            (Some(a), Some(b)) => cmp(*op, a, b),
            _ => Truth::Unknown,
        },
        Clause::Not(x) => match truth(x, args) {
            Truth::True => Truth::False,
            Truth::False => Truth::True,
            Truth::Unknown => Truth::Unknown,
        },
        Clause::And(x, y) => match (truth(x, args), truth(y, args)) {
            (Truth::False, _) | (_, Truth::False) => Truth::False,
            (Truth::True, Truth::True) => Truth::True,
            _ => Truth::Unknown,
        },
        Clause::Or(x, y) => match (truth(x, args), truth(y, args)) {
            (Truth::True, _) | (_, Truth::True) => Truth::True,
            (Truth::False, Truth::False) => Truth::False,
            _ => Truth::Unknown,
        },
        Clause::Unknown => Truth::Unknown,
    }
}

/// `a op b` for every pair of values from `a` and `b`.
fn cmp(op: Punct, a: Iv, b: Iv) -> Truth {
    let same_point = a.lo == a.hi && b.lo == b.hi && a.lo == b.lo;
    let disjoint = a.hi < b.lo || b.hi < a.lo;
    let (never, always) = match op {
        Punct::Lt => (a.lo >= b.hi, a.hi < b.lo),
        Punct::Le => (a.lo > b.hi, a.hi <= b.lo),
        Punct::Gt => (a.hi <= b.lo, a.lo > b.hi),
        Punct::Ge => (a.hi < b.lo, a.lo >= b.hi),
        Punct::EqEq => (disjoint, same_point),
        Punct::NotEq => (same_point, disjoint),
        _ => return Truth::Unknown,
    };
    if never {
        Truth::False
    } else if always {
        Truth::True
    } else {
        Truth::Unknown
    }
}

/// The values term `t` takes when parameter `i` holds `args[i]`, each
/// operation's result met with its root integer range `root` (an
/// operation that overflows traps; arithmetic on a refined value
/// computes at the base). `None` when unknown: a parameter with no
/// interval, a divisor that holds zero, or a result that overflows at
/// every value (decision RQ-3). `/` and `%` of two points are exact.
///
/// It differs from [`Prover::chain`] and [`Prover::call`] on purpose:
/// they `fit` a result, keeping one wholly outside the root so E0700 is
/// not proved by an empty interval (IV-21), and take the dividend's
/// interval for a zero divisor; here an empty meet or a zero divisor is
/// unknown, so no clause is called false for a value that traps.
fn eval(t: &Term, args: &[Option<Iv>], root: Iv) -> Option<Iv> {
    let v = match t {
        Term::Point(v) => Iv::point(*v),
        Term::Param(i) => args.get(*i).copied().flatten()?,
        Term::Neg(a) => eval(a, args, root)?.neg(),
        Term::Bin(op, a, b) => {
            let (a, b) = (eval(a, args, root)?, eval(b, args, root)?);
            let points = a.lo == a.hi && b.lo == b.hi;
            match op {
                Punct::Plus => a.add(b),
                Punct::Minus => a.sub(b),
                Punct::Star => a.mul(b),
                Punct::Slash | Punct::Percent if b.holds(0) => return None,
                Punct::Slash if points => Iv::point(a.lo.checked_div(b.lo)?),
                Punct::Percent if points => Iv::point(a.lo.checked_rem(b.lo)?),
                Punct::Slash => a.div(b)?,
                Punct::Percent => a.rem(b)?,
                _ => return None,
            }
        }
        Term::Abs(a) => eval(a, args, root)?.abs(),
        Term::Min(a, b) => eval(a, args, root)?.min(eval(b, args, root)?),
        Term::Max(a, b) => eval(a, args, root)?.max(eval(b, args, root)?),
        // `max(low, min(x, high))`, as the native computes it.
        Term::Clamp(x, low, high) => {
            eval(low, args, root)?.max(eval(x, args, root)?.min(eval(high, args, root)?))
        }
    };
    let v = v.meet(root);
    (!v.is_empty()).then_some(v)
}

/// The root integer types one comparison's terms name, and its literals.
#[derive(Default)]
struct Roots {
    prim: Option<Prim>,
    mixed: bool,
    lits: Vec<i128>,
}

impl Roots {
    fn add(&mut self, p: Prim) {
        match self.prim {
            None => self.prim = Some(p),
            Some(q) if q != p => self.mixed = true,
            Some(_) => {}
        }
    }
}

/// What the clause reader knows of one parameter of the callee.
struct ParamInfo {
    name: String,
    /// Its root integer type, if any.
    prim: Option<Prim>,
    /// Its declared type's range.
    declared: Option<Iv>,
    /// Its declared type is the primitive itself, so `x.abs()` and the
    /// like cannot reach a member of its own: a refinement may declare
    /// one.
    bare: bool,
}

/// Reads the clauses of one callee, or of one function of this file, into
/// [`Clause`]s, from its own syntax, so a callee in another file reads the
/// same way.
struct Reader<'r, 'e, 'a> {
    w: &'r Walk<'e, 'a>,
    ast: Ast<'a>,
    params: Vec<ParamInfo>,
    /// For the `ensures` clauses of a function of this file, the entry of
    /// `params` that stands for what it returns.
    result: Option<usize>,
    depth: usize,
    /// The parameters the clause being read names.
    read: BTreeSet<usize>,
}

impl Reader<'_, '_, '_> {
    fn op(&self, n: u32) -> Option<Punct> {
        self.ast
            .tokens(n)
            .find_map(|t| match self.ast.token(t)?.kind {
                TokenKind::Punct(p) => Some(p),
                _ => None,
            })
    }

    /// The clause at `n`; past the nesting cap it is unknown (IV-12).
    fn clause(&mut self, n: u32) -> Clause {
        if self.depth > MAX_NEST {
            return Clause::Unknown;
        }
        self.depth += 1;
        let c = self.clause_at(n).unwrap_or(Clause::Unknown);
        self.depth -= 1;
        c
    }

    fn clause_at(&mut self, n: u32) -> Option<Clause> {
        let ast = self.ast;
        Some(match ast.kind(n)? {
            SyntaxKind::ParenExpr => self.clause(ast.nodes(n).next()?),
            SyntaxKind::Literal if ast.has_keyword(n, Keyword::True) => Clause::Bool(true),
            SyntaxKind::Literal if ast.has_keyword(n, Keyword::False) => Clause::Bool(false),
            SyntaxKind::PrefixExpr if self.op(n) == Some(Punct::Bang) => {
                Clause::Not(Box::new(self.clause(ast.nodes(n).next()?)))
            }
            SyntaxKind::BinExpr => {
                let kids: Vec<u32> = ast.nodes(n).collect();
                let [l, r] = kids.as_slice() else {
                    return None;
                };
                match self.op(n)? {
                    Punct::AndAnd => {
                        Clause::And(Box::new(self.clause(*l)), Box::new(self.clause(*r)))
                    }
                    Punct::OrOr => Clause::Or(Box::new(self.clause(*l)), Box::new(self.clause(*r))),
                    op @ (Punct::Lt
                    | Punct::Le
                    | Punct::Gt
                    | Punct::Ge
                    | Punct::EqEq
                    | Punct::NotEq) => self.compare(op, *l, *r)?,
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    /// `l op r`, when both sides are integer terms of one root type whose
    /// literals lie in its range (else the literal has its E0201), and
    /// neither side overflows at every value of the parameters' declared
    /// types nor divides by a divisor that may be zero there (the clause's
    /// own E0710; decision RQ-3).
    fn compare(&mut self, op: Punct, l: u32, r: u32) -> Option<Clause> {
        let mut roots = Roots::default();
        let a = self.term(l, &mut roots)?;
        let b = self.term(r, &mut roots)?;
        if roots.mixed {
            return None;
        }
        let (lo, hi) = roots.prim.unwrap_or(Prim::Int).int_range()?;
        let root = Iv::new(lo, hi);
        if roots.lits.iter().any(|&v| !root.holds(v)) {
            return None;
        }
        let declared: Vec<Option<Iv>> = self.params.iter().map(|p| p.declared).collect();
        eval(&a, &declared, root)?;
        eval(&b, &declared, root)?;
        Some(Clause::Cmp(op, a, b, root))
    }

    /// The integer term at `n`; past the nesting cap it is unknown.
    fn term(&mut self, n: u32, roots: &mut Roots) -> Option<Term> {
        if self.depth > MAX_NEST {
            return None;
        }
        self.depth += 1;
        let t = self.term_at(n, roots);
        self.depth -= 1;
        t
    }

    fn term_at(&mut self, n: u32, roots: &mut Roots) -> Option<Term> {
        let ast = self.ast;
        // A literal, negated or in parentheses, is one value.
        if let Some(v) = self.w.const_int(&ast, n) {
            roots.lits.push(v);
            return Some(Term::Point(v));
        }
        match ast.kind(n)? {
            SyntaxKind::ParenExpr => self.term(ast.nodes(n).next()?, roots),
            SyntaxKind::PrefixExpr if self.op(n) == Some(Punct::Minus) => {
                Some(Term::Neg(Box::new(self.term(ast.nodes(n).next()?, roots)?)))
            }
            SyntaxKind::BinExpr => {
                let op = self.op(n)?;
                if !matches!(
                    op,
                    Punct::Plus | Punct::Minus | Punct::Star | Punct::Slash | Punct::Percent
                ) {
                    return None;
                }
                let kids: Vec<u32> = ast.nodes(n).collect();
                let [l, r] = kids.as_slice() else {
                    return None;
                };
                let a = self.term(*l, roots)?;
                let b = self.term(*r, roots)?;
                Some(Term::Bin(op, Box::new(a), Box::new(b)))
            }
            SyntaxKind::NameExpr => {
                let name = if ast.has_keyword(n, Keyword::SelfValue) {
                    "self"
                } else {
                    ast.text(ast.lower(n)?)
                };
                let i = if self.result.is_some() && self.w.facts.clause_results.contains(&n) {
                    self.result?
                } else {
                    (self.params.iter().enumerate())
                        .position(|(i, p)| Some(i) != self.result && p.name == name)?
                };
                roots.add(self.params.get(i)?.prim?);
                self.read.insert(i);
                Some(Term::Param(i))
            }
            // `T.min_value` and `T.max_value` of an integer type (IV-18).
            SyntaxKind::FieldExpr => {
                let base = ast.nodes(n).next()?;
                if ast.kind(base) != Some(SyntaxKind::NameExpr) {
                    return None;
                }
                let prim = Prim::from_name(ast.text(ast.upper(base)?))?;
                let (lo, hi) = prim.int_range()?;
                let v = match ast.text(ast.lower(n)?) {
                    "min_value" => lo,
                    "max_value" => hi,
                    _ => return None,
                };
                roots.add(prim);
                Some(Term::Point(v))
            }
            SyntaxKind::CallExpr => self.method(n, roots),
            _ => None,
        }
    }

    /// `x.abs()`, `x.min(y)`, `x.max(y)` and `x.clamp(low: a, high: b)`
    /// on a receiver that cannot reach a member of its own: a literal, an
    /// arithmetic result (at the base type) or a parameter of a primitive
    /// integer type. A refinement may declare its own `abs`.
    fn method(&mut self, n: u32, roots: &mut Roots) -> Option<Term> {
        let ast = self.ast;
        let callee = ast.nodes(n).next()?;
        if ast.kind(callee) != Some(SyntaxKind::FieldExpr) {
            return None;
        }
        let member = ast.text(ast.lower(callee)?);
        let args: Vec<(Option<String>, u32)> = ast
            .node_of(n, SyntaxKind::ArgList)
            .map(|l| {
                ast.nodes(l)
                    .filter_map(|a| Some((super::arg_label(&ast, a), ast.nodes(a).last()?)))
                    .collect()
            })
            .unwrap_or_default();
        let labels: Vec<Option<&str>> = args.iter().map(|(l, _)| l.as_deref()).collect();
        let shape_ok = match member {
            "abs" => labels.is_empty(),
            "min" | "max" => labels == [None],
            "clamp" => labels == [Some("low"), Some("high")],
            _ => false,
        };
        if !shape_ok {
            return None;
        }
        let x = Box::new(self.term(ast.nodes(callee).next()?, roots)?);
        if let Term::Param(i) = *x
            && !self.params.get(i).is_some_and(|p| p.bare)
        {
            return None;
        }
        let mut terms = Vec::with_capacity(args.len());
        for &(_, a) in &args {
            terms.push(Box::new(self.term(a, roots)?));
        }
        let mut terms = terms.into_iter();
        Some(match member {
            "abs" => Term::Abs(x),
            "min" => Term::Min(x, terms.next()?),
            "max" => Term::Max(x, terms.next()?),
            _ => Term::Clamp(x, terms.next()?, terms.next()?),
        })
    }
}

/// Result `v` at a type whose range is `range` and whose root integer
/// type's is `root`: met with `range`, as an operation that overflows
/// traps, unless `v` lies wholly outside `root`, where it keeps its
/// interval over the mathematical integers so it is not proved by an
/// empty one (decision IV-21).
fn fit(v: Iv, range: Iv, root: Option<Iv>) -> Iv {
    match root {
        Some(r) if !v.is_empty() && (v.hi < r.lo || v.lo > r.hi) => v,
        _ => v.meet(range),
    }
}

fn other_level(r: agl_ir::Refine) -> Level {
    match r {
        agl_ir::Refine::Int { .. } => Level::Unknown,
        agl_ir::Refine::Float {
            low,
            high,
            high_inclusive,
        } => Level::Float {
            low,
            high,
            high_inclusive,
        },
        agl_ir::Refine::Len { low, high } => Level::Len(low, high),
        r @ agl_ir::Refine::Matching { .. } => Level::Matching(r),
    }
}

fn fix(title: String, span: Span, replace: String) -> Fix {
    Fix {
        title,
        applicability: Applicability::Review,
        edits: vec![Edit { span, replace }],
    }
}

/// `lo..=hi`, leaving out a bound that is the root type's.
fn show(v: Iv, root: Iv) -> String {
    if v.lo == v.hi {
        return v.lo.to_string();
    }
    match (v.lo > root.lo, v.hi < root.hi) {
        (true, true) => format!("{}..={}", v.lo, v.hi),
        (true, false) => format!("{}..", v.lo),
        (false, true) => format!("..={}", v.hi),
        (false, false) => "any value".to_string(),
    }
}

/// `a op b` read as `b op' a`.
fn flip(op: Punct) -> Punct {
    match op {
        Punct::Lt => Punct::Gt,
        Punct::Le => Punct::Ge,
        Punct::Gt => Punct::Lt,
        Punct::Ge => Punct::Le,
        other => other,
    }
}

/// The comparison that holds when `op` is false.
fn negate(op: Punct) -> Punct {
    match op {
        Punct::Lt => Punct::Ge,
        Punct::Le => Punct::Gt,
        Punct::Gt => Punct::Le,
        Punct::Ge => Punct::Lt,
        Punct::EqEq => Punct::NotEq,
        Punct::NotEq => Punct::EqEq,
        other => other,
    }
}

/// What `name op o` says about the name.
fn compare(op: Punct, o: Iv) -> Fact {
    match op {
        Punct::Lt => Fact::In(Iv::new(i128::MIN, o.hi.saturating_sub(1))),
        Punct::Le => Fact::In(Iv::new(i128::MIN, o.hi)),
        Punct::Gt => Fact::In(Iv::new(o.lo.saturating_add(1), i128::MAX)),
        Punct::Ge => Fact::In(Iv::new(o.lo, i128::MAX)),
        Punct::EqEq => Fact::In(o),
        // `!=` removes a value only when the other side is that one value.
        _ if o.lo == o.hi => Fact::Not(o.lo),
        _ => Fact::In(Iv::new(i128::MIN, i128::MAX)),
    }
}

/// `base` with every fact applied: the ranges first, then each excluded
/// value that sits at an end.
fn apply(base: Iv, facts: &[Fact]) -> Iv {
    let mut v = base;
    for f in facts {
        if let Fact::In(r) = f {
            v = v.meet(*r);
        }
    }
    for _ in 0..2 {
        for f in facts {
            if let Fact::Not(x) = f {
                if v.lo == *x {
                    v.lo = x.saturating_add(1);
                } else if v.hi == *x {
                    v.hi = x.saturating_sub(1);
                }
            }
        }
    }
    v
}

impl Walk<'_, '_> {
    /// Records callee `n`, package function `it`, when it has a `requires`
    /// clause, so its call is judged for E0701 (design 286); `receiver`
    /// when the call passes `self`. A method an `impl` line relies on has
    /// its E0230 for any clause (IM-10).
    pub(super) fn note_requires(&mut self, n: u32, it: &Item, receiver: bool) {
        if it.kind != ItemKind::Fn || !self.is_callee(n) {
            return;
        }
        let Some(ast) = self.env.ast(it.unit) else {
            return;
        };
        if !self.env.relied.lines(it.unit, it.node).is_empty() {
            return;
        }
        let has = ast.nodes(it.node).any(|c| {
            ast.kind(c) == Some(SyntaxKind::Clause) && ast.has_keyword(c, Keyword::Requires)
        });
        if has {
            self.req_callees.insert(n, (Callee::Fn(*it), receiver));
        }
    }

    /// Function `it`'s `requires` clauses, read from its own syntax.
    fn summary(&self, it: &Item) -> Option<Summary> {
        let ast = self.env.ast(it.unit)?;
        let sig = self.env.item_sig(it);
        let own = sig.receiver.iter().map(|(_, t)| ("self".to_string(), t));
        let params = own
            .chain(sig.params.iter().map(|p| (p.name.clone(), &p.ty)))
            .collect();
        let requires: Vec<u32> = (ast.nodes(it.node))
            .filter(|&c| {
                ast.kind(c) == Some(SyntaxKind::Clause) && ast.has_keyword(c, Keyword::Requires)
            })
            .collect();
        let name = ast.text(ast.lower(it.node)?).to_string();
        Some(self.read_clauses(ast, name, params, None, &requires))
    }

    /// The interval of a value of type `t`, when it is an integer type.
    fn declared_range(&self, t: &Ty) -> Option<Iv> {
        self.refined_range(t, 0)
            .map(|(lo, hi)| Iv::new(lo, hi))
            .or_else(|| self.root_range(t))
    }

    /// The clauses `clauses` of `name`, in the file of `ast`, over its
    /// parameters `params`. With `result`, the type a function of this file
    /// returns, they are its `ensures` clauses, and the last parameter of
    /// the summary is what it returned.
    fn read_clauses(
        &self,
        ast: Ast<'_>,
        name: String,
        params: Vec<(String, &Ty)>,
        result: Option<&Ty>,
        clauses: &[u32],
    ) -> Summary {
        let returned = result.map(|_| params.len());
        let params = (params.into_iter())
            .chain(result.map(|t| ("result".to_string(), t)))
            .map(|(name, t)| {
                let prim = match self.env.root(t) {
                    Ty::Prim(p) if p.is_int() => Some(p),
                    _ => None,
                };
                ParamInfo {
                    name,
                    prim,
                    declared: self.declared_range(t),
                    bare: matches!(t, Ty::Prim(p) if p.is_int()),
                }
            })
            .collect();
        let mut r = Reader {
            w: self,
            ast,
            params,
            result: returned,
            depth: 0,
            read: BTreeSet::new(),
        };
        let mut read_as = Vec::new();
        for &c in clauses {
            let Some(e) = ast.nodes(c).next() else {
                continue;
            };
            r.read.clear();
            let clause = r.clause(e);
            let read = r.read.iter().copied().collect();
            read_as.push((ast.one_line(ast.span(c)), read, clause));
        }
        let params = r
            .params
            .into_iter()
            .map(|p| {
                let root = p
                    .prim
                    .and_then(Prim::int_range)
                    .map(|(lo, hi)| Iv::new(lo, hi));
                (p.name, root)
            })
            .collect();
        Summary {
            name,
            params,
            declared: Vec::new(),
            clauses: read_as,
        }
    }

    /// The values of an integer refinement: its declared range within its
    /// base's (spec section 12), a std refinement's included. A base with
    /// no known range stands in as its root's: each level is judged on
    /// its own (decision IV-19). `None` for any other type, or a bound of
    /// this level that is not an integer literal.
    pub(super) fn refined_range(&self, t: &Ty, depth: usize) -> Option<(i128, i128)> {
        if depth > 8 {
            return None;
        }
        let full = (i128::from(i64::MIN), i128::from(i64::MAX));
        let (module, name) = match t {
            Ty::Named(Def::Prelude("Natural"), _) => return Some((0, full.1)),
            Ty::Named(Def::Prelude("Positive"), _) => return Some((1, full.1)),
            Ty::Named(Def::Prelude("Byte"), _) => return Some((0, 255)),
            Ty::Named(Def::Pkg { module, name }, _) => (*module, name),
            Ty::Named(Def::Std(m, n), _) => {
                let base = self.base_range(t, depth)?;
                return match self.env.std.refinement_check(m, n)? {
                    agl_ir::Refine::Int { low, high } => Some((
                        low.unwrap_or(base.0).max(base.0),
                        high.unwrap_or(base.1).min(base.1),
                    )),
                    _ => None,
                };
            }
            Ty::Prim(p) => return p.int_range(),
            _ => return None,
        };
        let (base_lo, base_hi) = self.base_range(t, depth)?;
        let (unit, decl) = self.env.type_decl(module, name)?;
        let ast = self.env.ast(unit)?;
        let rd = ast.node_of(decl, SyntaxKind::RefineDef)?;
        if !ast.has_keyword(rd, Keyword::In) {
            return None;
        }
        let range = ast.node_of(rd, SyntaxKind::Range)?;
        let (low, high, inclusive) = crate::lower::range_ends(&ast, range);
        let want = crate::lower::bound_root(&self.env.root(t), false)?;
        let bound = |n: u32| crate::lower::bound_int(self.env, unit, n, want);
        let lo = match low {
            Some(n) => bound(n)?,
            None => base_lo,
        };
        let hi = match high {
            Some(n) if inclusive => bound(n)?,
            Some(n) => bound(n)?.checked_sub(1)?,
            None => base_hi,
        };
        Some((lo.max(base_lo), hi.min(base_hi)))
    }

    /// The range of refinement `t`, whose bound has an error, widened to
    /// hold every value any fix to the bound could give it (decision
    /// IV-19c): an end that does not evaluate is its base's. When each
    /// evaluates, the error is elsewhere (an end outside the base, an
    /// empty range), and the range is its base's.
    pub(super) fn widened_range(&self, t: &Ty) -> Option<Iv> {
        let (base_lo, base_hi) = self.base_range(t, 0)?;
        let base = Iv::new(base_lo, base_hi);
        let Ty::Named(Def::Pkg { module, name }, _) = t else {
            return Some(base);
        };
        let ends = self.env.type_decl(*module, name).and_then(|(unit, decl)| {
            let ast = self.env.ast(unit)?;
            let rd = ast.node_of(decl, SyntaxKind::RefineDef)?;
            let range = ast.node_of(rd, SyntaxKind::Range)?;
            let (low, high, inclusive) = crate::lower::range_ends(&ast, range);
            // `None` for an end that is written but does not evaluate.
            let want = crate::lower::bound_root(&self.env.root(t), false)?;
            let bound = |n: u32| crate::lower::bound_int(self.env, unit, n, want);
            let lo = low.map_or(Some(base_lo), bound);
            let hi = high.map_or(Some(base_hi), |n| {
                let v = bound(n)?;
                if inclusive { Some(v) } else { v.checked_sub(1) }
            });
            Some((lo, hi))
        });
        let wide = match ends {
            Some((lo, hi)) if lo.is_none() || hi.is_none() => Iv::new(
                lo.unwrap_or(base_lo).max(base_lo),
                hi.unwrap_or(base_hi).min(base_hi),
            ),
            _ => base,
        };
        Some(if wide.is_empty() { base } else { wide })
    }

    /// The range of refinement `t`'s base: its own when known, else its
    /// root's.
    fn base_range(&self, t: &Ty, depth: usize) -> Option<(i128, i128)> {
        match self.env.refinement_base(t)? {
            Ty::Prim(p) => p.int_range(),
            b => self
                .refined_range(&b, depth + 1)
                .or_else(|| self.root_range(&b).map(|r| (r.lo, r.hi))),
        }
    }

    /// The range of `t`'s root integer type; `None` when that is no
    /// integer type.
    pub(super) fn root_range(&self, t: &Ty) -> Option<Iv> {
        match self.env.root(t) {
            Ty::Prim(p) => p.int_range().map(|(lo, hi)| Iv::new(lo, hi)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Clause, Iv, Punct, Term, Truth, cmp, decide, eval, fit, strict, truth};

    #[test]
    fn fit_keeps_only_a_value_wholly_outside_the_root() {
        let int8 = Some(iv(-128, 127));
        assert_eq!(fit(iv(200, 200), iv(0, 10), int8), iv(200, 200));
        assert_eq!(fit(iv(100, 200), iv(0, 10), int8), iv(100, 10));
        assert_eq!(fit(iv(-50, 50), iv(0, 10), int8), iv(0, 10));
        assert_eq!(fit(iv(1, 0), iv(0, 10), int8), iv(1, 0));
        assert_eq!(fit(iv(200, 200), iv(0, 10), None), iv(200, 10));
    }

    fn iv(lo: i128, hi: i128) -> Iv {
        Iv::new(lo, hi)
    }

    #[test]
    fn arithmetic_takes_the_corners() {
        assert_eq!(iv(1, 3).add(iv(-2, 5)), iv(-1, 8));
        assert_eq!(iv(1, 3).sub(iv(-2, 5)), iv(-4, 5));
        assert_eq!(iv(-2, 3).mul(iv(-4, 5)), iv(-12, 15));
        assert_eq!(iv(-2, 3).neg(), iv(-3, 2));
    }

    #[test]
    fn arithmetic_saturates() {
        let all = iv(i128::MIN, i128::MAX);
        assert_eq!(all.add(all), all);
        assert_eq!(all.mul(all), all);
        assert_eq!(iv(i128::MIN, 0).neg(), iv(0, i128::MAX));
        assert_eq!(iv(i128::MIN, -1).abs(), iv(1, i128::MAX));
    }

    #[test]
    fn abs_of_each_sign() {
        assert_eq!(iv(2, 5).abs(), iv(2, 5));
        assert_eq!(iv(-5, -2).abs(), iv(2, 5));
        assert_eq!(iv(-7, 3).abs(), iv(0, 7));
    }

    #[test]
    fn division_leaves_zero_out() {
        assert_eq!(iv(10, 20).div(iv(0, 0)), None);
        assert_eq!(iv(10, 20).div(iv(0, 5)), Some(iv(2, 20)));
        assert_eq!(iv(10, 20).div(iv(-2, 2)), Some(iv(-20, 20)));
        assert_eq!(iv(i128::MIN, 0).div(iv(-1, -1)), Some(iv(0, i128::MAX)));
    }

    #[test]
    fn remainder_follows_the_dividend() {
        assert_eq!(iv(0, 1000).rem(iv(1, 10)), Some(iv(0, 9)));
        assert_eq!(iv(-1000, 0).rem(iv(1, 10)), Some(iv(-9, 0)));
        assert_eq!(iv(-5, 5).rem(iv(-10, 3)), Some(iv(-9, 9)));
        assert_eq!(iv(0, 5).rem(iv(0, 0)), None);
    }

    #[test]
    fn min_max_and_empty() {
        assert_eq!(iv(1, 9).min(iv(3, 5)), iv(1, 5));
        assert_eq!(iv(1, 9).max(iv(3, 5)), iv(3, 9));
        assert!(iv(1, 0).within(iv(5, 6)));
        assert!(iv(1, 0).add(iv(0, 3)).is_empty());
    }

    const INT8: Iv = Iv { lo: -128, hi: 127 };

    fn param(i: usize) -> Box<Term> {
        Box::new(Term::Param(i))
    }

    fn point(v: i128) -> Box<Term> {
        Box::new(Term::Point(v))
    }

    #[test]
    fn comparisons_are_false_only_for_every_pair() {
        assert_eq!(cmp(Punct::Lt, iv(5, 9), iv(0, 5)), Truth::False);
        assert_eq!(cmp(Punct::Lt, iv(5, 9), iv(0, 6)), Truth::Unknown);
        assert_eq!(cmp(Punct::Lt, iv(0, 4), iv(5, 9)), Truth::True);
        assert_eq!(cmp(Punct::Ge, iv(0, 4), iv(5, 9)), Truth::False);
        assert_eq!(cmp(Punct::EqEq, iv(0, 4), iv(5, 9)), Truth::False);
        assert_eq!(cmp(Punct::EqEq, iv(0, 5), iv(5, 9)), Truth::Unknown);
        assert_eq!(cmp(Punct::NotEq, iv(5, 5), iv(5, 5)), Truth::False);
        assert_eq!(cmp(Punct::NotEq, iv(4, 5), iv(5, 5)), Truth::Unknown);
    }

    #[test]
    fn terms_meet_the_root_and_are_unknown_when_empty() {
        let args = [Some(iv(100, 100)), Some(iv(0, 0)), Some(iv(1, 0))];
        // `n * 2` at `Int8` overflows at the only value: unknown (RQ-3).
        let twice = Term::Bin(Punct::Star, param(0), point(2));
        assert_eq!(eval(&twice, &args, INT8), None);
        // A divisor that holds zero.
        let quotient = Term::Bin(Punct::Slash, point(10), param(1));
        assert_eq!(eval(&quotient, &args, INT8), None);
        // `%` and `/` of two points are exact.
        let rem = Term::Bin(Punct::Percent, point(3), point(2));
        assert_eq!(eval(&rem, &args, INT8), Some(iv(1, 1)));
        let div = Term::Bin(Punct::Slash, point(-7), point(2));
        assert_eq!(eval(&div, &args, INT8), Some(iv(-3, -3)));
        // A parameter with an empty interval has no value.
        assert_eq!(eval(&Term::Param(2), &args, INT8), None);
    }

    #[test]
    fn a_proof_holds_only_where_nothing_can_trap() {
        let ge = |t: Term| Clause::Cmp(Punct::Ge, t, Term::Point(0), INT8);
        let some = [Some(iv(0, 127))];
        // `n * 2 >= 0` reads true for `0..=127`, met with `Int8`, yet
        // overflows: not proved (RQ-6).
        let twice = || Term::Bin(Punct::Star, param(0), point(2));
        assert_eq!(truth(&ge(twice()), &some), Truth::True);
        assert_eq!(decide(&ge(twice()), &some), None);
        // Kleene `Unknown || True` is true; the left side runs first.
        let either = Clause::Or(Box::new(ge(twice())), Box::new(ge(Term::Param(0))));
        assert_eq!(truth(&either, &some), Truth::True);
        assert_eq!(decide(&either, &some), None);
        // `abs` and `-` of a range holding `Int8.min_value`, and its
        // quotient by `-1`.
        let all = [Some(INT8)];
        assert_eq!(strict(&Term::Abs(param(0)), &all, INT8), None);
        assert_eq!(strict(&Term::Neg(param(0)), &all, INT8), None);
        let by_minus_one = Term::Bin(Punct::Slash, param(0), point(-1));
        assert_eq!(strict(&by_minus_one, &all, INT8), None);
        // Inside the root, the same terms are proved.
        let small = [Some(iv(0, 63))];
        assert_eq!(decide(&ge(twice()), &small), Some(true));
        assert_eq!(
            decide(&ge(Term::Abs(param(0))), &[Some(iv(-127, 5))]),
            Some(true)
        );
        // A divisor that holds zero, and a parameter with no interval.
        let quotient = Term::Bin(Punct::Slash, point(10), param(0));
        assert_eq!(strict(&quotient, &[Some(iv(0, 1))], INT8), None);
        assert_eq!(decide(&ge(Term::Param(0)), &[None]), None);
    }

    /// The E0701 count of a package whose `f` has clause `clause` and is
    /// called as `f(-1)`.
    fn e0701s(clause: &str) -> usize {
        let src = format!(
            "module app\n\nfn f(n: Int) -> Int\n  requires {clause}\n{{ n }}\n\nfn g() -> Int {{\n  f(-1)\n}}\n"
        );
        let report = crate::check_package(crate::PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.into_bytes())],
        });
        assert!(report.internal.is_empty(), "{:?}", report.internal);
        // A long line is E0010's, a formatting matter.
        let ds: Vec<_> = report
            .files
            .iter()
            .flat_map(|f| &f.diagnostics)
            .filter(|d| !agl_syntax::codes::is_format(d.code))
            .collect();
        assert!(
            ds.iter().all(|d| d.code == "contract-requires-violated"),
            "{ds:?}"
        );
        ds.len()
    }

    #[test]
    fn a_long_clause_is_clipped_with_an_ellipsis() {
        assert_eq!(super::clip("requires n > 0", 80), "requires n > 0");
        let long = format!("requires {}", "n > 0 && ".repeat(20));
        let cut = super::clip(&long, 80);
        assert_eq!(cut.chars().count(), 80);
        assert!(cut.ends_with('…'), "{cut}");
    }

    #[test]
    fn clauses_past_the_nesting_cap_are_unknown() {
        let deep = super::MAX_NEST + 10;
        // A term nested past the cap: `0 + 0 + … + n`, left-deep.
        let term = format!("{}n > 0", "0 + ".repeat(deep));
        assert_eq!(e0701s(&term), 0);
        assert_eq!(e0701s("0 + 0 + n > 0"), 1);
        // A clause nested past the cap: `n > 0 && true && …`.
        let clause = format!("n > 0{}", " && true".repeat(deep));
        assert_eq!(e0701s(&clause), 0);
        assert_eq!(e0701s("n > 0 && true && true"), 1);
    }

    #[test]
    fn clauses_combine_by_kleene_logic() {
        let args = [Some(iv(-5, 5))];
        let unknown = || Box::new(Clause::Cmp(Punct::Gt, Term::Param(0), Term::Point(0), INT8));
        let false_ = || Box::new(Clause::Bool(false));
        assert_eq!(
            truth(&Clause::And(unknown(), false_()), &args),
            Truth::False
        );
        assert_eq!(
            truth(&Clause::Or(unknown(), false_()), &args),
            Truth::Unknown
        );
        assert_eq!(truth(&Clause::Or(false_(), false_()), &args), Truth::False);
        assert_eq!(truth(&Clause::Not(false_()), &args), Truth::True);
        assert_eq!(truth(&Clause::Not(unknown()), &args), Truth::Unknown);
    }

    /// Term `k` of the grid, over parameters 0 and 1.
    fn grid_term(k: usize) -> Term {
        let ops = [
            Punct::Plus,
            Punct::Minus,
            Punct::Star,
            Punct::Slash,
            Punct::Percent,
        ];
        match k {
            0 => Term::Param(0),
            1 => Term::Param(1),
            2 => Term::Point(0),
            3 => Term::Point(2),
            4 => Term::Point(-1),
            5..=9 => Term::Bin(ops[k - 5], param(0), param(1)),
            10..=14 => Term::Bin(ops[k - 10], param(0), point(-1)),
            15..=19 => Term::Bin(ops[k - 15], param(0), point(2)),
            20 => Term::Abs(param(0)),
            21 => Term::Neg(param(0)),
            22 => Term::Abs(Box::new(Term::Bin(Punct::Minus, param(0), param(1)))),
            23 => Term::Min(param(0), param(1)),
            24 => Term::Max(param(0), param(1)),
            _ => Term::Clamp(param(0), point(-1), point(2)),
        }
    }
    const TERMS: usize = 26;
    const CMPS: [Punct; 6] = [
        Punct::Lt,
        Punct::Le,
        Punct::Gt,
        Punct::Ge,
        Punct::EqEq,
        Punct::NotEq,
    ];

    /// The argument intervals of the grid at root `r`: its corners and
    /// small ranges about zero, and no interval.
    fn grid_values(r: Iv) -> Vec<Option<Iv>> {
        let mut vs: Vec<Option<Iv>> = [
            iv(r.lo, r.lo),
            iv(r.hi, r.hi),
            iv(-1, -1),
            iv(0, 0),
            iv(1, 1),
            r,
            iv(r.lo, -1),
            iv(0, r.hi),
            iv(-5, 5),
            iv(1, 10),
            iv(r.hi - 27, r.hi),
            iv(r.lo, r.lo + 28),
        ]
        .into_iter()
        .map(Some)
        .collect();
        vs.push(None);
        vs
    }

    /// Checks `decide(c) == Some(b)` implies `truth(c)` is `b` at every
    /// pair of grid arguments; the count of pairs decided.
    fn agrees(c: &Clause, values: &[Option<Iv>], what: &str) -> usize {
        let mut decided = 0;
        for &a in values {
            for &b in values {
                let args = [a, b];
                let Some(d) = decide(c, &args) else { continue };
                let want = if d { Truth::True } else { Truth::False };
                assert_eq!(truth(c, &args), want, "{what} at {args:?}");
                decided += 1;
            }
        }
        decided
    }

    #[test]
    fn a_decided_clause_has_the_judges_truth() {
        let int64 = iv(i128::from(i64::MIN), i128::from(i64::MAX));
        let mut decided = 0;
        for root in [INT8, int64] {
            let values = grid_values(root);
            let cmp = |op: Punct, l: usize, r: Term| Clause::Cmp(op, grid_term(l), r, root);
            for op in CMPS {
                for l in 0..TERMS {
                    for r in 0..TERMS {
                        let c = Clause::Cmp(op, grid_term(l), grid_term(r), root);
                        decided += agrees(&c, &values, &format!("{op:?} {l} {r}"));
                    }
                }
            }
            // Each term against zero and against parameter 1, then those
            // under `!`, `&&` and `||`.
            let base = |i: usize| {
                if i < TERMS {
                    cmp(Punct::Ge, i, Term::Point(0))
                } else {
                    cmp(Punct::Lt, i - TERMS, Term::Param(1))
                }
            };
            for i in 0..2 * TERMS {
                let not = Clause::Not(Box::new(base(i)));
                decided += agrees(&not, &values, &format!("!{i}"));
                for j in 0..2 * TERMS {
                    let and = Clause::And(Box::new(base(i)), Box::new(base(j)));
                    decided += agrees(&and, &values, &format!("{i} && {j}"));
                    let or = Clause::Or(Box::new(base(i)), Box::new(base(j)));
                    decided += agrees(&or, &values, &format!("{i} || {j}"));
                }
            }
        }
        assert!(decided > 0, "the grid decides some clause");
    }
}
