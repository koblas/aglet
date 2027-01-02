//! Match exhaustiveness and reachability (spec section 7): E0107 and
//! E0108. Design note 025.
//!
//! The arms are read into a small pattern space and checked for
//! usefulness (Maranget's algorithm). A column's constructors come from
//! its type, or, when the type is not known, from the constructors its
//! patterns name, as refutability does (design 009). What cannot be
//! enumerated soundly (an integer column of unknown width, a refinement, a
//! constructor that does not resolve) marks the match unknown: it gets no
//! E0107, and an arm is still judged unreachable only by what is known.

mod leftover;

use super::Walk;
use crate::std_lib::PRELUDE_CTORS;
use crate::types::env::{Ctor, prelude_ctor};
use crate::types::ty::{Def, MAX_DEPTH, ParamId, Ty, subst};
use crate::types::{Prim, StdShape};
use agl_syntax::diag::{Edit, Related};
use agl_syntax::{Applicability, Diagnostic, Keyword, Punct, Span, SyntaxKind, TokenKind};
use std::rc::Rc;

pub(super) use leftover::{Leftover, SHOWN};

/// How many steps one match may take before the check gives up, silently.
const BUDGET: usize = 50_000;

/// How deep the algorithm may recurse: one level per column it walks,
/// so a very wide tuple gives up rather than overflow the stack.
const DEPTH: usize = 256;

/// How many uncovered cases E0107's fix adds an arm for.
const WITNESSES: usize = 32;

/// A constructor of the pattern space.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Key {
    /// A variant, record or newtype: its owner type's definition and name.
    Variant(Def, Rc<str>),
    Tuple(usize),
    Bool(bool),
    /// A string literal, by its source text: an infinite type.
    Str(Rc<str>),
    /// One member of an error type, as `e is T` matches it.
    Member(Ty),
    /// An inclusive interval of an integer type, or of `Char` by the
    /// [`rank`] of its values.
    Range(Of, i128, i128),
}

/// What the values of an interval are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    Int,
    Char,
}

/// The surrogates: code points no character has.
const SURROGATES: std::ops::Range<u32> = 0xD800..0xE000;

/// The place of `c` among the characters, which have no gap for the
/// surrogates: a `match` never asks for one.
fn rank(c: char) -> i128 {
    let cp = u32::from(c);
    i128::from(if cp < SURROGATES.end {
        cp
    } else {
        cp - (SURROGATES.end - SURROGATES.start)
    })
}

/// The character at place `n`, the inverse of [`rank`].
fn at_rank(n: i128) -> char {
    let n = u32::try_from(n).unwrap_or_default();
    let cp = if n < SURROGATES.start {
        n
    } else {
        n.saturating_add(SURROGATES.end - SURROGATES.start)
    };
    char::from_u32(cp).unwrap_or(char::MAX)
}

#[derive(Clone, Debug)]
enum Pat {
    Wild,
    Ctor(Key, Vec<Pat>),
    /// Not modelled: matches nothing that is known, and is never judged.
    Opaque,
    /// Matches no value at all: an empty range.
    Empty,
}

/// A missing value, for E0107's message.
#[derive(Clone, Debug)]
enum Witness {
    Wild,
    Ctor(Key, Vec<Witness>),
}

/// A column's constructors with their field types, or `None` when the
/// column's values cannot be listed (a `String`, a list, an unknown).
type Sig = Option<Vec<(Key, Vec<Ty>)>>;

struct Ex {
    steps: usize,
    budget: usize,
    depth: usize,
    /// `variants` already listed, by owner definition and type arguments.
    cache: Vec<(Def, Vec<Ty>, Sig)>,
    /// Something could not be enumerated soundly: no E0107.
    unknown: bool,
    gave_up: bool,
    /// More uncovered cases than an arm-per-case fix should add.
    many: bool,
    /// The part to read as `Opaque`, to find its place in a row.
    mark: Option<Mark>,
}

/// A part of a pattern that matches anything.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// The pattern node.
    Node(u32),
    /// The field at this place that the `..` of a `CtorPat` skips.
    Skipped(u32, usize),
}

impl Default for Ex {
    fn default() -> Self {
        Ex {
            steps: 0,
            budget: BUDGET,
            depth: 0,
            cache: Vec::new(),
            unknown: false,
            gave_up: false,
            many: false,
            mark: None,
        }
    }
}

impl Ex {
    /// Enters one level of recursion; `true` (and gives up) past `DEPTH`.
    fn enter(&mut self) -> bool {
        self.depth += 1;
        if self.depth > DEPTH {
            self.gave_up = true;
        }
        self.gave_up
    }

    /// Counts one step; `true` once the budget is spent.
    fn tick(&mut self) -> bool {
        self.steps += 1;
        if self.steps > self.budget {
            self.gave_up = true;
        }
        self.gave_up
    }
}

impl Walk<'_, '_> {
    /// E0107 and E0108 for `match` node `m`, whose scrutinee has type
    /// `scrut`. `pat_errs` says a pattern of it already has a diagnostic.
    pub(super) fn check_match(&mut self, m: u32, scrut: &Ty, pat_errs: bool) {
        if pat_errs {
            return;
        }
        let arms: Vec<(u32, u32)> = self
            .ast
            .nodes(m)
            .filter(|&a| self.ast.kind(a) == Some(SyntaxKind::MatchArm))
            .filter_map(|a| self.ast.nodes(a).next().map(|p| (a, p)))
            .collect();
        let scrut = self.tab.resolve(scrut);
        let mut ex = Ex::default();
        let rows: Vec<Vec<Pat>> = arms
            .iter()
            .map(|&(_, p)| vec![self.space(p, &mut ex, 0)])
            .collect();
        let tys = vec![scrut.clone()];
        for (i, &(arm, p)) in arms.iter().enumerate() {
            let above = rows.get(..i).unwrap_or_default();
            let row = rows.get(i).cloned().unwrap_or_default();
            if !self.useful(&mut ex, above, &row, &tys) && !ex.gave_up {
                let none = !self.useful(&mut ex, &[], &row, &tys) && !ex.gave_up;
                self.unreachable(arm, p, none);
            }
        }
        if ex.unknown {
            return;
        }
        if self.errors_kept() {
            let covered = self.covered_errors(m, &arms, &rows, &scrut);
            self.dropped.extend(covered);
        }
        // Exhaustive when a wildcard arm added last would be unreachable;
        // only then are the uncovered cases listed, which costs more.
        let covered = !self.useful(&mut ex, &rows, &[Pat::Wild], &tys);
        if ex.unknown {
            return;
        }
        if ex.gave_up {
            self.too_complex(self.ast.span(m));
            return;
        }
        if covered {
            return;
        }
        let missing: Vec<Witness> = self
            .witnesses(&mut ex, &rows, &tys)
            .into_iter()
            .filter_map(|mut w| w.pop())
            .collect();
        if ex.unknown {
            return;
        }
        if ex.gave_up {
            self.too_complex(self.ast.span(m));
            return;
        }
        if missing.is_empty() {
            return;
        }
        let fix = if ex.many {
            None
        } else {
            self.fix_arms(&mut ex, &rows, &tys, &missing)
        };
        // A fix judged after the budget ran out could add covered arms.
        let fix = if ex.gave_up { None } else { fix };
        self.not_exhaustive(m, &missing, ex.many, fix);
    }

    // ---- reading patterns ----

    /// The pattern space of pattern node `p`.
    fn space(&self, p: u32, ex: &mut Ex, depth: usize) -> Pat {
        if depth > MAX_DEPTH {
            ex.unknown = true;
            return Pat::Opaque;
        }
        if ex.mark == Some(Mark::Node(p)) {
            return Pat::Opaque;
        }
        match self.ast.kind(p) {
            Some(SyntaxKind::WildcardPat | SyntaxKind::BindPat | SyntaxKind::UnitPat) => Pat::Wild,
            Some(SyntaxKind::TuplePat) => {
                let kids: Vec<Pat> = self
                    .ast
                    .nodes(p)
                    .map(|k| self.space(k, ex, depth + 1))
                    .collect();
                Pat::Ctor(Key::Tuple(kids.len()), kids)
            }
            Some(SyntaxKind::LiteralPat) => self.literal_space(p, ex),
            Some(SyntaxKind::RangePat) => match self.pattern_range(p) {
                Some((of, lo, hi)) if lo <= hi => Pat::Ctor(Key::Range(of, lo, hi), Vec::new()),
                // An empty range matches nothing.
                Some(_) => Pat::Empty,
                None => {
                    ex.unknown = true;
                    Pat::Opaque
                }
            },
            Some(SyntaxKind::IsPat) => {
                let t = self
                    .ast
                    .nodes(p)
                    .find(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type))
                    .map(|c| self.env.lower(&self.scope, c))
                    .unwrap_or(Ty::Unknown);
                match t {
                    Ty::Unknown | Ty::Union(_) | Ty::Var(_) => {
                        ex.unknown = true;
                        Pat::Opaque
                    }
                    t => Pat::Ctor(Key::Member(t), vec![Pat::Wild]),
                }
            }
            Some(SyntaxKind::CtorPat) => self.ctor_space(p, ex, depth),
            _ => {
                ex.unknown = true;
                Pat::Opaque
            }
        }
    }

    fn ctor_space(&self, p: u32, ex: &mut Ex, depth: usize) -> Pat {
        let Some((name, c)) = self.pattern_ctor(p) else {
            ex.unknown = true;
            return Pat::Opaque;
        };
        let Some(def) = owner_def(&c) else {
            ex.unknown = true;
            return Pat::Opaque;
        };
        let subs: Vec<u32> = self
            .ast
            .node_of(p, SyntaxKind::SubPatList)
            .map(|l| self.ast.nodes(l).collect())
            .unwrap_or_default();
        let inner = |s: u32| match self.ast.kind(s) {
            Some(SyntaxKind::FieldPat) => self.ast.nodes(s).next(),
            _ => Some(s),
        };
        let args: Vec<Pat> = match c.fields.len() {
            0 => Vec::new(),
            1 => vec![
                subs.first()
                    .and_then(|&s| inner(s))
                    .map_or(Pat::Wild, |s| self.space(s, ex, depth + 1)),
            ],
            _ => c
                .fields
                .iter()
                .enumerate()
                .map(|(i, (f, _))| {
                    let named = subs.iter().find(|&&s| {
                        matches!(
                            self.ast.kind(s),
                            Some(SyntaxKind::FieldPat | SyntaxKind::BindPat)
                        ) && self.ast.lower(s).map(|t| self.ast.text(t)) == Some(f.as_str())
                    });
                    match named.and_then(|&s| inner(s)) {
                        Some(s) => self.space(s, ex, depth + 1),
                        None if ex.mark == Some(Mark::Skipped(p, i)) => Pat::Opaque,
                        None => Pat::Wild,
                    }
                })
                .collect(),
        };
        let pat = Pat::Ctor(Key::Variant(def, Rc::from(name)), args);
        // On an error union the pattern covers only its owner's member,
        // as lowering matches it (design 750).
        match self.facts.ctor_member(p, |t| self.tab.resolve(t)) {
            Some(owner) => Pat::Ctor(Key::Member(owner), vec![pat]),
            None => pat,
        }
    }

    fn literal_space(&self, p: u32, ex: &mut Ex) -> Pat {
        if let Some(lit) = self.ast.node_of(p, SyntaxKind::StringLit) {
            // By value, not spelling: `"a"` and `"\u{61}"` are one string.
            let mut text = String::new();
            for t in self.ast.tokens(lit) {
                if let Some(tok) = self.ast.token(t)
                    && tok.kind == TokenKind::StrPart
                {
                    text.push_str(tok.value.as_deref().unwrap_or_else(|| self.ast.text(t)));
                }
            }
            return Pat::Ctor(Key::Str(Rc::from(text)), Vec::new());
        }
        if self.ast.has_keyword(p, Keyword::True) {
            return Pat::Ctor(Key::Bool(true), Vec::new());
        }
        if self.ast.has_keyword(p, Keyword::False) {
            return Pat::Ctor(Key::Bool(false), Vec::new());
        }
        if let [c] = self.ast.chars_of(p).as_slice() {
            return Pat::Ctor(Key::Range(Of::Char, rank(*c), rank(*c)), Vec::new());
        }
        match self.int_values(p).as_slice() {
            [v] => Pat::Ctor(Key::Range(Of::Int, *v, *v), Vec::new()),
            _ => {
                ex.unknown = true;
                Pat::Opaque
            }
        }
    }

    /// The integer values written in a literal or range pattern, each with
    /// its sign.
    pub(super) fn int_values(&self, p: u32) -> Vec<i128> {
        let mut out = Vec::new();
        let mut negative = false;
        for t in self.ast.tokens(p) {
            let Some(tok) = self.ast.token(t) else {
                continue;
            };
            match tok.kind {
                TokenKind::Punct(Punct::Minus) => negative = true,
                TokenKind::Int => {
                    let text = tok.value.as_deref().unwrap_or_else(|| self.ast.text(t));
                    let Some(v) = super::parse_int(text) else {
                        return Vec::new();
                    };
                    let v = i128::from(v);
                    out.push(if negative { -v } else { v });
                    negative = false;
                }
                _ => {}
            }
        }
        out
    }

    /// The inclusive bounds of a range pattern of integers.
    pub(super) fn range_bounds(&self, p: u32) -> Option<(i128, i128)> {
        match self.pattern_range(p)? {
            (Of::Int, lo, hi) => Some((lo, hi)),
            (Of::Char, ..) => None,
        }
    }

    /// The inclusive bounds of a range pattern, characters by [`rank`].
    fn pattern_range(&self, p: u32) -> Option<(Of, i128, i128)> {
        let exclusive = self.ast.tokens(p).any(|t| {
            matches!(
                self.ast.token(t).map(|k| k.kind),
                Some(TokenKind::Punct(op)) if op.is_range_op() && !op.range_is_inclusive()
            )
        });
        let (of, lo, hi) = match (
            self.int_values(p).as_slice(),
            self.ast.chars_of(p).as_slice(),
        ) {
            ([lo, hi], []) => (Of::Int, *lo, *hi),
            ([], [lo, hi]) => (Of::Char, rank(*lo), rank(*hi)),
            _ => return None,
        };
        Some((of, lo, if exclusive { hi - 1 } else { hi }))
    }

    // ---- the algorithm ----

    /// The constructors of a column of type `t` whose patterns start with
    /// `heads`.
    fn sig(&self, ex: &mut Ex, t: &Ty, heads: &[&Pat]) -> Sig {
        let t = self.tab.resolve(t);
        let keys = keys(heads);
        let known = !matches!(t, Ty::Unknown | Ty::Var(_) | Ty::Param(_));
        let range = if known && self.env.refinement_base(&t).is_some() {
            match self.refined_range(&t, 0) {
                Some((lo, hi)) => Some((Of::Int, lo, hi)),
                None => {
                    if !keys.is_empty() {
                        ex.unknown = true;
                    }
                    return None;
                }
            }
        } else {
            match &t {
                Ty::Prim(Prim::Char) => Some((Of::Char, rank('\0'), rank(char::MAX))),
                Ty::Prim(p) => p.int_range().map(|(lo, hi)| (Of::Int, lo, hi)),
                _ => None,
            }
        };
        if let Some((of, lo, hi)) = range {
            return Some(
                split(lo, hi, &keys)
                    .into_iter()
                    .map(|(a, b)| (Key::Range(of, a, b), Vec::new()))
                    .collect(),
            );
        }
        match &t {
            Ty::Prim(Prim::Bool) => return self.checked(ex, bools(), &keys),
            Ty::Tuple(ts) => {
                let cs = vec![(Key::Tuple(ts.len()), ts.clone())];
                return self.checked(ex, cs, &keys);
            }
            Ty::Union(ms) => {
                let cs = ms
                    .iter()
                    .map(|m| (Key::Member(m.clone()), vec![m.clone()]))
                    .collect();
                return self.checked(ex, cs, &keys);
            }
            _ => {}
        }
        // The type does not list its constructors: the patterns may. With
        // no constructor pattern at all, a named type lists its own.
        let Some(first) = keys.first() else {
            return match &t {
                Ty::Named(def, args) => self.variants(ex, def, args),
                _ => None,
            };
        };
        match first {
            Key::Bool(_) => Some(bools()),
            Key::Tuple(n) => Some(vec![(Key::Tuple(*n), vec![Ty::Unknown; *n])]),
            Key::Variant(def, _) => {
                let args = match &t {
                    Ty::Named(d, a) if d == def => a.clone(),
                    _ => Vec::new(),
                };
                match self.variants(ex, def, &args) {
                    Some(v) => self.checked(ex, v, &keys),
                    None => {
                        ex.unknown = true;
                        None
                    }
                }
            }
            Key::Member(_) if known => Some(vec![(Key::Member(t.clone()), vec![t.clone()])]),
            Key::Str(_) => None,
            Key::Member(_) | Key::Range(..) => {
                ex.unknown = true;
                None
            }
        }
    }

    /// An integer literal, possibly negated, as written in `n`.
    pub(super) fn const_int(&self, ast: &crate::syntax::Ast<'_>, n: u32) -> Option<i128> {
        match ast.kind(n)? {
            SyntaxKind::Literal => {
                let tok = ast.tokens(n).next()?;
                let k = ast.token(tok)?;
                if k.kind != TokenKind::Int {
                    return None;
                }
                let text = k.value.as_deref().unwrap_or_else(|| ast.text(tok));
                super::parse_int(text).map(i128::from)
            }
            SyntaxKind::PrefixExpr => {
                let minus = ast
                    .tokens(n)
                    .next()
                    .and_then(|t| ast.token(t))
                    .map(|k| k.kind)
                    == Some(TokenKind::Punct(Punct::Minus));
                let inner = ast.nodes(n).next()?;
                minus
                    .then(|| self.const_int(ast, inner).map(|v| -v))
                    .flatten()
            }
            SyntaxKind::ParenExpr => self.const_int(ast, ast.nodes(n).next()?),
            _ => None,
        }
    }

    /// `cs`, after checking that every key the patterns name is one of
    /// them: a pattern of another type is E0200's, and leaves the match
    /// unknown.
    fn checked(&self, ex: &mut Ex, cs: Vec<(Key, Vec<Ty>)>, keys: &[&Key]) -> Sig {
        if keys.iter().any(|k| !cs.iter().any(|(c, _)| c == *k)) {
            ex.unknown = true;
        }
        Some(cs)
    }

    /// The constructors of the type defined at `def`, with their field
    /// types under type arguments `args` (`Unknown` where not given).
    fn variants(&self, ex: &mut Ex, def: &Def, args: &[Ty]) -> Sig {
        if let Some((_, _, sig)) = ex.cache.iter().find(|(d, a, _)| d == def && a == args) {
            return sig.clone();
        }
        let sig = self.list_variants(def, args);
        ex.cache.push((def.clone(), args.to_vec(), sig.clone()));
        sig
    }

    fn list_variants(&self, def: &Def, args: &[Ty]) -> Sig {
        let ctors: Vec<(String, Ctor)> = match def {
            Def::Prelude(_) => PRELUDE_CTORS
                .iter()
                .filter_map(|(c, _)| prelude_ctor(c).map(|x| ((*c).to_string(), x)))
                .filter(|(_, c)| owner_def(c).as_ref() == Some(def))
                .collect(),
            Def::Pkg { module, name } => {
                let (unit, decl) = self.env.type_decl(*module, name)?;
                let ast = self.env.ast(unit)?;
                match ast.node_of(decl, SyntaxKind::SumDef) {
                    Some(sum) => ast
                        .nodes(sum)
                        .filter(|&v| ast.kind(v) == Some(SyntaxKind::Variant))
                        .filter_map(|v| ast.upper(v).map(|t| ast.text(t).to_string()))
                        .filter_map(|v| self.env.pkg_ctor(*module, &v).map(|c| (v, c)))
                        .collect(),
                    None => vec![(name.to_string(), self.env.pkg_ctor(*module, name)?)],
                }
            }
            Def::Std(m, n) => match self.env.std.shape(m, n)? {
                StdShape::Sum(vs) => vs
                    .iter()
                    .filter_map(|(v, _)| self.env.std_ctor(m, v).map(|c| (v.clone(), c)))
                    .collect(),
                _ => vec![(n.to_string(), self.env.std_ctor(m, n)?)],
            },
        };
        if ctors.is_empty() {
            return None;
        }
        Some(
            ctors
                .into_iter()
                .map(|(n, c)| {
                    let map = |p: &ParamId| {
                        c.tparams
                            .iter()
                            .position(|q| q == p)
                            .map(|i| args.get(i).cloned().unwrap_or(Ty::Unknown))
                    };
                    let fields = c
                        .fields
                        .iter()
                        .map(|(_, ft)| self.tab.resolve(&subst(ft, &map, 0)))
                        .collect();
                    (Key::Variant(def.clone(), Rc::from(n)), fields)
                })
                .collect(),
        )
    }

    /// Whether row `q` matches a value no row of `rows` matches.
    fn useful(&self, ex: &mut Ex, rows: &[Vec<Pat>], q: &[Pat], tys: &[Ty]) -> bool {
        let r = ex.enter() || self.useful_at(ex, rows, q, tys);
        ex.depth -= 1;
        r
    }

    fn useful_at(&self, ex: &mut Ex, rows: &[Vec<Pat>], q: &[Pat], tys: &[Ty]) -> bool {
        if ex.tick() {
            return true;
        }
        let Some((head, rest)) = q.split_first() else {
            return rows.is_empty();
        };
        let t = tys.first().cloned().unwrap_or(Ty::Unknown);
        let trest = tys.get(1..).unwrap_or_default();
        // A `Never` column has no values: no row of patterns matches one.
        if matches!(self.tab.resolve(&t), Ty::Never) {
            return false;
        }
        match head {
            Pat::Opaque => true,
            Pat::Empty => false,
            Pat::Ctor(Key::Range(of, a, b), _) => {
                // Only the values of the column's type count: `7` in a
                // column of `Int in -3..=3` matches none.
                let (mut a, mut b) = (*a, *b);
                if let Some(cs) = self.sig(ex, &t, &[])
                    && is_range_sig(&cs)
                {
                    let lo = cs.iter().filter_map(|(k, _)| match k {
                        Key::Range(_, x, _) => Some(*x),
                        _ => None,
                    });
                    let hi = cs.iter().filter_map(|(k, _)| match k {
                        Key::Range(_, _, y) => Some(*y),
                        _ => None,
                    });
                    a = a.max(lo.min().unwrap_or(a));
                    b = b.min(hi.max().unwrap_or(b));
                }
                if a > b {
                    return false;
                }
                let heads: Vec<&Pat> = rows.iter().filter_map(|r| r.first()).collect();
                split(a, b, &keys(&heads)).into_iter().any(|(lo, hi)| {
                    let key = Key::Range(*of, lo, hi);
                    let sub = specialize(rows, &key, 0);
                    self.useful(ex, &sub, rest, trest)
                })
            }
            Pat::Ctor(k, args) => {
                let fields = self.field_tys(ex, &t, k, args.len());
                let sub = specialize(rows, k, args.len());
                let mut q2 = args.clone();
                q2.extend_from_slice(rest);
                let mut t2 = fields;
                t2.extend_from_slice(trest);
                self.useful(ex, &sub, &q2, &t2)
            }
            Pat::Wild => {
                let heads: Vec<&Pat> = rows.iter().filter_map(|r| r.first()).collect();
                // When the heads name only some constructors, a value of a
                // missing one is matched by the wildcard rows alone: the
                // default matrix decides, with no split per constructor.
                let named = keys(&heads);
                match self.sig(ex, &t, &heads).map(inhabited) {
                    Some(cs)
                        if !cs.is_empty()
                            && cs.iter().all(|(c, _)| named.iter().any(|k| covers(k, c))) =>
                    {
                        cs.into_iter().any(|(key, fields)| {
                            let sub = specialize(rows, &key, fields.len());
                            let mut q2 = vec![Pat::Wild; fields.len()];
                            q2.extend_from_slice(rest);
                            let mut t2 = fields;
                            t2.extend_from_slice(trest);
                            self.useful(ex, &sub, &q2, &t2)
                        })
                    }
                    _ => self.useful(ex, &default(rows), rest, trest),
                }
            }
        }
    }

    /// The field types of constructor `k` in a column of type `t`.
    fn field_tys(&self, ex: &mut Ex, t: &Ty, k: &Key, arity: usize) -> Vec<Ty> {
        let heads = [Pat::Ctor(k.clone(), vec![Pat::Wild; arity])];
        let refs: Vec<&Pat> = heads.iter().collect();
        let found = self
            .sig(ex, t, &refs)
            .and_then(|cs| cs.into_iter().find(|(c, _)| c == k).map(|(_, f)| f));
        match found {
            Some(f) if f.len() == arity => f,
            _ => vec![Ty::Unknown; arity],
        }
    }

    /// Every vector of values no row matches, one per uncovered case,
    /// split as far as the types list their constructors. Stops once more
    /// than `WITNESSES` are found (`ex.many`).
    fn witnesses(&self, ex: &mut Ex, rows: &[Vec<Pat>], tys: &[Ty]) -> Vec<Vec<Witness>> {
        let out = if ex.enter() {
            Vec::new()
        } else {
            self.witnesses_at(ex, rows, tys)
        };
        ex.depth -= 1;
        out
    }

    fn witnesses_at(&self, ex: &mut Ex, rows: &[Vec<Pat>], tys: &[Ty]) -> Vec<Vec<Witness>> {
        if ex.tick() || ex.many {
            return Vec::new();
        }
        let Some((t, trest)) = tys.split_first() else {
            return if rows.is_empty() {
                vec![Vec::new()]
            } else {
                Vec::new()
            };
        };
        if matches!(self.tab.resolve(t), Ty::Never) {
            return Vec::new();
        }
        let heads: Vec<&Pat> = rows.iter().filter_map(|r| r.first()).collect();
        let split_by = heads.iter().any(|h| matches!(h, Pat::Ctor(..)));
        let mut out = Vec::new();
        match self.sig(ex, t, &heads).map(inhabited) {
            // A column no pattern splits is missing `_` when it has one
            // constructor or is an integer; a sum lists its constructors one
            // level deep, fields `_`, which stays finite for a recursive one.
            Some(cs) if !split_by && cs.len() > 1 && !is_range_sig(&cs) => {
                for w in self.witnesses(ex, &default(rows), trest) {
                    for (key, fields) in &cs {
                        let mut v = vec![Witness::Ctor(
                            key.clone(),
                            vec![Witness::Wild; fields.len()],
                        )];
                        v.extend(w.iter().cloned());
                        out.push(v);
                        if out.len() > WITNESSES {
                            ex.many = true;
                            return out;
                        }
                    }
                }
            }
            Some(cs) if split_by && !cs.is_empty() => {
                for (key, fields) in cs {
                    let arity = fields.len();
                    let sub = specialize(rows, &key, arity);
                    // A member no constructor pattern splits is missing
                    // as a whole: `e is T`, not each of its variants.
                    if matches!(key, Key::Member(_))
                        && !sub.iter().any(|r| matches!(r.first(), Some(Pat::Ctor(..))))
                    {
                        for w in self.witnesses(ex, &default(&sub), trest) {
                            let mut v = vec![Witness::Ctor(key.clone(), vec![Witness::Wild])];
                            v.extend(w);
                            out.push(v);
                            if out.len() > WITNESSES {
                                ex.many = true;
                                return out;
                            }
                        }
                        continue;
                    }
                    let mut t2 = fields;
                    t2.extend_from_slice(trest);
                    for mut w in self.witnesses(ex, &sub, &t2) {
                        let rest = w.split_off(arity.min(w.len()));
                        let mut v = vec![Witness::Ctor(key.clone(), w)];
                        v.extend(rest);
                        out.push(v);
                        if out.len() > WITNESSES {
                            ex.many = true;
                            return out;
                        }
                    }
                }
            }
            _ => {
                for mut w in self.witnesses(ex, &default(rows), trest) {
                    w.insert(0, Witness::Wild);
                    out.push(w);
                }
            }
        }
        out
    }

    // ---- reports ----

    fn unreachable(&mut self, arm: u32, p: u32, none: bool) {
        let why = if none {
            "its pattern matches no value of the type matched"
        } else {
            "the arms above it match every value it matches"
        };
        let mut d = Diagnostic::error(
            "match-arm-unreachable",
            self.ast.span(p),
            format!("this arm is never reached: {why}"),
        );
        self.dead_patterns.push(self.ast.span(p));
        if let Some(edit) = self.arm_removal(arm) {
            // Review: the arm may be the only use of a binding or import.
            d = d.with_fix("remove the arm", Applicability::Review, vec![edit]);
        }
        self.out.push(d);
    }

    /// The edit removing arm `arm` with its line, when it sits alone on
    /// its lines.
    fn arm_removal(&self, arm: u32) -> Option<Edit> {
        let span = self.ast.span(arm);
        let src = self.ast.src;
        let start = src.get(..span.start as usize)?.rfind('\n').map(|i| i + 1)?;
        let before = src.get(start..span.start as usize)?;
        let after_end = src.get(span.end as usize..)?;
        let line_end = after_end.find('\n')?;
        let tail = after_end.get(..line_end)?;
        if !before.trim().is_empty() || !tail.trim().is_empty() {
            return None;
        }
        Some(Edit {
            span: Span::new(start, span.end as usize + line_end + 1),
            replace: String::new(),
        })
    }

    /// E0107 when the check ran out of depth or steps before it could
    /// show the arms cover every value: the match is rejected, not
    /// assumed exhaustive (decision FL-10).
    /// `match-coverage-uncheckable` at the `match` at `span`.
    pub(super) fn too_complex(&mut self, span: Span) {
        self.error(
            "match-coverage-uncheckable",
            span,
            "this match is too large to check that its arms cover every value: split it, matching part of the value in an inner `match`".to_string(),
        );
    }

    fn not_exhaustive(
        &mut self,
        m: u32,
        missing: &[Witness],
        many: bool,
        fix: Option<Vec<String>>,
    ) {
        let shown: Vec<String> = missing
            .iter()
            .take(3)
            .map(|w| format!("`{}`", self.show_witness(w, 0)))
            .collect();
        let more = missing.len().saturating_sub(3);
        let list = match (shown.as_slice(), more) {
            ([one], 0) => one.clone(),
            (_, 0) => {
                let (last, init) = shown
                    .split_last()
                    .map_or(("", &[][..]), |(l, i)| (l.as_str(), i));
                format!("{} or {last}", init.join(", "))
            }
            _ if many => format!("{} or others", shown.join(", ")),
            _ => format!("{} or {more} more", shown.join(", ")),
        };
        // The whole match, as DOC-SPEC 14's example spans it.
        let span = self.ast.span(m);
        let mut d = Diagnostic::error(
            "match-arms-not-exhaustive",
            span,
            format!("match does not cover {list}"),
        );
        if let Some(at) = missing.iter().find_map(|w| self.declared_at(w, 0)) {
            d.related.push(Related {
                span: at,
                message: "variant declared here".to_string(),
            });
        }
        if let Some(arms) = fix
            && let Some(edit) = self.arms_insertion(m, &arms)
        {
            let each: Vec<String> = arms.iter().map(|a| format!("{a} => todo")).collect();
            let title = if each.len() == 1 {
                format!("add arm {}", each.join(""))
            } else {
                format!("add arms {}", each.join(", "))
            };
            // A `_` standing for a union member would also take members
            // added later: the author decides (INV-11).
            let how = if missing.iter().any(|w| holds_member(w, 0)) {
                Applicability::Review
            } else {
                Applicability::Safe
            };
            d = d.with_fix(title, how, vec![edit]);
        }
        self.out.push(d);
    }

    /// The first variant of this file that witness `w` names, outermost
    /// first.
    fn declared_at(&self, w: &Witness, depth: usize) -> Option<Span> {
        let Witness::Ctor(k, args) = w else {
            return None;
        };
        if depth > 8 {
            return None;
        }
        if let Key::Variant(Def::Pkg { module, name }, v) = k
            && let Some(at) = self.variant_span(*module, name, v)
        {
            return Some(at);
        }
        args.iter().find_map(|a| self.declared_at(a, depth + 1))
    }

    /// The patterns of the arms E0107's fix adds, one per uncovered case.
    /// Where a pattern cannot spell the case (an interval, a string, a
    /// union member) it writes `_`; an arm that the arms before it then
    /// already cover is left out, so none is unreachable. `None` when an
    /// arm would name a variant of a module this file has no qualifier
    /// for: no fix, since the file cannot write it (decision STB-6).
    fn fix_arms(
        &self,
        ex: &mut Ex,
        rows: &[Vec<Pat>],
        tys: &[Ty],
        missing: &[Witness],
    ) -> Option<Vec<String>> {
        let mut all: Vec<Vec<Pat>> = rows.to_vec();
        let mut arms = Vec::new();
        for w in missing {
            let p = vec![lossy(w, 0)];
            if self.useful(ex, &all, &p, tys) {
                arms.push(self.fix_pattern(w, 0)?);
                all.push(p);
            }
        }
        Some(arms)
    }

    /// Witness `w` as a pattern that binds nothing; `None` when it names a
    /// variant this file cannot write.
    fn fix_pattern(&self, w: &Witness, depth: usize) -> Option<String> {
        let Witness::Ctor(k, args) = w else {
            return Some("_".to_string());
        };
        if depth > 8 {
            return Some("_".to_string());
        }
        let sub = |a: &Witness| self.fix_pattern(a, depth + 1);
        let out = match k {
            Key::Variant(def, v) => {
                let name = self.variant_name(def, v)?;
                match args.as_slice() {
                    [] => name,
                    [a] => format!("{name}({})", sub(a)?),
                    _ => {
                        // Field patterns in declaration order; `..` skips
                        // the fields left `_` (PM-7, PM-8), but for one
                        // that is a `Result`, whose `_` is judged.
                        let fields = self.variant_fields(def, v);
                        let results = self.result_fields(def, v);
                        let mut parts = Vec::new();
                        let mut skipped = false;
                        for (i, a) in args.iter().enumerate() {
                            let label = fields.get(i).cloned().unwrap_or_default();
                            match a {
                                Witness::Wild if !results.contains(&i) => skipped = true,
                                _ => parts.push(format!("{label}: {}", sub(a)?)),
                            }
                        }
                        if parts.is_empty() {
                            let first = fields.first().cloned().unwrap_or_default();
                            parts.push(format!("{first}: _"));
                        }
                        if skipped && parts.len() < args.len() {
                            parts.push("..".to_string());
                        }
                        format!("{name}({})", parts.join(", "))
                    }
                }
            }
            Key::Tuple(_) => {
                let parts = args.iter().map(sub).collect::<Option<Vec<String>>>()?;
                format!("({})", parts.join(", "))
            }
            Key::Bool(b) => b.to_string(),
            Key::Member(_) => match args.as_slice() {
                [inner @ Witness::Ctor(..)] => sub(inner)?,
                _ => "_".to_string(),
            },
            Key::Str(_) | Key::Range(..) => "_".to_string(),
        };
        Some(out)
    }

    /// Variant `v` of the type at `def` as this file writes it: qualified
    /// when it comes from another module. `None` when the file has no
    /// qualifier for that module (decision STB-6).
    fn variant_name(&self, def: &Def, v: &str) -> Option<String> {
        match def {
            Def::Pkg { module, .. } if *module != self.module => self
                .env
                .qualifier_in(self.unit, *module)
                .map(|q| format!("{q}.{v}")),
            // A std variant is always written qualified (decision STB-4).
            Def::Std(m, _) => self
                .env
                .std_qualifier_in(self.unit, m)
                .map(|q| format!("{q}.{v}")),
            _ => Some(v.to_string()),
        }
    }

    /// Variant `v` of the type at `def` for a message: as the file writes
    /// it, else by its module's name (std) or bare (package).
    fn shown_variant(&self, def: &Def, v: &str) -> String {
        self.variant_name(def, v).unwrap_or_else(|| match def {
            Def::Std(m, _) => format!("{m}.{v}"),
            _ => v.to_string(),
        })
    }

    /// The field names of variant `v` of the type at `def`.
    fn variant_fields(&self, def: &Def, v: &str) -> Vec<String> {
        self.declared_ctor(def, v)
            .map(|c| c.fields.into_iter().map(|(f, _)| f).collect())
            .unwrap_or_default()
    }

    /// The places of the fields of variant `v` that are a `Result`.
    fn result_fields(&self, def: &Def, v: &str) -> Vec<usize> {
        let fields = self.declared_ctor(def, v).map(|c| c.fields);
        (fields.into_iter().flatten().enumerate())
            .filter(|(_, (_, t))| matches!(t, Ty::Named(Def::Prelude("Result"), _)))
            .map(|(i, _)| i)
            .collect()
    }

    fn declared_ctor(&self, def: &Def, v: &str) -> Option<Ctor> {
        match def {
            Def::Pkg { module, .. } => self.env.pkg_ctor(*module, v),
            Def::Std(m, _) => self.env.std_ctor(m, v),
            _ => prelude_ctor(v),
        }
    }

    /// Where variant `v` of type `ty` is declared, when in this file.
    fn variant_span(&self, module: usize, ty: &str, v: &str) -> Option<Span> {
        let (unit, decl) = self.env.type_decl(module, ty)?;
        if unit != self.unit {
            return None;
        }
        let sum = self.ast.node_of(decl, SyntaxKind::SumDef)?;
        self.ast
            .nodes(sum)
            .find(|&n| self.ast.upper(n).map(|t| self.ast.text(t)) == Some(v))
            .map(|n| self.ast.span(n))
    }

    /// The edit adding `arms` before the match's closing `}`, which must
    /// be on its own line after at least one arm.
    fn arms_insertion(&self, m: u32, arms: &[String]) -> Option<Edit> {
        let last_arm = self
            .ast
            .nodes(m)
            .filter(|&a| self.ast.kind(a) == Some(SyntaxKind::MatchArm))
            .last()?;
        let src = self.ast.src;
        let close = self.ast.span(m).end as usize - 1;
        if src.get(close..=close) != Some("}") {
            return None;
        }
        let line = src.get(..close)?.rfind('\n')? + 1;
        if !src.get(line..close)?.trim().is_empty() || line <= self.ast.span(last_arm).end as usize
        {
            return None;
        }
        let arm_start = self.ast.span(last_arm).start as usize;
        let arm_line = src.get(..arm_start)?.rfind('\n')? + 1;
        let pad = src.get(arm_line..arm_start)?;
        if !pad.chars().all(|c| c == ' ') {
            return None;
        }
        let text: String = arms
            .iter()
            .map(|a| format!("{pad}{a} => todo,\n"))
            .collect();
        Some(Edit {
            span: Span::new(line, line),
            replace: text,
        })
    }

    fn show_witness(&self, w: &Witness, depth: usize) -> String {
        if depth > 8 {
            return "_".to_string();
        }
        let list = |ws: &[Witness]| {
            ws.iter()
                .map(|x| self.show_witness(x, depth + 1))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match w {
            Witness::Wild => "_".to_string(),
            Witness::Ctor(k, args) => match k {
                Key::Variant(def, v) => {
                    let name = self.shown_variant(def, v);
                    match args.len() {
                        0 => name,
                        1 => format!("{name}({})", list(args)),
                        _ => {
                            let fields = self.variant_fields(def, v);
                            let mut parts: Vec<String> = args
                                .iter()
                                .enumerate()
                                .filter(|(_, a)| !matches!(a, Witness::Wild))
                                .map(|(i, a)| {
                                    let label = fields.get(i).cloned().unwrap_or_default();
                                    format!("{label}: {}", self.show_witness(a, depth + 1))
                                })
                                .collect();
                            if parts.is_empty() {
                                let first = fields.first().cloned().unwrap_or_default();
                                parts.push(format!("{first}: _"));
                            }
                            if parts.len() < args.len() {
                                parts.push("..".to_string());
                            }
                            format!("{name}({})", parts.join(", "))
                        }
                    }
                }
                Key::Tuple(_) => format!("({})", list(args)),
                Key::Bool(b) => b.to_string(),
                Key::Str(_) => "_".to_string(),
                Key::Member(t) => match args.as_slice() {
                    [inner @ Witness::Ctor(..)] => self.show_witness(inner, depth + 1),
                    _ => format!("e is {}", self.env.show_ty(self.unit, t)),
                },
                Key::Range(of, a, b) => show_interval(*of, *a, *b),
            },
        }
    }
}

/// Witness `w` as a pattern, `_` where a pattern cannot spell it: a
/// member is spelled only through a variant of it.
fn lossy(w: &Witness, depth: usize) -> Pat {
    match w {
        Witness::Ctor(Key::Range(..) | Key::Str(_), _) | Witness::Wild => Pat::Wild,
        _ if depth > 8 => Pat::Wild,
        Witness::Ctor(Key::Member(_), args) if !matches!(args.as_slice(), [Witness::Ctor(..)]) => {
            Pat::Wild
        }
        Witness::Ctor(k, args) => Pat::Ctor(
            k.clone(),
            args.iter().map(|a| lossy(a, depth + 1)).collect(),
        ),
    }
}

fn is_range_sig(cs: &[(Key, Vec<Ty>)]) -> bool {
    cs.iter().all(|(k, _)| matches!(k, Key::Range(..)))
}

/// An interval for a message, closed at both ends so that it reads as a
/// pattern.
fn show_interval(of: Of, a: i128, b: i128) -> String {
    let show = |n: i128| match of {
        Of::Int => n.to_string(),
        Of::Char => match at_rank(n) {
            // A code point with no glyph of its own shows by its number.
            c if !c.is_ascii() && c.escape_debug().len() > 1 => {
                format!("'\\u{{{:X}}}'", u32::from(c))
            }
            c => agl_ir::spell::char_literal(c),
        },
    };
    if a == b {
        show(a)
    } else {
        format!("{}..={}", show(a), show(b))
    }
}

fn bools() -> Vec<(Key, Vec<Ty>)> {
    vec![
        (Key::Bool(true), Vec::new()),
        (Key::Bool(false), Vec::new()),
    ]
}

/// The constructors at the head of each pattern in `heads`.
fn keys<'a>(heads: &[&'a Pat]) -> Vec<&'a Key> {
    heads
        .iter()
        .filter_map(|h| match h {
            Pat::Ctor(k, _) => Some(k),
            _ => None,
        })
        .collect()
}

/// Whether witness `w` has a union member anywhere that a fix spells
/// `_`, not through one of its variants.
fn holds_member(w: &Witness, depth: usize) -> bool {
    match w {
        Witness::Wild => false,
        Witness::Ctor(Key::Member(_), args) if !matches!(args.as_slice(), [Witness::Ctor(..)]) => {
            true
        }
        Witness::Ctor(_, args) => depth < 8 && args.iter().any(|a| holds_member(a, depth + 1)),
    }
}

/// `cs` without the constructors that hold no value: one with a field of
/// type `Never` (decision FL-10).
fn inhabited(cs: Vec<(Key, Vec<Ty>)>) -> Vec<(Key, Vec<Ty>)> {
    cs.into_iter()
        .filter(|(_, fields)| !fields.iter().any(|f| matches!(f, Ty::Never)))
        .collect()
}

/// Whether a pattern with head `k` matches every value of constructor `c`.
fn covers(k: &Key, c: &Key) -> bool {
    match (k, c) {
        (Key::Range(_, a, b), Key::Range(_, lo, hi)) => a <= lo && hi <= b,
        _ => k == c,
    }
}

/// The definition of a constructor's owner type.
fn owner_def(c: &Ctor) -> Option<Def> {
    match &c.owner {
        Ty::Named(d, _) => Some(d.clone()),
        _ => None,
    }
}

/// The rows that match constructor `key`, with its `arity` fields in
/// front of the rest of each row.
fn specialize(rows: &[Vec<Pat>], key: &Key, arity: usize) -> Vec<Vec<Pat>> {
    let mut out = Vec::new();
    for r in rows {
        let Some((head, rest)) = r.split_first() else {
            continue;
        };
        let mut row = match head {
            Pat::Wild => vec![Pat::Wild; arity],
            Pat::Ctor(Key::Range(_, a, b), _) => match key {
                Key::Range(_, lo, hi) if a <= lo && hi <= b => Vec::new(),
                _ => continue,
            },
            Pat::Ctor(k, args) if k == key && args.len() == arity => args.clone(),
            _ => continue,
        };
        row.extend_from_slice(rest);
        out.push(row);
    }
    out
}

/// The rows whose head matches anything, without it.
fn default(rows: &[Vec<Pat>]) -> Vec<Vec<Pat>> {
    rows.iter()
        .filter_map(|r| match r.split_first() {
            Some((Pat::Wild, rest)) => Some(rest.to_vec()),
            _ => None,
        })
        .collect()
}

/// `lo..=hi` cut at the bounds of the interval keys, so each piece is
/// inside or outside every key's interval.
fn split(lo: i128, hi: i128, keys: &[&Key]) -> Vec<(i128, i128)> {
    let mut cuts = vec![lo, hi.saturating_add(1)];
    for k in keys {
        if let Key::Range(_, a, b) = k {
            for c in [*a, b.saturating_add(1)] {
                if c > lo && c <= hi {
                    cuts.push(c);
                }
            }
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|w| match w {
            [a, b] if a < b => Some((*a, *b - 1)),
            _ => None,
        })
        .collect()
}
