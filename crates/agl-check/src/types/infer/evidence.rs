//! Which second-class type arguments a call reports (E0440, spec sections
//! 6 and 8; design note 964). A call's type argument is its own mistake
//! unless it is written, or a value given to the call brought the
//! capability in, reported where that value got it. Asked of one position
//! in a type, and answered from declared types and reports made, never
//! from a type inferred for a value: the asking call may have decided it.

use super::{
    BoundUse, Declared, GenericUse, Walk, arg_label, capture, has_type_params, is_expr, update,
};
use crate::syntax::arm_parts;
use crate::types::env::result_type;
use crate::types::ty::{Def, MAX_DEPTH, Origin, ParamId, Ty, find_param};
use agl_syntax::codes::is_format;
use agl_syntax::diag::Severity;
use agl_syntax::{Span, SyntaxKind};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// How many values deep an answer is followed. Past it the answer is no,
/// which costs a second report. The parser nests 256 levels, and a call
/// takes two steps, itself and its callee.
const MAX_STEPS_DEEP: usize = 600;

/// What one pass may spend on asking about values. With none left every
/// answer is no, which only adds reports.
const FUEL: usize = 16_000_000;

/// What an answer worked out costs; one already known costs 1.
const WORK: usize = 16;

/// One step from a type to a part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Step {
    /// A type argument.
    Arg(usize),
    /// A tuple's element.
    Elem(usize),
    /// A function type's parameter.
    Param(usize),
    /// A function type's result.
    Result,
}

/// Where a declared type leads at a path.
enum At {
    /// To a second-class type it stores, reported where it is written.
    Stored,
    /// To a type parameter, met after this many steps.
    Param(ParamId, usize),
    /// To a type that is not known.
    Unknown,
    /// To none of these: a capability there is no storage, or nothing is.
    Nothing,
}

/// What a judged type argument came to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// Being judged, or put off until its own turn.
    Open,
    /// Reported at its call.
    Reported,
    /// Reported where the call writes it.
    Written,
    /// Reported elsewhere.
    Excused,
}

/// A position in the type a call gives a closure's parameter: the call's
/// callee, its type parameter, and the path in what that stands for.
type Place = (u32, ParamId, Vec<Step>);

/// One pass over a file's second-class type arguments.
struct Judge<'u> {
    /// Each generic use, by its callee node.
    generic: HashMap<u32, &'u GenericUse>,
    /// The variable of each second-class type argument.
    vars: HashMap<(u32, ParamId), &'u Ty>,
    verdicts: HashMap<(u32, ParamId), Verdict>,
    /// The closures reported for a second-class result.
    closures: HashSet<u32>,
    /// The values each closure met returns.
    returns: HashMap<u32, Rc<Vec<u32>>>,
    /// The spans of the file's errors, formatting's left out, sorted.
    errors: Vec<Span>,
    /// The places whose capability a use inside the closure is reported
    /// for: its later uses are not.
    claimed: HashSet<Place>,
    /// The unclaimed places the use being judged asked about.
    asks: Vec<Place>,
    /// The uses left [`Verdict::Open`] until their own turn.
    put_off: Vec<(u32, ParamId)>,
    /// Each answer that stands whatever asks.
    memo: HashMap<(u32, Vec<Step>), bool>,
    /// Each [`Self::partial`] answer, with its asking call, until the next
    /// verdict, which may change it.
    asked: HashMap<(u32, Vec<Step>, u32), bool>,
    /// The answer being worked out depends on the asking call, or on a
    /// judgement still open or cut short.
    partial: bool,
    /// The uses excused because the value whose type they took is supposed
    /// to have its own report.
    supposed: Vec<(u32, ParamId)>,
    fuel: usize,
}

impl Judge<'_> {
    /// Whether an error is inside `s`.
    fn error_in(&self, s: Span) -> bool {
        let from = self.errors.partition_point(|e| e.start < s.start);
        (self.errors.iter().skip(from))
            .take_while(|e| e.start < s.end)
            .any(|e| e.end <= s.end)
    }
}

/// `path` after `steps`.
fn under(steps: &[Step], path: &[Step]) -> Vec<Step> {
    steps.iter().chain(path).copied().collect()
}

/// Each path in `t` to type parameter `q`, an error union's parts left out.
fn positions(t: &Ty, q: &ParamId, at: &mut Vec<Step>, out: &mut Vec<Vec<Step>>) {
    if at.len() > MAX_DEPTH {
        return;
    }
    let mut part = |s: Step, t: &Ty| {
        at.push(s);
        positions(t, q, at, out);
        at.pop();
    };
    match t {
        Ty::Param(p) if p == q => out.push(at.clone()),
        Ty::Named(_, ts) => (ts.iter().enumerate()).for_each(|(i, t)| part(Step::Arg(i), t)),
        Ty::Tuple(ts) => (ts.iter().enumerate()).for_each(|(i, t)| part(Step::Elem(i), t)),
        Ty::Fn(ps, r) => {
            (ps.iter().enumerate()).for_each(|(i, (_, t))| part(Step::Param(i), t));
            part(Step::Result, r);
        }
        _ => {}
    }
}

impl Declared {
    /// Its result, or the type of a constructor with no fields.
    fn result(&self) -> &Ty {
        match self {
            Declared::Fn(sig) => &sig.result,
            Declared::Ctor(c) => &c.owner,
        }
    }

    /// Whether it is a constructor with no fields: a value, no function.
    fn is_value(&self) -> bool {
        matches!(self, Declared::Ctor(c) if c.fields.is_empty())
    }

    /// Each parameter's name, type, and whether an argument names it.
    fn params(&self) -> Vec<(&str, &Ty, bool)> {
        match self {
            Declared::Fn(sig) => (sig.params.iter())
                .map(|p| (p.name.as_str(), &p.ty, p.labeled))
                .collect(),
            Declared::Ctor(c) => (c.fields.iter())
                .map(|(l, t)| (l.as_str(), t, c.fields.len() > 1))
                .collect(),
        }
    }
}

impl GenericUse {
    /// Whether a written type argument list at this use gives `q`: not a
    /// method's owner's parameter, which the receiver or the arguments
    /// decide.
    fn list_gives(&self, q: &ParamId) -> bool {
        let Some((last, _)) = self.vars.last() else {
            return false;
        };
        let of_owner =
            |t: &Ty| find_param(t, 0, &|p| (p.unit, p.owner) == (last.unit, last.owner)).is_some();
        (q.unit, q.owner) == (last.unit, last.owner) && !self.on.as_ref().is_some_and(of_owner)
    }
}

impl Walk<'_, '_> {
    /// The callee node and parameter of each second-class type argument
    /// that is reported at its call. Uses inside a call are judged before
    /// the call's own.
    pub(super) fn capability_uses(&self, uses: &[BoundUse]) -> HashSet<(u32, ParamId)> {
        let second: Vec<&BoundUse> = uses
            .iter()
            .filter(|u| self.env.second_class(self.tab.walk(&u.var)))
            .filter(|u| self.settled_use(&u.var).is_some())
            .collect();
        if second.is_empty() {
            return HashSet::new();
        }
        let mut errors: Vec<Span> = (self.out.iter())
            .filter(|d| d.severity == Severity::Error && !is_format(d.code))
            .map(|d| d.span)
            .collect();
        errors.sort_by_key(|s| s.start);
        let mut j = Judge {
            generic: uses.iter().map(|u| (u.of.node, &*u.of)).collect(),
            vars: (second.iter())
                .map(|u| ((u.of.node, u.param.clone()), &u.var))
                .collect(),
            verdicts: HashMap::new(),
            closures: (self.closures.iter())
                .filter(|(_, t)| self.env.second_class(self.tab.walk(t)))
                .map(|(n, _)| *n)
                .collect(),
            returns: HashMap::new(),
            errors,
            claimed: HashSet::new(),
            asks: Vec::new(),
            put_off: Vec::new(),
            memo: HashMap::new(),
            asked: HashMap::new(),
            partial: false,
            supposed: Vec::new(),
            fuel: FUEL,
        };
        let mut order: Vec<(u32, u32, &ParamId)> = second
            .iter()
            .map(|u| {
                (
                    self.ast.span(self.asker(u.of.node)).end,
                    u.of.node,
                    &u.param,
                )
            })
            .collect();
        order.sort_by_key(|(end, ..)| *end);
        for (_, node, p) in order {
            self.judge(&mut j, (node, p), 0);
            for k in std::mem::take(&mut j.put_off) {
                j.verdicts.remove(&k);
            }
        }
        let mut reported: HashSet<(u32, ParamId)> = (j.verdicts.into_iter())
            .filter(|(_, v)| *v == Verdict::Reported)
            .map(|(k, _)| k)
            .collect();
        // With no report in the file, what a use supposed was reported may
        // be reported nowhere.
        if reported.is_empty()
            && j.closures.is_empty()
            && !(self.out.iter()).any(|d| d.code == "capability-storage-forbidden")
        {
            reported.extend(j.supposed.into_iter().next());
        }
        reported
    }

    /// `t`, an expected type a value decided, with a bound variable at each
    /// second-class type it stores, so it does not read as written
    /// ([`Self::reported`]). `place` is the place `t` is the type of: what
    /// its declaration writes stays.
    pub(super) fn inferred_expect(&mut self, t: Ty, place: Option<u32>) -> Ty {
        let now = self.tab.resolve(&t);
        if self.env.second_class(&now) || !self.env.holds_second_class(&now) {
            return t;
        }
        self.mark_inferred(&t, place, &mut Vec::new())
    }

    fn mark_inferred(&mut self, t: &Ty, place: Option<u32>, at: &mut Vec<Step>) -> Ty {
        if at.len() > MAX_DEPTH {
            return t.clone();
        }
        let t = self.tab.shallow(t);
        if self.env.second_class(&t) {
            if place.is_some_and(|p| self.place_writes(p, at)) {
                return t;
            }
            let v = self.tab.fresh(Origin::Param);
            if let Ty::Var(x) = v {
                self.tab.bind(x, t);
                self.sc_marks.insert(x);
            }
            return v;
        }
        let mut part = |s: Step, t: &Ty| {
            at.push(s);
            let t = self.mark_inferred(t, place, at);
            at.pop();
            t
        };
        match &t {
            Ty::Named(d, ts) => Ty::Named(
                d.clone(),
                (ts.iter().enumerate())
                    .map(|(i, t)| part(Step::Arg(i), t))
                    .collect(),
            ),
            Ty::Tuple(ts) => Ty::Tuple(
                (ts.iter().enumerate())
                    .map(|(i, t)| part(Step::Elem(i), t))
                    .collect(),
            ),
            _ => t,
        }
    }

    /// Records, for each type variable of call result `result`, the one of
    /// expected type `e` it stands at.
    pub(super) fn expected_vars(&mut self, e: &Ty, result: &Ty, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        if let (Ty::Var(m), Ty::Var(v)) = (e, result) {
            self.sc_from.insert(*v, *m);
            return;
        }
        let parts = match (self.tab.shallow(e), result) {
            (Ty::Named(d, es), Ty::Named(r, rs)) if d == *r => (es, rs),
            (Ty::Tuple(es), Ty::Tuple(rs)) => (es, rs),
            _ => return,
        };
        for (e, r) in parts.0.iter().zip(parts.1) {
            self.expected_vars(e, r, depth + 1);
        }
    }

    /// Whether an expected type that had a capability from another value
    /// ([`Self::inferred_expect`]) decided type variable `v`, itself or
    /// through the calls `v`'s is an argument of.
    fn inferred(&self, mut v: u32) -> bool {
        for _ in 0..MAX_STEPS_DEEP {
            if self.sc_marks.contains(&v) {
                return true;
            }
            let Some(&from) = self.sc_from.get(&v) else {
                return false;
            };
            v = from;
        }
        false
    }

    /// Whether a declared type gives place `e` the capability at `path`: an
    /// annotated name's, or a field's, unless it comes through the type
    /// parameters of the record that has it.
    fn place_writes(&self, mut e: u32, path: &[Step]) -> bool {
        let mut path = path.to_vec();
        loop {
            match self.ast.kind(e) {
                Some(SyntaxKind::NameExpr) => {
                    return self
                        .written_name(e)
                        .is_some_and(|(t, _)| self.writes(&t, &path));
                }
                Some(SyntaxKind::FieldExpr) => match self.field_at(e, &path) {
                    (At::Stored, _) => return true,
                    (At::Param(..), Some((base, p))) => (e, path) = (base, p),
                    _ => return false,
                },
                _ => return false,
            }
        }
    }

    /// The call whose callee is `n`, or `n`, a function named as a value.
    fn asker(&self, n: u32) -> u32 {
        self.call_of(n).unwrap_or(n)
    }

    fn call_of(&self, n: u32) -> Option<u32> {
        let up = self.origins().parent(n)?;
        (self.ast.kind(up) == Some(SyntaxKind::CallExpr) && self.ast.nodes(up).next() == Some(n))
            .then_some(up)
    }

    /// Where declared type `t` leads at `path`. A capability is stored as a
    /// type argument or a tuple element, not as a function type's parameter
    /// or result.
    fn follow(&self, t: &Ty, path: &[Step]) -> At {
        let mut t = t.clone();
        for (i, s) in path.iter().enumerate() {
            match t {
                Ty::Param(p) => return At::Param(p, i),
                Ty::Unknown => return At::Unknown,
                _ => {}
            }
            if self.env.refinement_base(&t).is_some() {
                t = self.env.root(&t);
            }
            let next = match (t, *s) {
                (Ty::Named(_, ts), Step::Arg(i)) | (Ty::Tuple(ts), Step::Elem(i)) => {
                    ts.into_iter().nth(i)
                }
                (Ty::Fn(ps, _), Step::Param(i)) => ps.into_iter().nth(i).map(|(_, t)| t),
                (Ty::Fn(_, r), Step::Result) => Some(*r),
                _ => None,
            };
            match next {
                Some(n) => t = n,
                None => return At::Nothing,
            }
        }
        match t {
            Ty::Param(p) => At::Param(p, path.len()),
            Ty::Unknown => At::Unknown,
            t if matches!(path.last(), Some(Step::Arg(_) | Step::Elem(_)))
                && self.env.second_class(&t) =>
            {
                At::Stored
            }
            _ => At::Nothing,
        }
    }

    /// Whether written type `t` stores a capability at `path`.
    fn writes(&self, t: &Ty, path: &[Step]) -> bool {
        matches!(self.follow(t, path), At::Stored)
    }

    /// Whether written type `t`, at type node `n`, brought in the
    /// capability at `path`: it stores one there, or has an error and what
    /// it stores there is not known.
    fn brings(&self, j: &Judge<'_>, (t, n): (&Ty, u32), path: &[Step]) -> bool {
        match self.follow(t, path) {
            At::Stored => true,
            At::Unknown => j.error_in(self.ast.span(n)),
            _ => false,
        }
    }

    /// Whether the type of name or member access `e` is not known for an
    /// error that is reported: `e` or what it is a member of is an unknown
    /// name or member, or a name whose written type has an error.
    fn broken(&self, j: &Judge<'_>, mut e: u32) -> bool {
        while matches!(self.head_of(e), Some(Ty::Unknown)) {
            let at = match self.ast.kind(e) {
                Some(SyntaxKind::NameExpr) => {
                    return j.error_in(self.ast.span(e))
                        || (self.written_name(e))
                            .is_some_and(|(_, n)| j.error_in(self.ast.span(n)));
                }
                Some(SyntaxKind::FieldExpr) => self.ast.tokens(e).last(),
                Some(SyntaxKind::CallExpr | SyntaxKind::ParenExpr) => None,
                _ => return false,
            };
            if at.is_some_and(|t| j.error_in(self.ast.token_span(t))) {
                return true;
            }
            let Some(base) = self.ast.nodes(e).next() else {
                return false;
            };
            e = base;
        }
        false
    }

    /// [`Self::brings`] of the type written at type node `n`.
    fn annotated(&self, j: &Judge<'_>, n: u32, path: &[Step]) -> bool {
        self.brings(j, (&self.written_ty(n), n), path)
    }

    /// The type written at type node `n`.
    fn written_ty(&self, n: u32) -> Ty {
        let mut owner = n;
        while let Some(up) = self.origins().parent(owner) {
            owner = up;
            if self.ast.kind(up).is_some_and(has_type_params) {
                break;
            }
        }
        self.env.lower(&self.env.param_scope(self.unit, owner), n)
    }

    /// The annotation of a `let`, `var` or parameter.
    fn annotation(&self, n: u32) -> Option<u32> {
        self.ast
            .nodes(n)
            .find(|&k| self.ast.kind(k).is_some_and(SyntaxKind::is_type))
    }

    /// The type name `e` is declared with, when its declaration writes one,
    /// and the node that writes it. `self` has none: its type's arguments
    /// are its owner's parameters, never a capability.
    fn written_name(&self, e: u32) -> Option<(Ty, u32)> {
        let id = self.res.locals.get(&e)?;
        let b = self.origins().binder(*id)?;
        let writes = match self.ast.kind(b)? {
            SyntaxKind::Param | SyntaxKind::IsPat | SyntaxKind::VarStmt | SyntaxKind::LamParam => b,
            SyntaxKind::BindPat => (self.origins().parent(b))
                .filter(|&up| self.ast.kind(up) == Some(SyntaxKind::LetStmt))?,
            _ => return None,
        };
        let n = self.annotation(writes)?;
        Some((self.bindings.get(id)?.clone(), n))
    }

    /// The type of node `e` when no part of it was inferred.
    fn declared_ty(&self, e: u32) -> Option<Ty> {
        let (_, t) = self.node_tys.get(*self.node_ty_at.get(&e)?)?;
        (!capture::has_var(t, 0)).then(|| t.clone())
    }

    /// The type of node `e`, its head alone settled: which type it is, and
    /// nothing of its arguments, which the asking call may have decided.
    fn head_of(&self, e: u32) -> Option<&Ty> {
        let (_, t) = self.node_tys.get(*self.node_ty_at.get(&e)?)?;
        Some(self.tab.walk(t))
    }

    /// Where field `e` leads at `path`: its declared type, and where it runs
    /// into a type parameter of its record, the base and the path there.
    fn field_at(&self, e: u32, path: &[Step]) -> (At, Option<(u32, Vec<Step>)>) {
        let nothing = (At::Nothing, None);
        if !self.facts.fields.contains(&e) {
            return nothing;
        }
        let (Some(base), Some(name)) = (self.ast.nodes(e).next(), self.ast.tokens(e).last()) else {
            return nothing;
        };
        let Some(Ty::Named(d, args)) = self.head_of(base) else {
            return nothing;
        };
        let at = (self
            .record_fields(d.clone(), args.len())
            .get(self.ast.text(name)))
        .map_or(At::Nothing, |t| self.follow(t, path));
        match at {
            At::Param(p, used) => {
                let rest = path.get(used..).unwrap_or_default();
                let to = under(&[Step::Arg(p.index)], rest);
                (At::Param(p, used), Some((base, to)))
            }
            at => (at, None),
        }
    }

    /// The type each field of record `d` declares, type argument *i* of its
    /// `args` as a parameter of index *i*. Kept: a record is read once.
    fn record_fields(&self, d: Def, args: usize) -> Rc<HashMap<String, Ty>> {
        if let Some(f) = self.record_fields.borrow().get(&d) {
            return Rc::clone(f);
        }
        let own = |index| ParamId {
            unit: usize::MAX,
            owner: 0,
            index,
            name: Rc::from(""),
        };
        let record = Ty::Named(d.clone(), (0..args).map(|i| Ty::Param(own(i))).collect());
        let fields = self.env.fields(&self.env.root(&record));
        let fields: Rc<HashMap<String, Ty>> = Rc::new(fields.into_iter().flatten().collect());
        (self.record_fields.borrow_mut()).insert(d, Rc::clone(&fields));
        fields
    }

    /// Judges type argument `p` of the use at callee `node`, once.
    fn judge(&self, j: &mut Judge<'_>, (node, p): (u32, &ParamId), depth: usize) -> Verdict {
        let key = (node, p.clone());
        if let Some(&v) = j.verdicts.get(&key) {
            j.partial |= v == Verdict::Open;
            return v;
        }
        let (Some(&var), Some(&u)) = (j.vars.get(&key), j.generic.get(&node)) else {
            return Verdict::Excused;
        };
        j.verdicts.insert(key.clone(), Verdict::Open);
        let outer = (j.partial, std::mem::take(&mut j.asks));
        j.partial = false;
        let v = if self.sc_written.contains(&u.span) && u.list_gives(p) {
            Verdict::Written
        } else if matches!(var, Ty::Var(v) if self.inferred(*v)) && !self.supplied(u, p) {
            j.supposed.push(key.clone());
            Verdict::Excused
        } else if matches!(var, Ty::Var(v) if self.sc_vars.contains(v))
            || self.brought(j, u, p, &[], (self.asker(node), depth))
        {
            Verdict::Excused
        } else {
            Verdict::Reported
        };
        let partial = std::mem::replace(&mut j.partial, outer.0);
        let asks = std::mem::replace(&mut j.asks, outer.1);
        // Asked for ahead of its turn, a report that hangs on what is still
        // open may be an earlier use's.
        if v == Verdict::Reported && partial && depth > 0 {
            j.partial = true;
            j.put_off.push(key);
            return Verdict::Open;
        }
        if v == Verdict::Reported {
            j.claimed.extend(asks);
        }
        // The verdict stands, whatever it was worked out from.
        j.verdicts.insert(key, v);
        j.asked.clear();
        v
    }

    /// Whether an argument of `u` supplies a capability that `u`'s parameter
    /// `p` stands for: it is one, or it is a function that returns one.
    fn supplied(&self, u: &GenericUse, p: &ParamId) -> bool {
        self.given(u).into_iter().any(|(e, t)| {
            let mut at = Vec::new();
            positions(t, p, &mut Vec::new(), &mut at);
            at.iter().any(|path| match path.last() {
                None => (self.head_of(e)).is_none_or(|t| self.env.second_class(t)),
                Some(s) => *s == Step::Result,
            })
        })
    }

    /// The receiver and the arguments of `u`, each with the type `u`
    /// declares for it.
    fn given<'u>(&self, u: &'u GenericUse) -> Vec<(u32, &'u Ty)> {
        let recv = (self.ast.nodes(u.node).next()).zip(u.on.as_ref());
        let call = self.call_of(u.node);
        (recv.into_iter())
            .chain(call.into_iter().flat_map(|c| self.arguments(u, c)))
            .collect()
    }

    /// Whether a value given to `u`, its receiver or an argument, brought
    /// in the capability at `rest` of what `u`'s parameter `q` stands for.
    /// `from` is the asking call, and how deep the question is.
    fn brought(
        &self,
        j: &mut Judge<'_>,
        u: &GenericUse,
        q: &ParamId,
        rest: &[Step],
        from: (u32, usize),
    ) -> bool {
        self.given(u).into_iter().any(|(e, t)| {
            let mut at = Vec::new();
            positions(t, q, &mut Vec::new(), &mut at);
            // At no step in, the argument is the capability itself.
            (at.iter().map(|p| under(p, rest))).any(|p| !p.is_empty() && self.has(j, e, &p, from))
        })
    }

    /// The arguments of `call`, a call of `u`, each with the type `u`
    /// declares for it: a record update's base has the record's.
    fn arguments<'u>(&self, u: &'u GenericUse, call: u32) -> Vec<(u32, &'u Ty)> {
        let ast = &self.ast;
        let params = u.decl.params();
        let mut positional = params.iter().filter(|(_, _, labeled)| !labeled);
        (ast.node_of(call, SyntaxKind::ArgList).into_iter())
            .flat_map(|l| ast.nodes(l))
            .filter_map(|a| {
                let t = if update::is_rest(ast, a) {
                    u.decl.result()
                } else if let Some(l) = arg_label(ast, a) {
                    params.iter().find(|(name, ..)| *name == l)?.1
                } else {
                    positional.next()?.1
                };
                Some((ast.nodes(a).last()?, t))
            })
            .collect()
    }

    /// Whether something in value `e` reported the capability at `path` of
    /// its type. `false` where the value is not followed: that costs a
    /// second report, and hides none.
    fn has(&self, j: &mut Judge<'_>, e: u32, path: &[Step], (asker, depth): (u32, usize)) -> bool {
        if depth > MAX_STEPS_DEEP || j.fuel == 0 {
            j.partial = true;
            return false;
        }
        j.fuel -= 1;
        let stands = (e, path.to_vec());
        if let Some(&known) = j.memo.get(&stands) {
            return known;
        }
        let key = (e, path.to_vec(), asker);
        if let Some(&known) = j.asked.get(&key) {
            j.partial = true;
            return known;
        }
        j.fuel = j.fuel.saturating_sub(WORK - 1);
        let outer = std::mem::replace(&mut j.partial, false);
        let found = self.has_at(j, e, path, (asker, depth + 1));
        if j.partial {
            j.asked.insert(key, found);
        } else {
            j.memo.insert(stands, found);
        }
        j.partial |= outer;
        found
    }

    fn has_at(&self, j: &mut Judge<'_>, e: u32, path: &[Step], from: (u32, usize)) -> bool {
        let ast = self.ast;
        let Some((&step, rest)) = path.split_first() else {
            return false;
        };
        let Some(kind) = ast.kind(e) else {
            return false;
        };
        match kind {
            SyntaxKind::ParenExpr | SyntaxKind::ExprStmt => {
                (ast.nodes(e).next()).is_some_and(|k| self.has(j, k, path, from))
            }
            SyntaxKind::Block | SyntaxKind::MatchArm => (ast.nodes(e).last())
                .filter(|&k| is_value(ast.kind(k)))
                .is_some_and(|k| self.has(j, k, path, from)),
            SyntaxKind::IfExpr => (ast.nodes(e).skip(1)).any(|k| self.has(j, k, path, from)),
            SyntaxKind::MatchExpr => (ast.nodes(e))
                .filter(|&k| ast.kind(k) == Some(SyntaxKind::MatchArm))
                .any(|k| self.has(j, k, path, from)),
            // A `select` is a `Result` of its bodies' value.
            SyntaxKind::SelectExpr => {
                step == Step::Arg(0)
                    && (ast.nodes(e))
                        .filter_map(|k| arm_parts(&ast, k).body)
                        .any(|k| self.has(j, k, rest, from))
            }
            SyntaxKind::TryExpr => (ast.nodes(e).next())
                .is_some_and(|k| self.has(j, k, &under(&[Step::Arg(0)], path), from)),
            SyntaxKind::TupleExpr | SyntaxKind::ListExpr => {
                let list = kind == SyntaxKind::ListExpr;
                (ast.nodes(e).enumerate())
                    .filter(|&(i, _)| step == if list { Step::Arg(0) } else { Step::Elem(i) })
                    .any(|(_, k)| {
                        if rest.is_empty() {
                            self.stored_elements.contains(&k) || self.broken(j, k)
                        } else {
                            self.has(j, k, rest, from)
                        }
                    })
            }
            SyntaxKind::CallExpr => (ast.nodes(e).next())
                .is_some_and(|c| self.has(j, c, &under(&[Step::Result], path), from)),
            SyntaxKind::Lambda => self.closure_has(j, e, (step, rest), from),
            SyntaxKind::NameExpr | SyntaxKind::FieldExpr => self.named_has(j, e, path, from),
            _ => false,
        }
    }

    /// [`Self::has`] of closure `e`: what its written types store, what
    /// [`Self::closure_results`] reports, and what it returns.
    fn closure_has(
        &self,
        j: &mut Judge<'_>,
        e: u32,
        (step, rest): (Step, &[Step]),
        from: (u32, usize),
    ) -> bool {
        match step {
            Step::Result if rest.is_empty() => j.closures.contains(&e),
            Step::Result => {
                result_type(&self.ast, e).is_some_and(|t| self.annotated(j, t, rest))
                    || (self.returned(j, e).iter()).any(|&k| self.has(j, k, rest, from))
            }
            Step::Param(i) => (self.ast.node_of(e, SyntaxKind::LamParamList))
                .and_then(|l| self.ast.nodes(l).nth(i))
                .and_then(|p| self.annotation(p))
                .is_some_and(|t| self.annotated(j, t, rest)),
            Step::Arg(_) | Step::Elem(_) => false,
        }
    }

    /// The values closure `e` returns: its body, and each `return`'s that
    /// is not a closure's inside it.
    fn returned(&self, j: &mut Judge<'_>, e: u32) -> Rc<Vec<u32>> {
        if let Some(r) = j.returns.get(&e) {
            return Rc::clone(r);
        }
        let ast = self.ast;
        let body = ast.nodes(e).last().filter(|&b| is_value(ast.kind(b)));
        let mut out: Vec<u32> = body.into_iter().collect();
        let mut work = out.clone();
        while let Some(n) = work.pop() {
            match ast.kind(n) {
                Some(SyntaxKind::Lambda) => continue,
                Some(SyntaxKind::ReturnStmt) => out.extend(ast.nodes(n).next()),
                _ => {}
            }
            work.extend(ast.nodes(n));
        }
        let out = Rc::new(out);
        j.returns.insert(e, Rc::clone(&out));
        out
    }

    /// [`Self::has`] of a name or a member access: a local, a field, or a
    /// function, constructor or constant, whose type its declaration gives.
    fn named_has(&self, j: &mut Judge<'_>, e: u32, path: &[Step], from: (u32, usize)) -> bool {
        if let Some(&u) = j.generic.get(&e) {
            let d = &u.decl;
            let (at, skip) = match path.split_first() {
                _ if d.is_value() => (self.follow(d.result(), path), 0),
                Some((Step::Result, rest)) => (self.follow(d.result(), rest), 1),
                Some((Step::Param(i), rest)) => match d.params().get(*i) {
                    Some((_, t, _)) => (self.follow(t, rest), 1),
                    None => return false,
                },
                _ => return false,
            };
            return match at {
                At::Stored => true,
                At::Param(q, used) => {
                    let rest = path.get(skip + used..).unwrap_or_default();
                    (rest.is_empty() && self.is_reported(j, (e, &q), from.1))
                        || self.brought(j, u, &q, rest, from)
                }
                At::Unknown | At::Nothing => false,
            };
        }
        if self.broken(j, e) {
            return true;
        }
        if let Some((t, n)) = self.written_name(e) {
            return self.brings(j, (&t, n), path);
        }
        if let Some(id) = self.res.locals.get(&e) {
            return (self.origins().binder(*id)).is_some_and(|b| self.binder_has(j, b, path, from));
        }
        if self.facts.fields.contains(&e) {
            return match self.field_at(e, path) {
                (At::Stored, _) => true,
                (_, Some((base, p))) => self.has(j, base, &p, from),
                _ => false,
            };
        }
        let declared = self.facts.items.contains_key(&e)
            || self.facts.std.contains_key(&e)
            || self.facts.ctors.contains_key(&e);
        declared && (self.declared_ty(e)).is_some_and(|t| self.writes(&t, path))
    }

    /// Whether the use at callee `node` has a report for its type argument
    /// `q`.
    fn is_reported(&self, j: &mut Judge<'_>, use_of: (u32, &ParamId), depth: usize) -> bool {
        matches!(
            self.judge(j, use_of, depth),
            Verdict::Reported | Verdict::Written
        )
    }

    /// [`Self::has`] of a name bound at `b`, with no type written for the
    /// name itself: of the part of the value its pattern takes.
    fn binder_has(&self, j: &mut Judge<'_>, b: u32, path: &[Step], from: (u32, usize)) -> bool {
        let ast = self.ast;
        let mut path = path.to_vec();
        let (mut below, mut at) = (b, b);
        loop {
            let Some(kind) = ast.kind(at) else {
                return false;
            };
            match kind {
                SyntaxKind::BindPat | SyntaxKind::SubPatList | SyntaxKind::FieldPat => {}
                SyntaxKind::TuplePat => {
                    let Some(i) = ast.nodes(at).position(|k| k == below) else {
                        return false;
                    };
                    path.insert(0, Step::Elem(i));
                }
                SyntaxKind::CtorPat => match self.matched_at(at, b, &path) {
                    Ok(p) => path = p,
                    Err(stored) => return stored,
                },
                SyntaxKind::LamParam => return self.parameter_has(j, at, &path, from),
                SyntaxKind::LetStmt
                | SyntaxKind::VarStmt
                | SyntaxKind::GuardStmt
                | SyntaxKind::WhileLetStmt => {
                    if let Some(t) = self.annotation(at) {
                        return self.annotated(j, t, &path);
                    }
                    return self.scrutinee_has(j, at, &path, from);
                }
                // The error of a guard's `Result`.
                SyntaxKind::GuardElse => {
                    let guard = self.origins().parent(at);
                    path.insert(0, Step::Arg(1));
                    return guard.is_some_and(|g| self.scrutinee_has(j, g, &path, from));
                }
                SyntaxKind::MatchArm => {
                    let of = self.origins().parent(at);
                    return of.is_some_and(|m| self.scrutinee_has(j, m, &path, from));
                }
                SyntaxKind::ForStmt => {
                    let Some(path) = self.element_path(at, &path) else {
                        return false;
                    };
                    return self.scrutinee_has(j, at, &path, from);
                }
                SyntaxKind::SelectArm => {
                    path.insert(0, Step::Arg(0));
                    let op = arm_parts(&ast, at).op;
                    return op.is_some_and(|op| self.has(j, op, &path, from));
                }
                _ => return false,
            }
            let Some(up) = self.origins().parent(at) else {
                return false;
            };
            (below, at) = (at, up);
        }
    }

    /// [`Self::has`] of the value that statement or `match` `n` takes apart:
    /// its first expression.
    fn scrutinee_has(&self, j: &mut Judge<'_>, n: u32, path: &[Step], from: (u32, usize)) -> bool {
        (self.ast.nodes(n))
            .find(|&k| self.ast.kind(k).is_some_and(is_expr))
            .is_some_and(|k| self.has(j, k, path, from))
    }

    /// The path in the value constructor pattern `p` matches of `path` in
    /// the field that holds binder `b`, or whether the field's declared type
    /// stores a capability there.
    fn matched_at(&self, p: u32, b: u32, path: &[Step]) -> Result<Vec<Step>, bool> {
        let (_, c) = self.pattern_ctor(p).ok_or(false)?;
        let list = self.ast.node_of(p, SyntaxKind::SubPatList).ok_or(false)?;
        let inside = self.ast.span(b);
        let sub = (self.ast.nodes(list))
            .find(|&s| {
                let s = self.ast.span(s);
                s.start <= inside.start && inside.end <= s.end
            })
            .ok_or(false)?;
        let field = match &*c.fields {
            [only] => Some(only),
            fields => (self.ast.lower(sub))
                .map(|t| self.ast.text(t))
                .and_then(|l| fields.iter().find(|(f, _)| f == l)),
        };
        let (_, t) = field.ok_or(false)?;
        match self.follow(t, path) {
            At::Stored => Err(true),
            At::Unknown | At::Nothing => Err(false),
            At::Param(q, used) => {
                let mut at = Vec::new();
                positions(&c.owner, &q, &mut Vec::new(), &mut at);
                let of = at.first().ok_or(false)?;
                Ok(under(of, path.get(used..).unwrap_or_default()))
            }
        }
    }

    /// The path in the sequence `for` loop `n` walks of `path` in its
    /// element: a `Map`'s is a pair of its arguments.
    fn element_path(&self, n: u32, path: &[Step]) -> Option<Vec<Step>> {
        let seq = (self.ast.nodes(n)).find(|&k| self.ast.kind(k).is_some_and(is_expr))?;
        let Ty::Named(Def::Prelude(head), _) = self.env.root(self.head_of(seq)?) else {
            return None;
        };
        match (head, path.split_first()?) {
            ("List" | "Set" | "Seq", _) => Some(under(&[Step::Arg(0)], path)),
            ("Map", (Step::Elem(i), rest)) => Some(under(&[Step::Arg(*i)], rest)),
            _ => None,
        }
    }

    /// [`Self::has`] of closure parameter `p`, whose type what the closure
    /// is given to decides. When that is a call, it is the one asking from
    /// here on; one inside the asking call says nothing, since the asking
    /// call may have typed it.
    fn parameter_has(
        &self,
        j: &mut Judge<'_>,
        p: u32,
        path: &[Step],
        (asker, depth): (u32, usize),
    ) -> bool {
        j.partial = true;
        let up = |n: u32| self.origins().parent(n);
        let Some((list, lambda)) = up(p).and_then(|l| Some((l, up(l)?))) else {
            return false;
        };
        let (outer, inner) = (self.ast.span(asker), self.ast.span(lambda));
        if outer.start <= inner.start && inner.end <= outer.end {
            return false;
        }
        let Some(i) = self.ast.nodes(list).position(|k| k == p) else {
            return false;
        };
        self.expected_has(j, lambda, under(&[Step::Param(i)], path), depth)
    }

    /// Whether the capability at `path` of the type expected of value `e`
    /// has a report: what a closure's parameter takes its type from.
    fn expected_has(
        &self,
        j: &mut Judge<'_>,
        mut e: u32,
        mut path: Vec<Step>,
        depth: usize,
    ) -> bool {
        let ast = self.ast;
        while let Some(up) = self.origins().parent(e) {
            let Some(kind) = ast.kind(up) else {
                return false;
            };
            let last = ast.nodes(up).last() == Some(e);
            match kind {
                SyntaxKind::ParenExpr | SyntaxKind::ExprStmt | SyntaxKind::Arg => {}
                SyntaxKind::Block | SyntaxKind::MatchArm if last => {}
                SyntaxKind::IfExpr if ast.nodes(up).next() != Some(e) => {}
                SyntaxKind::MatchExpr if ast.kind(e) == Some(SyntaxKind::MatchArm) => {}
                SyntaxKind::SelectArm | SyntaxKind::SelectElse
                    if arm_parts(&ast, up).body == Some(e) => {}
                SyntaxKind::SelectExpr => path.insert(0, Step::Arg(0)),
                SyntaxKind::ListExpr => path.insert(0, Step::Arg(0)),
                SyntaxKind::TupleExpr => {
                    let Some(i) = ast.nodes(up).position(|k| k == e) else {
                        return false;
                    };
                    path.insert(0, Step::Elem(i));
                }
                SyntaxKind::LetStmt | SyntaxKind::VarStmt => {
                    return (self.annotation(up)).is_some_and(|t| self.annotated(j, t, &path));
                }
                SyntaxKind::ReturnStmt | SyntaxKind::Lambda | SyntaxKind::FnDecl => {
                    let mut f = up;
                    while !matches!(ast.kind(f), Some(SyntaxKind::Lambda | SyntaxKind::FnDecl)) {
                        let Some(next) = self.origins().parent(f) else {
                            return false;
                        };
                        f = next;
                    }
                    if let Some(t) = result_type(&ast, f) {
                        return self.annotated(j, t, &path);
                    }
                    path.insert(0, Step::Result);
                    e = f;
                    continue;
                }
                SyntaxKind::ArgList => {
                    let call = self.origins().parent(up);
                    return call.is_some_and(|c| self.argument_has(j, (c, up, e), &path, depth));
                }
                _ => return false,
            }
            e = up;
        }
        false
    }

    /// [`Self::expected_has`] of argument `a` in `list`, `call`'s: the type
    /// the callee declares for it.
    fn argument_has(
        &self,
        j: &mut Judge<'_>,
        (call, list, a): (u32, u32, u32),
        path: &[Step],
        depth: usize,
    ) -> bool {
        let ast = self.ast;
        let Some(callee) = ast.nodes(call).next() else {
            return false;
        };
        if let Some(&u) = j.generic.get(&callee) {
            let value = ast.nodes(a).last();
            let given = self.arguments(u, call);
            let Some((_, t)) = given.into_iter().find(|(e, _)| Some(*e) == value) else {
                return false;
            };
            return match self.follow(t, path) {
                At::Stored => true,
                // The type argument is the capability: it is judged itself.
                At::Param(_, used) if used == path.len() => true,
                At::Param(q, used) => {
                    let rest = path.get(used..).unwrap_or_default();
                    let place = (callee, q.clone(), rest.to_vec());
                    if j.claimed.contains(&place) {
                        return true;
                    }
                    let found = self.brought(j, u, &q, rest, (call, depth));
                    if !found {
                        j.asks.push(place);
                    }
                    found
                }
                At::Unknown | At::Nothing => false,
            };
        }
        // With no base, a call gives every parameter, in order.
        if ast.nodes(list).any(|k| update::is_rest(&ast, k)) {
            return false;
        }
        let Some(i) = ast.nodes(list).position(|k| k == a) else {
            return false;
        };
        self.has(j, callee, &under(&[Step::Param(i)], path), (call, depth))
    }
}

/// Whether a node of kind `k` ending a block or an arm is its value.
fn is_value(k: Option<SyntaxKind>) -> bool {
    k.is_some_and(|k| k == SyntaxKind::ExprStmt || is_expr(k))
}

#[cfg(test)]
mod tests {
    const HEAD: &str = "module app\n\nfn same<T>(a: List<T>) -> List<T> { a }\n\nfn back<T>(x: T, f: fn(List<T>) -> List<T>) -> Int { 1 }\n\nfn count<U>(u: U, f: fn(U) -> Int) -> Int { 1 }\n\nfn both<T>(a: List<List<T>>, b: List<T>) -> Int { 1 }\n\n";

    /// The line in `body` of each `capability-storage-forbidden` a file
    /// with it gets.
    fn stored(body: &str) -> Vec<usize> {
        let src = format!("{HEAD}{body}");
        let line = |at: u32| {
            let before = src.get(HEAD.len()..at as usize).unwrap_or_default();
            before.matches('\n').count() + 1
        };
        let report = crate::check_package(crate::PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.clone().into_bytes())],
        });
        (report.files.iter())
            .flat_map(|f| &f.diagnostics)
            .filter(|d| d.code == "capability-storage-forbidden")
            .map(|d| line(d.span.start))
            .collect()
    }

    /// Every answer in the closure depends on the asking call, so each is
    /// followed from its own call: the first past the cap is reported, never
    /// left out, and the test's stack holds.
    #[test]
    fn a_chain_past_the_cap_is_still_reported() {
        let lets: String = (1..2000)
            .map(|i| format!("    let a{i} = same(a{})\n", i - 1))
            .collect();
        let body = format!(
            "fn f(io: Io) -> Int {{\n  back(io, fn(a0) {{\n{lets}    return a1999\n  }})\n}}\n"
        );
        // `a0` is three values, a name, its call and the callee, further from
        // each `let` than from the one before, and none from the first.
        let first = super::MAX_STEPS_DEEP / 3 + 2;
        assert_eq!(stored(&body), [2 + first]);
    }

    /// A nest as deep as the parser takes has its one report where the
    /// capability came in.
    #[test]
    fn a_deep_nest_has_one_report() {
        let nest = format!("{}xs{}", "same(".repeat(200), ")".repeat(200));
        let body = format!("fn f(io: Io) -> Int {{\n  back(io, fn(xs) {{ {nest} }})\n}}\n");
        assert_eq!(stored(&body), [2]);
    }

    /// Known answers are cheap: many calls given one wide list have the
    /// written type's report alone.
    #[test]
    fn many_calls_given_a_wide_list_have_one_report() {
        let wide = "[], ".repeat(1000);
        let lets: String = (0..1500)
            .map(|i| format!("    let n{i} = both(w, [])\n"))
            .collect();
        let body = format!(
            "fn run(f: fn(List<Io>) -> Int) -> Int {{ 1 }}\n\nfn f() -> Int {{\n  run(fn(xs) {{\n    let w = [{wide}xs]\n{lets}    return 1\n  }})\n}}\n"
        );
        assert_eq!(stored(&body).len(), 1);
    }

    /// With no fuel left a call that `cs` excused is reported: running out
    /// adds reports and hides none.
    #[test]
    fn a_call_judged_without_fuel_is_reported() {
        let wide = "xs, ".repeat(2000);
        let calls = 600;
        let lets: String = (0..calls)
            .map(|i| format!("    let n{i} = both(w, cs)\n"))
            .collect();
        let body = format!(
            "fn f(cs: List<Io>) -> Int {{\n  count([], fn(xs) {{\n    let w = [{wide}xs]\n{lets}    return 1\n  }})\n}}\n"
        );
        let lines = stored(&body);
        assert_eq!(lines.first(), Some(&1), "the written type");
        assert!(lines.len() > 1, "no call ran out of fuel");
        assert!(!lines.contains(&4), "the first call had fuel");
    }
}
