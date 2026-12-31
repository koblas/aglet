//! Joins inside type arguments (DOC-SPEC 4, subtyping rules 1 to 3;
//! DOC-SPEC 6; decisions RC-8, RC-8c, RC-8d; design note 295).
//!
//! A join with no expected type (an `if`, a `match`, a list literal, an
//! argument join) is pointwise over the values built at the join: list and
//! tuple literals, and calls that hold an unbounded type parameter bare
//! (*containers*). Any other value fixes every position under it. A later
//! value is typed against the first one's type with a fresh variable at
//! each position the first fills down to a leaf ([`Walk::join_expect`]);
//! the join's type is then [`Walk::join_at`] over the values.

use super::{ArgJoin, Callee, Ctor, Expect, Frame, Sig, Walk, occurs, prelude_ctor};
use crate::syntax::arm_parts;
use crate::types::ty::{Def, MAX_DEPTH, Origin, ParamId, Ty, any_sub};
use agl_syntax::{SyntaxKind, TokenKind};
use std::collections::{HashMap, HashSet};

/// A container's children, recorded as its frame closes.
pub(super) enum Site {
    /// The values filling each type-argument position of its type.
    Slots(Vec<Vec<(u32, Ty)>>),
    /// A container call's: the values filling each position, its callee
    /// node, and the type parameter at each position.
    Call(Vec<Vec<(u32, Ty)>>, u32, Vec<ParamId>),
    /// An `if`'s or `match`'s branches: a container when each live one is.
    Branches(Vec<(u32, Ty)>),
}

/// How a container call's arguments fill its result: its callee node, and
/// for each position the type parameter there and the arguments at it.
pub(super) struct CallPlan {
    callee: u32,
    slots: Vec<(ParamId, Vec<u32>)>,
}

/// What of a call's argument is typed after the call's joins settle
/// ([`Walk::deferred_leaves`]).
pub(super) enum Deferred {
    /// The argument itself, an unannotated lambda.
    Whole,
    /// The unannotated lambdas it is built around, in source order.
    Leaves(Vec<u32>),
    /// Nothing.
    None,
}

/// One value at a position of a join.
#[derive(Clone)]
enum Val {
    /// An expression at the position, and its type.
    Expr(u32, Ty),
    /// A position of value `origin`, of type `whole`, that is not built at
    /// the join: the position's type is fixed to `ty`. `want` says what
    /// `origin` should have been when another fixed type is the join's.
    Fixed {
        ty: Ty,
        origin: u32,
        whole: Ty,
        want: Want,
    },
}

/// Where a fixed value's position sits in what it was typed against.
#[derive(Clone)]
enum Want {
    /// Type argument `i` of the value's own type.
    Index(usize),
    /// Each occurrence of variable `var` in parameter type `param`.
    Param(Ty, u32),
}

impl Walk<'_, '_> {
    /// Records the children of a list, tuple, `if` or `match` node `n` of
    /// kind `kind`, typed as `kids`, for a join that holds it.
    pub(super) fn record_site(
        &mut self,
        n: u32,
        kind: SyntaxKind,
        kids: &[(u32, Ty)],
        has_else: bool,
    ) {
        let site = match kind {
            SyntaxKind::ListExpr => Site::Slots(vec![kids.to_vec()]),
            SyntaxKind::TupleExpr => Site::Slots(kids.iter().map(|k| vec![k.clone()]).collect()),
            SyntaxKind::IfExpr if has_else => {
                Site::Branches(kids.get(1..).unwrap_or_default().to_vec())
            }
            SyntaxKind::MatchExpr => Site::Branches(kids.get(1..).unwrap_or_default().to_vec()),
            _ => return,
        };
        self.sites.insert(n, site);
    }

    /// Plans the call `call`, of callee `callee` written at `callee_node`,
    /// whose argument list `list` passes arguments `args` to parameters of
    /// types `expects`, as a container: each type argument of its result
    /// is one of its own type parameters, unbounded, held bare by every
    /// parameter that mentions it, with no type arguments written. Each
    /// position is filled by the arguments at that parameter.
    pub(super) fn plan_call_site(
        &mut self,
        (call, callee_node, list): (u32, u32, u32),
        callee: &Callee,
        args: &[u32],
        expects: &HashMap<u32, Ty>,
    ) {
        if self.ast.node_of(call, SyntaxKind::TypeArgs).is_some() {
            return;
        }
        let (Ty::Named(_, slots) | Ty::Tuple(slots)) = &callee.result else {
            return;
        };
        let Some(targs) = self.facts.targs.get(&callee_node) else {
            return;
        };
        let params: Vec<&Ty> = callee.params.iter().map(|p| &p.ty).collect();
        let own = |s: &Ty| match s {
            Ty::Var(_) => targs.iter().find(|(_, t)| t == s).map(|(p, _)| p.clone()),
            _ => None,
        };
        let Some(own) = self.container_params(&callee.result, &params, own) else {
            return;
        };
        let mut plan = CallPlan {
            callee: callee_node,
            slots: Vec::new(),
        };
        for (slot, p) in slots.iter().zip(own) {
            // A position a receiver already decided, as `xs.slice(…)`'s,
            // is not filled by the arguments; one a join's template holds
            // open still is.
            let decided = self.tab.resolve(slot);
            let mut open = Vec::new();
            self.tab.free_vars(&decided, &mut open);
            if !matches!(decided, Ty::Var(_)) && !open.iter().any(|v| self.join_vars.contains(v)) {
                return;
            }
            let at = args
                .iter()
                .copied()
                .filter(|a| expects.get(a) == Some(slot))
                .collect();
            plan.slots.push((p, at));
        }
        self.call_plans.insert(list, plan);
    }

    /// The type parameter at each type-argument position of `result`, when
    /// a callee of that result and of parameter types `params` is a
    /// container (decisions RC-8c, RC-8k): each position holds one of the
    /// callee's own type parameters, as `own` names it, unbounded and held
    /// bare by every parameter that mentions it. Shared by a call's typing
    /// (instantiated types) and [`Self::deferred_leaves`] (declared types).
    fn container_params(
        &self,
        result: &Ty,
        params: &[&Ty],
        own: impl Fn(&Ty) -> Option<ParamId>,
    ) -> Option<Vec<ParamId>> {
        let (Ty::Named(_, slots) | Ty::Tuple(slots)) = result else {
            return None;
        };
        slots
            .iter()
            .map(|slot| {
                let p = own(slot)?;
                let bare = params
                    .iter()
                    .all(|t| *t == slot || !any_sub(t, 0, &|s, _| s == slot));
                (bare && self.env.bounds(&p).is_empty()).then_some(p)
            })
            .collect()
    }

    /// Records the call whose argument list `list` closed with arguments
    /// `kids` as a container, when [`Self::plan_call_site`] planned it.
    pub(super) fn close_call_site(&mut self, list: u32, kids: &[(u32, Ty)]) {
        let Some(plan) = self.call_plans.remove(&list) else {
            return;
        };
        let Some(call) = self.frames.last().map(|f| f.node) else {
            return;
        };
        let (params, slots) = plan
            .slots
            .into_iter()
            .map(|(p, args)| {
                let at = kids
                    .iter()
                    .filter(|(n, _)| args.contains(n))
                    .cloned()
                    .collect();
                (p, at)
            })
            .unzip();
        self.sites
            .insert(call, Site::Call(slots, plan.callee, params));
    }

    /// Re-records the value `n` of a join, built at it, at the join's type
    /// `t` (decision RC-8f): a container call's type arguments at its
    /// result's positions become `t`'s, and its children are re-recorded at
    /// them; an `if`'s or `match`'s live branches at `t`. A leaf keeps its
    /// own type.
    pub(super) fn rerecord(&mut self, n: u32, t: &Ty, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let t = self.tab.resolve(t);
        let (Ty::Named(_, args) | Ty::Tuple(args)) = &t else {
            return;
        };
        let (slots, call) = match self.sites.get(&self.tail_value(n)) {
            Some(Site::Slots(s)) => (s.clone(), None),
            Some(Site::Call(s, callee, params)) => (s.clone(), Some((*callee, params.clone()))),
            Some(Site::Branches(bs)) => {
                let bs = bs.clone();
                for (b, bt) in bs {
                    if !matches!(self.tab.resolve(&bt), Ty::Never) {
                        self.rerecord(b, &t, depth + 1);
                    }
                }
                return;
            }
            None => return,
        };
        // A value that does not fit its join, as a triple where a pair is
        // meant (E0200 at it), keeps its own type.
        if slots.len() != args.len() {
            return;
        }
        if let Some((callee, params)) = call {
            if let Some(targs) = self.facts.targs.get_mut(&callee) {
                for (p, a) in params.iter().zip(args) {
                    if let Some(entry) = targs.iter_mut().find(|(q, _)| q == p) {
                        entry.1 = a.clone();
                    }
                }
            }
            if let Some(owner) = self.facts.ctors.get_mut(&callee) {
                *owner = t.clone();
            }
        }
        for (kids, a) in slots.into_iter().zip(args) {
            for (k, _) in kids {
                self.rerecord(k, a, depth + 1);
            }
        }
    }

    /// The children filling each position of container `n`'s type, looking
    /// through blocks, parentheses and the branches of an `if` or `match`
    /// each live one of which is a container; `None` for a value not built
    /// at the join.
    pub(super) fn parts(&self, n: u32, depth: usize) -> Option<Vec<Vec<(u32, Ty)>>> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.sites.get(&self.tail_value(n))? {
            Site::Slots(s) | Site::Call(s, ..) => Some(s.clone()),
            Site::Branches(bs) => {
                let mut out = None;
                for (b, t) in bs {
                    if matches!(self.tab.resolve(t), Ty::Never) {
                        continue;
                    }
                    if !merge_slots(&mut out, self.parts(*b, depth + 1)?) {
                        return None;
                    }
                }
                out
            }
        }
    }

    /// Makes the list, `if` or `match` of frame `f` join its own values
    /// when its expected type holds an open join variable: its first
    /// value would otherwise bind the variable for the rest, so
    /// `[fifty(), big()]` after `[big()]` would hold `big()` to `Pct`.
    /// [`Self::release_join`] fits its type to the expected one.
    pub(super) fn hold_join(&mut self, f: &mut Frame) {
        let Some(Expect::Ty(t)) = &f.expect else {
            return;
        };
        let bare = matches!(self.tab.walk(t), Ty::Var(_));
        let site = match f.kind {
            // A list with no element type joins its elements already.
            Some(SyntaxKind::ListExpr) => !bare,
            Some(SyntaxKind::IfExpr) => f.has_else,
            Some(SyntaxKind::MatchExpr) => true,
            _ => false,
        };
        let mut vars = Vec::new();
        if site {
            self.tab.free_vars(t, &mut vars);
        }
        if vars.iter().any(|v| self.join_vars.contains(v)) {
            self.held_joins.insert(f.node, t.clone());
            f.expect = Some(Expect::None);
        }
    }

    /// What the first value of a node [`Self::hold_join`] held is typed
    /// against, given `e` from the parent: the held type there with a
    /// fresh copy of its open join variables, so a lambda in it still takes
    /// its parameter types. Later values join it as usual.
    pub(super) fn held_first(&mut self, kind: SyntaxKind, e: Expect) -> Expect {
        if !matches!(e, Expect::None) {
            return e;
        }
        let Some(parent) = self.frames.last() else {
            return e;
        };
        let Some(t) = self.held_joins.get(&parent.node) else {
            return e;
        };
        let t = self.tab.resolve(t);
        let pkind = parent.kind;
        let first_none = parent.first.is_none();
        // The first value that is not `Never`, as the join counts them.
        let piece = match pkind {
            Some(SyntaxKind::ListExpr) if self.first_live_kid().is_none() => match t {
                Ty::Named(Def::Prelude("List"), a) => a.into_iter().next(),
                _ => None,
            },
            Some(SyntaxKind::IfExpr) if first_none => Some(t),
            Some(SyntaxKind::MatchExpr) if kind == SyntaxKind::MatchArm && first_none => Some(t),
            _ => None,
        };
        let Some(piece) = piece else {
            return e;
        };
        let mut vars = Vec::new();
        self.tab.free_vars(&piece, &mut vars);
        vars.retain(|v| self.join_vars.contains(v));
        let mut made = Vec::new();
        let fresh: HashMap<u32, Ty> = vars
            .into_iter()
            .map(|v| (v, self.join_var(&mut made)))
            .collect();
        Expect::Ty(renew(&piece, &fresh, 0))
    }

    /// Fits the type `ty` of node `n` that [`Self::hold_join`] held to
    /// its expected type: E0200 at `n` when it does not fit.
    pub(super) fn release_join(&mut self, n: u32, ty: &Ty) {
        let Some(t) = self.held_joins.remove(&n) else {
            return;
        };
        if !self.fits(ty, &t) && !self.inside_mismatch(n) {
            self.mismatch(self.ast.span(n), &t, ty);
        }
    }

    /// What a later value of a join is typed against, the first value
    /// being node `first` of type `t` (design 295, §1): `t`, its top-level
    /// refinement rooted, with a fresh variable at each position the first
    /// value fills down to a leaf whose type is not a function type, or
    /// fills with nothing, and at a top-level `Result`'s error argument.
    /// The walk is made once per first value; each later value gets its
    /// own copy of the variables.
    pub(super) fn join_expect(&mut self, first: Option<u32>, t: &Ty) -> Ty {
        if let Some((tpl, vars)) = first.and_then(|n| self.join_templates.get(&n)).cloned() {
            let mut made = Vec::new();
            let fresh: HashMap<u32, Ty> = vars
                .iter()
                .map(|v| (*v, self.join_var(&mut made)))
                .collect();
            return renew(&tpl, &fresh, 0);
        }
        let mut made = Vec::new();
        let top = self.root_top(t);
        let walked = match first.and_then(|n| self.parts(n, 0)) {
            Some(slots) => self.walk_slots(&top, slots, 0, &mut made),
            None => top,
        };
        let walked = self.open_positions(&walked, 0, &mut made);
        let out = match self.tab.resolve(&walked) {
            Ty::Named(Def::Prelude("Result"), mut a) if a.len() == 2 => {
                if let Some(e) = a.get_mut(1) {
                    *e = self.join_var(&mut made);
                }
                Ty::prelude("Result", a)
            }
            _ => walked,
        };
        let out = self.inferred_expect(out, None);
        if let Some(n) = first {
            self.join_templates.insert(n, (out.clone(), made));
        }
        out
    }

    /// `t`, or its base when `t` is a refinement, so a base value enters
    /// no refinement (decision RC-8). A base value beside another module's
    /// `pub opaque` refinement is [`Self::join_opaque`]'s E0197.
    fn root_top(&self, t: &Ty) -> Ty {
        let r = self.tab.resolve(t);
        if self.env.refinement_base(&r).is_none() {
            return t.clone();
        }
        self.env.root(&r)
    }

    /// `t` with a fresh variable, added to `made`, at each position under
    /// the top that the first value leaves open: an unbound variable that
    /// is not a literal's, as `None`'s (decision RC-8g), a held join's
    /// included, so no later value binds the first's. A function type is a
    /// leaf.
    fn open_positions(&mut self, t: &Ty, depth: usize, made: &mut Vec<u32>) -> Ty {
        if depth > MAX_DEPTH {
            return t.clone();
        }
        let (head, args) = match self.tab.resolve(t) {
            Ty::Named(d, a) => (Some(d), a),
            Ty::Tuple(a) => (None, a),
            _ => return t.clone(),
        };
        let mut out = Vec::new();
        for a in &args {
            let open = matches!(self.tab.shallow(a), Ty::Var(v) if !self.tab.is_literal(v));
            out.push(if open {
                self.join_var(made)
            } else {
                self.open_positions(a, depth + 1, made)
            });
        }
        match head {
            Some(d) => Ty::Named(d, out),
            None => Ty::Tuple(out),
        }
    }

    /// A fresh variable for a position of a later value, added to `made`.
    fn join_var(&mut self, made: &mut Vec<u32>) -> Ty {
        let v = self.tab.fresh(Origin::Param);
        if let Ty::Var(j) = v {
            self.join_vars.insert(j);
            made.push(j);
        }
        v
    }

    /// `t`, the type of a container whose positions `slots` fill, with
    /// [`Self::join_expect`]'s variables, each added to `made`.
    fn walk_slots(
        &mut self,
        t: &Ty,
        slots: Vec<Vec<(u32, Ty)>>,
        depth: usize,
        made: &mut Vec<u32>,
    ) -> Ty {
        let (head, args) = match self.tab.resolve(t) {
            Ty::Named(d, a) => (Some(d), a),
            Ty::Tuple(a) => (None, a),
            _ => return t.clone(),
        };
        if args.len() != slots.len() || depth > MAX_DEPTH {
            return t.clone();
        }
        let mut out = Vec::new();
        for (arg, kids) in args.iter().zip(slots) {
            out.push(self.walk_position(arg, kids, depth + 1, made));
        }
        match head {
            Some(d) => Ty::Named(d, out),
            None => Ty::Tuple(out),
        }
    }

    /// One position of [`Self::walk_slots`], of type `t`, filled by `kids`.
    fn walk_position(
        &mut self,
        t: &Ty,
        kids: Vec<(u32, Ty)>,
        depth: usize,
        made: &mut Vec<u32>,
    ) -> Ty {
        let mut merged = None;
        for (k, _) in &kids {
            match self.parts(*k, 0) {
                Some(p) => {
                    if !merge_slots(&mut merged, p) {
                        return self.join_var(made);
                    }
                }
                None if matches!(self.tab.resolve(t), Ty::Fn(..)) => return t.clone(),
                None => return self.join_var(made),
            }
        }
        match merged {
            Some(m) => self.walk_slots(t, m, depth, made),
            None => self.join_var(made),
        }
    }

    /// The type of a join with no expected type of values `vals` (design
    /// 295, §2), `None` when none is live. A held lambda leaf is not one
    /// of them (design 523).
    pub(super) fn join_values(&mut self, vals: &[(u32, Ty)]) -> Option<Ty> {
        let vals = vals
            .iter()
            .filter(|(n, t)| self.live_kid(*n, t))
            .map(|(n, t)| Val::Expr(*n, t.clone()))
            .collect();
        self.join_at(vals, 0)
    }

    /// The join at one position, `depth` positions under the top, of
    /// `vals`: `None` when none is live. In order: a `Result`'s error
    /// argument by union; a fixed type; the containers' positions; the
    /// leaves.
    fn join_at(&mut self, vals: Vec<Val>, depth: usize) -> Option<Ty> {
        let vals: Vec<Val> = vals
            .into_iter()
            .filter_map(|v| match v {
                Val::Expr(n, t) => {
                    let t = self.tab.resolve(&t);
                    (!matches!(t, Ty::Never | Ty::Unknown)).then_some(Val::Expr(n, t))
                }
                Val::Fixed {
                    ty,
                    origin,
                    whole,
                    want,
                } => {
                    let ty = self.tab.resolve(&ty);
                    (!matches!(ty, Ty::Never | Ty::Unknown)).then_some(Val::Fixed {
                        ty,
                        origin,
                        whole,
                        want,
                    })
                }
            })
            .collect();
        let first = vals.first()?;
        // A value with its E0200 makes the join `Unknown` (#264), as does a
        // held leaf that will have one (#578).
        if vals
            .iter()
            .any(|v| matches!(v, Val::Expr(n, _) if self.mismatched_at(*n) || self.leaf_missed(*n)))
        {
            return Some(Ty::Unknown);
        }
        if depth > MAX_DEPTH {
            return Some(match first {
                Val::Expr(_, t) | Val::Fixed { ty: t, .. } => t.clone(),
            });
        }
        if vals.iter().any(|v| matches!(v, Val::Fixed { .. })) {
            return Some(self.join_fixed(&vals, depth));
        }
        let exprs: Vec<(u32, Ty)> = vals
            .iter()
            .filter_map(|v| match v {
                Val::Expr(n, t) => Some((*n, t.clone())),
                Val::Fixed { .. } => None,
            })
            .collect();
        if let Some(t) = self.join_results(&exprs, depth) {
            return Some(t);
        }
        if let Some(t) = self.join_containers(&exprs, depth) {
            return Some(t);
        }
        let head = exprs.first()?.1.clone();
        Some(self.join_leaves_of(&exprs, head, depth))
    }

    /// A position some value fixes: that type, each expression entering it
    /// at its own top; another fixed type that differs is E0200 at its
    /// value, and the join `Unknown` (#264).
    fn join_fixed(&mut self, vals: &[Val], depth: usize) -> Ty {
        let Some((first, fixed, fixed_at)) = vals.iter().enumerate().find_map(|(i, v)| match v {
            Val::Fixed { ty, origin, .. } => Some((i, ty.clone(), *origin)),
            Val::Expr(..) => None,
        }) else {
            return Ty::Unknown;
        };
        let mut ok = true;
        for (i, v) in vals.iter().enumerate() {
            match v {
                Val::Fixed {
                    ty,
                    origin,
                    whole,
                    want,
                } => {
                    if i == first || self.trial(|w| w.unify(ty, &fixed, 0)) {
                        continue;
                    }
                    ok = false;
                    let at = self.tail_value(*origin);
                    if self.mismatched_at(*origin)
                        || self.inside_mismatch(*origin)
                        || self.inside_mismatch(at)
                    {
                        continue;
                    }
                    let expected = match (want, self.tab.resolve(whole)) {
                        (Want::Param(param, var), _) => put_var(param, *var, &fixed, 0),
                        (Want::Index(i), Ty::Named(d, mut a)) => {
                            if let Some(x) = a.get_mut(*i) {
                                *x = fixed.clone();
                            }
                            Ty::Named(d, a)
                        }
                        (Want::Index(i), Ty::Tuple(mut a)) => {
                            if let Some(x) = a.get_mut(*i) {
                                *x = fixed.clone();
                            }
                            Ty::Tuple(a)
                        }
                        (Want::Index(_), other) => other,
                    };
                    self.mismatch(self.ast.span(at), &expected, whole);
                }
                Val::Expr(n, t) => ok &= self.enter_fixed(*n, t, &fixed, fixed_at, depth),
            }
        }
        if ok { fixed } else { Ty::Unknown }
    }

    /// Expression `n` of type `t` entering the type `fixed` that value
    /// `fixed_at` fixes, by top-level subtyping (DOC-SPEC 4, rules 1 to
    /// 3): a container's children enter its positions; a leaf in a
    /// refinement is a refinement site; another module's opaque
    /// refinement entering its base is E0197 at `fixed_at` (decision
    /// RC-12); a leaf that does not fit is E0200. Whether it fits.
    fn enter_fixed(&mut self, n: u32, t: &Ty, fixed: &Ty, fixed_at: u32, depth: usize) -> bool {
        let t = self.tab.resolve(t);
        if matches!(t, Ty::Never | Ty::Unknown) {
            return true;
        }
        let f = self.tab.resolve(fixed);
        if depth <= MAX_DEPTH
            && let Some(slots) = self.parts(n, 0)
            && let Ty::Named(_, fa) | Ty::Tuple(fa) = &f
            && fa.len() == slots.len()
        {
            let mut ok = true;
            for (kids, arg) in slots.iter().zip(fa) {
                for (k, kt) in kids {
                    ok &= self.enter_fixed(*k, kt, arg, fixed_at, depth + 1);
                }
            }
            return ok;
        }
        if let Some(o) = self.opaque_level(&t)
            && !self.refinement_chain_has(&f, &o)
            && (self.refinement_chain_has(&t, &f) || self.env.root(&t) == f)
        {
            self.fixed_base_e0197(fixed_at, &o, &f);
            return true;
        }
        let lit = matches!(t, Ty::Var(v) if self.tab.is_literal(v));
        let fits = if lit {
            self.fits(&t, &f)
        } else {
            self.trial(|w| w.unify_top(&t, &f))
        };
        if !fits {
            let at = self.tail_value(n);
            if !self.mismatched_at(n) && !self.inside_mismatch(at) {
                self.mismatch(self.ast.span(at), &f, &t);
            }
            return false;
        }
        if self.env.refinement_base(&f).is_some() {
            let known = self
                .refine_sites
                .iter()
                .any(|(m, e, ..)| *m == n && self.tab.resolve(e) == f);
            if !known {
                self.refine_sites.push((n, f, t, lit, false));
            }
        }
        true
    }

    /// E0197 at value `at` that fixes a position to `base`, where a value
    /// at another module's opaque refinement `o` of it meets it (decision
    /// RC-12): once per value.
    fn fixed_base_e0197(&mut self, at: u32, o: &Ty, base: &Ty) {
        let at = self.tail_value(at);
        let span = self.ast.span(at);
        if self.inside_mismatch(at) || self.e0197_at(span) {
            return;
        }
        let (on, bn) = (self.name_of(o), self.name_of(base));
        self.error(
            "type-opaque-construction-forbidden",
            span,
            format!(
                "`{on}` is `pub opaque`: only its own module makes its values, so this `{bn}` cannot be one here, even one that fits"
            ),
        );
    }

    /// The expressions `vals` at a position when each is a `Result`
    /// (decision RC-8d): the union of their error members, and the join
    /// of their `Ok` arguments, with an error variable no value fills
    /// bound to that union.
    fn join_results(&mut self, vals: &[(u32, Ty)], depth: usize) -> Option<Ty> {
        let is_result = |t: &Ty| matches!(t, Ty::Named(Def::Prelude("Result"), a) if a.len() == 2);
        if !vals.iter().all(|(_, t)| is_result(t)) {
            return None;
        }
        let mut members = Vec::new();
        let mut open = Vec::new();
        for (n, t) in vals {
            let err = match t {
                Ty::Named(_, a) => a.get(1).cloned().unwrap_or(Ty::Unknown),
                _ => Ty::Unknown,
            };
            let filled: Vec<Ty> = match self.parts(*n, 0) {
                Some(slots) => slots
                    .get(1)
                    .map(|kids| kids.iter().map(|(_, k)| self.tab.resolve(k)).collect())
                    .unwrap_or_default(),
                None => vec![self.tab.resolve(&err)],
            };
            // A literal is a member at its default type; a variable no
            // value fills is open.
            let filled: Vec<Ty> = filled
                .into_iter()
                .filter_map(|m| match m {
                    Ty::Var(v) => self.tab.literal_default(v),
                    Ty::Never | Ty::Unknown => None,
                    m => Some(m),
                })
                .collect();
            if filled.is_empty() {
                open.push(err);
            }
            let span = self.ast.span(self.tail_value(*n));
            members.extend(filled.into_iter().map(|m| (span, m)));
        }
        let ok = self.join_slot(vals, 0, depth)?;
        if matches!(ok, Ty::Unknown) {
            return Some(Ty::Unknown);
        }
        let err = if members.is_empty() {
            open.first().cloned().unwrap_or(Ty::Unknown)
        } else {
            self.joined_errors(&members)
        };
        for e in &open {
            if matches!(self.tab.shallow(e), Ty::Var(_)) {
                self.try_unify(e, &err);
            }
        }
        Some(Ty::prelude("Result", vec![ok, err]))
    }

    /// The containers among `vals`, all of one type head, joined position
    /// by position; `None` when none is a container or leaves a position
    /// open (`None` beside `Some(n)` as a name, decision RC-8g), or the
    /// heads differ.
    fn join_containers(&mut self, vals: &[(u32, Ty)], depth: usize) -> Option<Ty> {
        let open = |t: &Ty| match t {
            Ty::Named(_, a) | Ty::Tuple(a) => a
                .iter()
                .any(|x| matches!(self.tab.shallow(x), Ty::Var(v) if !self.tab.is_literal(v))),
            _ => false,
        };
        if !vals
            .iter()
            .any(|(n, t)| self.parts(*n, 0).is_some() || open(t))
        {
            return None;
        }
        let (head, arity) = match vals.first().map(|(_, t)| t)? {
            Ty::Named(d, a) => (Some(d.clone()), a.len()),
            Ty::Tuple(a) => (None, a.len()),
            _ => return None,
        };
        let same = |t: &Ty| match (t, &head) {
            (Ty::Named(d, a), Some(h)) => d == h && a.len() == arity,
            (Ty::Tuple(a), None) => a.len() == arity,
            _ => false,
        };
        if !vals.iter().all(|(_, t)| same(t)) {
            return None;
        }
        let mut out = Vec::new();
        for i in 0..arity {
            let t = self.join_slot(vals, i, depth)?;
            if matches!(t, Ty::Unknown) {
                return Some(Ty::Unknown);
            }
            out.push(t);
        }
        Some(match head {
            Some(d) => Ty::Named(d, out),
            None => Ty::Tuple(out),
        })
    }

    /// Position `i` under `vals`, each of a type with an argument there: a
    /// container gives the children that fill it, any other value its
    /// type argument as a fixed type. A container that fills it with no
    /// live value has its variable there bound to the join.
    fn join_slot(&mut self, vals: &[(u32, Ty)], i: usize, depth: usize) -> Option<Ty> {
        let mut at = Vec::new();
        let mut open = Vec::new();
        for (n, t) in vals {
            let arg = match t {
                Ty::Named(_, a) | Ty::Tuple(a) => a.get(i).cloned()?,
                _ => return None,
            };
            match self.parts(*n, 0) {
                Some(slots) => {
                    // A held lambda leaf is open there (design 523), unless
                    // an inner join bound it to a type it misses (#578).
                    let kids: Vec<(u32, Ty)> = slots
                        .get(i)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|(k, t)| self.live_kid(*k, t) || self.leaf_missed(*k))
                        .collect();
                    let live = kids
                        .iter()
                        .any(|(_, k)| !matches!(self.tab.resolve(k), Ty::Never | Ty::Unknown));
                    if !live {
                        open.push(arg);
                    }
                    at.extend(kids.into_iter().map(|(k, kt)| Val::Expr(k, kt)));
                }
                // A value whose type there is still open, as `None`'s
                // beside `Some(n)`, takes no part either, nor does one an
                // inner join found open and bound.
                None if self.open_slots.contains(&(*n, i))
                    || matches!(self.tab.resolve(&arg), Ty::Var(v) if !self.tab.is_literal(v)) =>
                {
                    self.open_slots.insert((*n, i));
                    open.push(arg);
                }
                None => at.push(Val::Fixed {
                    ty: arg,
                    origin: *n,
                    whole: t.clone(),
                    want: Want::Index(i),
                }),
            }
        }
        let joined = match self.join_at(at, depth + 1) {
            Some(t) => t,
            None => open.first().cloned()?,
        };
        for o in &open {
            if matches!(self.tab.shallow(o), Ty::Var(_)) {
                self.try_unify(o, &joined);
            }
        }
        Some(joined)
    }

    /// The leaves `vals` at a position, the first live one of type `first`
    /// (DOC-SPEC 4, subtyping rule 1; decision RC-8):
    /// - a later value that does not fit the first's base: `Unknown`, so no
    ///   use after it reports the same cause (#264), with E0200 at it under
    ///   the top, where the walk typed it against a variable;
    /// - a value at another module's opaque refinement: that refinement,
    ///   with E0197 at each base value (DOC-SPEC 3, Visibility);
    /// - otherwise the first level of `first`'s refinement chain that every
    ///   value lies in, else its base. A literal lies in none.
    fn join_leaves_of(&mut self, vals: &[(u32, Ty)], first: Ty, depth: usize) -> Ty {
        let vals: Vec<(u32, Ty)> = vals
            .iter()
            .map(|(n, t)| (*n, self.tab.resolve(t)))
            .filter(|(_, t)| !matches!(t, Ty::Never | Ty::Unknown))
            .collect();
        let head = self.tab.resolve(&first);
        let want = self.root_top(&head);
        let mut past_first = false;
        for (n, t) in &vals {
            if !past_first && *t == head {
                past_first = true;
                continue;
            }
            if self.mismatched_at(*n) {
                return Ty::Unknown;
            }
            if !self.trial(|w| w.unify_top(t, &want)) {
                let at = self.tail_value(*n);
                if depth > 0 && !self.inside_mismatch(at) {
                    self.mismatch(self.ast.span(at), &want, t);
                }
                return Ty::Unknown;
            }
        }
        if let Some(o) = self.join_opaque(&vals) {
            return o;
        }
        if self.env.refinement_base(&head).is_none() {
            return first;
        }
        self.join_level(&vals, &head)
            .unwrap_or_else(|| self.env.root(&head))
    }
}

impl Walk<'_, '_> {
    /// The join of call variable `var` over arguments `pairs` (each with
    /// its parameter's type), `None` when no argument mentions it but
    /// the arguments in `deferred` (decision RC-8h): the first bare
    /// argument and each nested one is typed against private variables in
    /// `expects`, so no argument settles `var` before the join closes.
    pub(super) fn open_arg_join(
        &mut self,
        var: u32,
        pairs: &[(u32, Ty)],
        deferred: &HashSet<u32>,
        expects: &mut HashMap<u32, Ty>,
    ) -> Option<ArgJoin> {
        let mut j = ArgJoin {
            var,
            args: Vec::new(),
            nested: Vec::new(),
            privs: Vec::new(),
        };
        for (a, p) in pairs {
            let p = self.tab.resolve(p);
            if !occurs(&self.tab, var, &p, 0) || deferred.contains(a) {
                continue;
            }
            if matches!(p, Ty::Var(x) if x == var) {
                j.args.push(*a);
            } else {
                j.nested.push((*a, p));
            }
        }
        if j.args.is_empty() && j.nested.is_empty() {
            return None;
        }
        let mut made = Vec::new();
        if let Some(&head) = j.args.first() {
            let v = self.join_var(&mut made);
            expects.insert(head, v);
        }
        for (a, _) in &j.nested {
            if let Some(e) = expects.get(a) {
                let e = self.privatize(e, var, &mut j.privs);
                expects.insert(*a, e);
            }
        }
        Some(j)
    }

    /// What of argument `a` is typed after its call's joins settle, adding
    /// no value to them (decisions RC-8e, RC-8h, RC-8k, RC-8l): the whole
    /// argument when it is, in parentheses or not, a lambda with a
    /// parameter written without a type; else each such lambda reached
    /// through the values built at the join around it (a list, a tuple, a
    /// container call, an `if` or `match` each of whose branches is
    /// built), in source order.
    pub(super) fn deferred_leaves(&self, a: u32) -> Deferred {
        self.leaves_under(self.ast.nodes(a).last().into_iter().collect(), true, None)
    }

    /// [`Self::deferred_leaves`]'s walk from values `stack`; `top` when
    /// the one value is the argument's own expression, which is `Whole`
    /// when a lambda. With `joins`, a bare join's walk: each nested `if`
    /// and `match` is walked through to its branch values whatever they
    /// are, so an unannotated lambda branch is a leaf too, and each is
    /// pushed onto `joins`.
    fn leaves_under(
        &self,
        mut stack: Vec<u32>,
        mut top: bool,
        mut joins: Option<&mut Vec<u32>>,
    ) -> Deferred {
        let mut leaves = Vec::new();
        while let Some(x) = stack.pop() {
            match self.ast.kind(x) {
                Some(SyntaxKind::Lambda) if self.unannotated(x) => {
                    if top {
                        return Deferred::Whole;
                    }
                    leaves.push(x);
                }
                Some(SyntaxKind::ParenExpr) => {
                    stack.extend(self.ast.nodes(x));
                    continue;
                }
                Some(SyntaxKind::ListExpr | SyntaxKind::TupleExpr) => self.held(x, &mut stack),
                Some(SyntaxKind::IfExpr | SyntaxKind::MatchExpr) if joins.is_some() => {
                    if let Some(j) = joins.as_deref_mut() {
                        j.push(x);
                    }
                    stack.extend(self.branch_values(x).unwrap_or_default());
                }
                Some(SyntaxKind::IfExpr | SyntaxKind::MatchExpr) => {
                    for leaf in self.built(x).unwrap_or_default() {
                        self.held(leaf, &mut stack);
                    }
                }
                Some(SyntaxKind::CallExpr) if self.container_call(x) => self.held(x, &mut stack),
                _ => {}
            }
            top = false;
        }
        if leaves.is_empty() {
            return Deferred::None;
        }
        // Nodes are numbered in source order.
        leaves.sort_unstable();
        leaves.dedup();
        Deferred::Leaves(leaves)
    }

    /// Whether frame `f` is a bare join: a list literal, an `if` with
    /// `else`, a `match` or a `select` that joins its own values, no
    /// expected type giving them theirs (design 540). A value of a call's
    /// join whose type [`Self::hold_join`] held is not: that join is
    /// design 523's.
    pub(super) fn bare_join(&self, f: &Frame) -> bool {
        if self.held_joins.contains_key(&f.node) {
            return false;
        }
        match (f.kind, &f.expect) {
            (Some(SyntaxKind::ListExpr), Some(Expect::Ty(t))) => {
                !matches!(self.tab.shallow(t), Ty::Named(Def::Prelude("List"), _))
            }
            (Some(SyntaxKind::ListExpr), _) => true,
            (Some(SyntaxKind::IfExpr), Some(Expect::None)) => f.has_else,
            (Some(SyntaxKind::MatchExpr | SyntaxKind::SelectExpr), Some(Expect::None)) => true,
            _ => false,
        }
    }

    /// Holds the unannotated lambda leaves of bare join `n`'s values that
    /// no outer plan holds, so [`drive`](super::drive) types them after
    /// [`Self::settle_bare_join`] (decision RC-8m): a value that is itself
    /// such a lambda is a leaf here.
    ///
    /// A nested `if` or `match` an enclosing bare join's walk went through
    /// plans nothing: every leaf under it is held already, and walking it
    /// again would make an `else if` chain quadratic.
    pub(super) fn plan_bare_join(&mut self, n: u32) {
        if self.walked_joins.contains(&n) {
            return;
        }
        let roots = match self.ast.kind(n) {
            Some(SyntaxKind::ListExpr) => self.ast.nodes(n).collect(),
            _ => self.branch_values(n).unwrap_or_default(),
        };
        let mut joins = Vec::new();
        let found = self.leaves_under(roots, false, Some(&mut joins));
        self.walked_joins.extend(joins);
        let Deferred::Leaves(leaves) = found else {
            return;
        };
        let leaves: Vec<u32> = leaves
            .into_iter()
            .filter(|x| !self.held.contains(x))
            .collect();
        if leaves.is_empty() {
            return;
        }
        self.held.extend(leaves.iter().copied());
        self.bare_leaves.extend(leaves.iter().copied());
        self.plans.insert(n, leaves);
    }

    /// Settles bare join `n`, its frame on top, before its held leaves are
    /// typed ([`Self::site_join`]).
    pub(super) fn settle_bare_join(&mut self, n: u32) {
        if self.skip.is_some() {
            return;
        }
        let Some((Some(kind), kids, first)) = self
            .frames
            .last()
            .filter(|f| f.node == n)
            .map(|f| (f.kind, f.kids.clone(), f.first.clone()))
        else {
            return;
        };
        let t = self.join_site(n, kind, &kids, first, true);
        // Its leaves are typed before it closes: its value is theirs.
        self.placeholder_joins.remove(&n);
        self.settled.insert(n, t);
    }

    /// The type bare join `n` of kind `kind` joins its values to, from its
    /// children `kids` and its first live value's type `first` (DOC-SPEC 4;
    /// decisions RC-8, RC-8c, RC-8m): a list's element type, an `if`'s, a
    /// `match`'s or a `select`'s value type; `None` when no value is live
    /// or held. Each open placeholder among the values is bound to it
    /// ([`Self::bind_holes`]). Computed once: at the settle of a join that
    /// holds leaves, else as its frame closes.
    pub(super) fn site_join(
        &mut self,
        n: u32,
        kind: SyntaxKind,
        kids: &[(u32, Ty)],
        first: Option<Ty>,
    ) -> Option<Ty> {
        self.join_site(n, kind, kids, first, false)
    }

    /// [`Self::site_join`], `owner` when `n` holds the leaves under it (at
    /// its settle). A join that is not its leaves' owner is `Unknown` when
    /// it binds one of its own leaves to a type the lambda cannot be
    /// ([`Self::leaf_missed`]): the leaf's fit reports it, at the lambda,
    /// so like any value that misses the join it makes the join `Unknown`
    /// (decision RC-8; #578).
    fn join_site(
        &mut self,
        n: u32,
        kind: SyntaxKind,
        kids: &[(u32, Ty)],
        first: Option<Ty>,
        owner: bool,
    ) -> Option<Ty> {
        if let Some(t) = self.settled.remove(&n) {
            return t;
        }
        let vals = match kind {
            SyntaxKind::ListExpr | SyntaxKind::SelectExpr => kids,
            _ => kids.get(1..).unwrap_or_default(),
        };
        let hole = vals
            .iter()
            .find(|(k, _)| self.value_placeholder(*k))
            .map(|(_, t)| t.clone());
        let joined = match kind {
            SyntaxKind::ListExpr => {
                let (_, t) = kids.first()?;
                let live = kids
                    .iter()
                    .find(|(k, t)| self.live_kid(*k, t))
                    .map(|(_, t)| t);
                let t = live.unwrap_or(t).clone();
                Some(self.join_of(kids, t))
            }
            SyntaxKind::IfExpr => {
                let then = kids.get(1).map_or(Ty::Unknown, |(_, t)| t.clone());
                let other = kids.get(2).map_or(Ty::Unknown, |(_, t)| t.clone());
                Some(match first {
                    Some(t) => self.join_of(vals, t),
                    None if matches!(self.tab.shallow(&then), Ty::Never) => other,
                    None => then,
                })
            }
            SyntaxKind::MatchExpr => match first {
                Some(t) => Some(self.join_of(vals, t)),
                None => hole,
            },
            _ => first.or(hole),
        };
        if matches!(kind, SyntaxKind::IfExpr | SyntaxKind::MatchExpr)
            && vals.iter().any(|(k, _)| self.value_placeholder(*k))
            && !vals.iter().any(|(k, t)| self.live_kid(*k, t))
        {
            self.placeholder_joins.insert(n);
        }
        if let Some(j) = &joined
            && !self.waiting.is_empty()
        {
            // Only the placeholders in the values' own types: bounded by
            // the join, not by the leaves an enclosing join still holds.
            let mut holes = HashSet::new();
            for (_, t) in vals {
                self.holes_in(t, &mut holes, 0);
            }
            if !holes.is_empty() {
                for (_, t) in vals {
                    self.bind_holes(t, j, &holes, 0);
                }
            }
        }
        if !owner && joined.is_some() && vals.iter().any(|(k, _)| self.leaf_missed(*k)) {
            return Some(Ty::Unknown);
        }
        joined
    }

    /// Whether join value `k` is a lambda leaf a bare join holds whose
    /// placeholder is bound to a type the lambda cannot be: not a
    /// function, or a function of another arity. Its fit then fails, with
    /// its E0200 at the lambda, once the leaf is typed; until then it
    /// counts as a value with its E0200 at a join that reaches it through
    /// a container's parts ([`Self::join_slot`]). A call's leaves are not
    /// tested: their joins are the call's (design 523).
    pub(super) fn leaf_missed(&self, k: u32) -> bool {
        if self.bare_leaves.is_empty() {
            return false;
        }
        let leaf = self.tail_value(k);
        if !self.bare_leaves.contains(&leaf) {
            return false;
        }
        let Some(v) = self.leaf_expect.get(&leaf) else {
            return false;
        };
        match self.tab.shallow(v) {
            Ty::Var(_) | Ty::Unknown | Ty::Never => false,
            Ty::Fn(ps, _) => {
                let arity = self
                    .ast
                    .node_of(leaf, SyntaxKind::LamParamList)
                    .map_or(0, |l| self.ast.nodes(l).count());
                ps.len() != arity
            }
            _ => true,
        }
    }

    /// Adds to `out` each open placeholder variable in `t`
    /// ([`Walk::placeholder_vars`](super::Walk)).
    fn holes_in(&self, t: &Ty, out: &mut HashSet<u32>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        match self.tab.walk(t) {
            Ty::Var(v) => {
                if self.placeholder_vars.contains(v) {
                    out.insert(*v);
                }
            }
            Ty::Named(_, ts) | Ty::Tuple(ts) | Ty::Union(ts) => {
                for x in ts {
                    self.holes_in(x, out, depth + 1);
                }
            }
            Ty::Fn(ps, r) => {
                for (_, p) in ps {
                    self.holes_in(p, out, depth + 1);
                }
                self.holes_in(r, out, depth + 1);
            }
            _ => {}
        }
    }

    /// Binds each open placeholder variable among `holes` in value type
    /// `t` to the type at its position in joined type `j`, by a one-sided
    /// structural match: nothing else in `t` is unified with `j`. Under a
    /// position where `j` is `Unknown`, each is bound to `Unknown`.
    fn bind_holes(&mut self, t: &Ty, j: &Ty, holes: &HashSet<u32>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let t = self.tab.shallow(t);
        let j = self.tab.shallow(j);
        match (&t, &j) {
            (Ty::Var(x), _) => {
                if holes.contains(x) && !matches!(j, Ty::Var(y) if y == *x) {
                    self.try_unify(&t, &j);
                    // Still open, it stands for the placeholder now.
                    if let Ty::Var(r) = self.tab.shallow(&t) {
                        self.placeholder_vars.insert(r);
                    }
                }
            }
            (_, Ty::Unknown) => {
                let mut vars = Vec::new();
                self.tab.free_vars(&t, &mut vars);
                for v in vars.into_iter().filter(|v| holes.contains(v)) {
                    self.try_unify(&Ty::Var(v), &Ty::Unknown);
                }
            }
            (Ty::Tuple(a), Ty::Tuple(b)) if a.len() == b.len() => {
                for (a, b) in a.iter().zip(b) {
                    self.bind_holes(a, b, holes, depth + 1);
                }
            }
            (Ty::Named(da, a), Ty::Named(db, b)) if da == db && a.len() == b.len() => {
                for (a, b) in a.iter().zip(b) {
                    self.bind_holes(a, b, holes, depth + 1);
                }
            }
            (Ty::Fn(pa, ra), Ty::Fn(pb, rb)) if pa.len() == pb.len() => {
                for ((_, a), (_, b)) in pa.iter().zip(pb) {
                    self.bind_holes(a, b, holes, depth + 1);
                }
                self.bind_holes(ra, rb, holes, depth + 1);
            }
            _ => {}
        }
    }

    /// Whether join value `k` is a held leaf's placeholder
    /// ([`Self::placeholder`]), a `select` arm's through its body.
    pub(super) fn value_placeholder(&self, k: u32) -> bool {
        if self.leaf_expect.is_empty() {
            return false;
        }
        match self.ast.kind(k) {
            Some(SyntaxKind::SelectArm | SyntaxKind::SelectElse) => arm_parts(&self.ast, k)
                .body
                .is_some_and(|b| self.placeholder(b)),
            _ => self.placeholder(k),
        }
    }

    /// Whether node `n`, through parentheses, is a held lambda leaf's
    /// placeholder: open, it adds no value to a join (design 523). A bare
    /// `if` or `match` whose values are all placeholders is one too
    /// (design 540).
    pub(super) fn placeholder(&self, n: u32) -> bool {
        if self.leaf_expect.is_empty() {
            return false;
        }
        let t = self.tail_value(n);
        self.leaf_expect.contains_key(&t) || self.placeholder_joins.contains(&t)
    }

    /// Whether child `n` of type `t` adds a value to a join: it is not
    /// `Never` (DOC-SPEC 4, rule 2) nor a placeholder (design 523).
    pub(super) fn live_kid(&self, n: u32, t: &Ty) -> bool {
        !matches!(self.tab.walk(t), Ty::Never) && !self.placeholder(n)
    }

    /// Pushes onto `stack` the values built expression `x` holds: a list's
    /// or tuple's elements, a call's arguments.
    fn held(&self, x: u32, stack: &mut Vec<u32>) {
        if self.ast.kind(x) == Some(SyntaxKind::CallExpr) {
            if let Some(l) = self.ast.node_of(x, SyntaxKind::ArgList) {
                stack.extend(self.ast.nodes(l).filter_map(|g| self.ast.nodes(g).last()));
            }
        } else {
            stack.extend(self.ast.nodes(x));
        }
    }

    /// The lists, tuples and container calls expression `x` is built of,
    /// by its spelling and its callees' signatures, `None` when it is not
    /// built at a join (decision RC-8k): `x` itself when it is one, or,
    /// through parentheses, those of the branches of an `if` or `match`
    /// each of whose branches is built or holds no value. Each nested `if`
    /// is walked once, so an `else if` chain is linear.
    fn built(&self, x: u32) -> Option<Vec<u32>> {
        let mut stack = vec![x];
        let mut leaves = Vec::new();
        while let Some(y) = stack.pop() {
            match self.ast.kind(y)? {
                SyntaxKind::ParenExpr => stack.extend(self.ast.nodes(y)),
                SyntaxKind::IfExpr | SyntaxKind::MatchExpr => {
                    stack.extend(self.branch_values(y)?);
                }
                SyntaxKind::ListExpr | SyntaxKind::TupleExpr => leaves.push(y),
                SyntaxKind::CallExpr if self.container_call(y) => leaves.push(y),
                _ => return None,
            }
        }
        Some(leaves)
    }

    /// The final value of each branch of value `if`, `match` or `select` `x`; a
    /// branch that leaves (`return`, `break`, `continue`, `todo`), is
    /// empty or ends in a statement holds none. `None` for an `if` with no
    /// `else`.
    pub(super) fn branch_values(&self, x: u32) -> Option<Vec<u32>> {
        let branches: Vec<u32> = match self.ast.kind(x)? {
            SyntaxKind::IfExpr => {
                let b: Vec<u32> = self.ast.nodes(x).skip(1).collect();
                if b.len() < 2 {
                    return None;
                }
                b
            }
            SyntaxKind::MatchExpr => self
                .ast
                .nodes(x)
                .filter(|&m| self.ast.kind(m) == Some(SyntaxKind::MatchArm))
                .filter_map(|m| self.ast.nodes(m).last())
                .collect(),
            SyntaxKind::SelectExpr => self
                .ast
                .nodes(x)
                .filter(|&a| {
                    matches!(
                        self.ast.kind(a),
                        Some(SyntaxKind::SelectArm | SyntaxKind::SelectElse)
                    )
                })
                .filter_map(|a| arm_parts(&self.ast, a).body)
                .collect(),
            _ => return None,
        };
        let mut vals = Vec::new();
        for b in branches {
            let leaves = |k| {
                matches!(
                    k,
                    SyntaxKind::ReturnStmt
                        | SyntaxKind::BreakStmt
                        | SyntaxKind::ContinueStmt
                        | SyntaxKind::TodoExpr
                )
            };
            let end = if self.ast.kind(b) == Some(SyntaxKind::Block) {
                let last = self.ast.nodes(b).last();
                match last.and_then(|l| self.ast.kind(l)) {
                    Some(SyntaxKind::ExprStmt) => last.and_then(|l| self.ast.nodes(l).next()),
                    _ => None,
                }
            } else {
                Some(b)
            };
            if let Some(end) = end
                && !self.ast.kind(end).is_some_and(leaves)
            {
                vals.push(end);
            }
        }
        Some(vals)
    }

    /// Whether call `x` is a container call by its callee's signature,
    /// resolved by name before it is typed (decision RC-8k): a function or
    /// constructor named bare or by a module path, with type parameters
    /// and none written, passing [`Self::container_params`]. A local, a
    /// method or a field is not resolved: not a container here.
    fn container_call(&self, x: u32) -> bool {
        let Some(c) = self.ast.nodes(x).next() else {
            return false;
        };
        if self.ast.node_of(x, SyntaxKind::TypeArgs).is_some() {
            return false;
        }
        // An update takes values from its base, not built at the join.
        let rest = |l| self.ast.node_of(l, SyntaxKind::ArgRest).is_some();
        if (self.ast.node_of(x, SyntaxKind::ArgList)).is_some_and(rest) {
            return false;
        }
        let Some((result, params, tparams)) = self.static_callee(c) else {
            return false;
        };
        let params: Vec<&Ty> = params.iter().collect();
        let own = |s: &Ty| match s {
            Ty::Param(p) if tparams.contains(p) => Some(p.clone()),
            _ => None,
        };
        self.container_params(&result, &params, own)
            .is_some_and(|ps| !ps.is_empty())
    }

    /// The declared result, parameter types and type parameters of the
    /// function or constructor callee `c` names, bare or by a module path.
    fn static_callee(&self, c: u32) -> Option<(Ty, Vec<Ty>, Vec<ParamId>)> {
        use crate::imports::Target;
        use crate::items::{Item, ItemKind};
        let of_ctor = |k: Ctor| {
            Some((
                k.owner,
                k.fields.into_iter().map(|(_, t)| t).collect(),
                k.tparams,
            ))
        };
        let of_sig = |s: &Sig| {
            let params = s.params.iter().map(|p| p.ty.clone()).collect();
            Some((s.result.clone(), params, s.tparams.clone()))
        };
        let of_item = |it: &Item| match it.kind {
            ItemKind::Fn | ItemKind::Foreign => of_sig(&self.env.item_sig(it)),
            _ => None,
        };
        match self.ast.kind(c)? {
            SyntaxKind::NameExpr => {
                if self.res.locals.contains_key(&c)
                    || self.res.shadowed.contains(&c)
                    || self.res.conversions.contains_key(&c)
                {
                    return None;
                }
                let table = self.env.table(self.module);
                if let Some(t) = self.ast.lower(c) {
                    return of_item(table?.lower.get(self.ast.text(t))?);
                }
                let name = self.ast.text(self.ast.upper(c)?);
                let ctor = table
                    .and_then(|tb| tb.ctors.get(name))
                    .and_then(|_| self.env.pkg_ctor(self.module, name))
                    .or_else(|| prelude_ctor(name));
                of_ctor(ctor?)
            }
            SyntaxKind::FieldExpr => {
                let base = self.ast.nodes(c).next()?;
                let mt = self.ast.tokens(c).last()?;
                let member = self.ast.text(mt);
                let upper = self.ast.token(mt).map(|k| k.kind) == Some(TokenKind::Upper);
                match self.import_of(base)? {
                    Target::Module(m) => {
                        let here = m == self.module;
                        let tb = self.env.table(m)?;
                        if upper {
                            tb.ctors.get(member).filter(|k| here || k.public)?;
                            of_ctor(self.env.pkg_ctor(m, member)?)
                        } else {
                            of_item(tb.lower.get(member).filter(|it| here || it.public)?)
                        }
                    }
                    Target::Std(sm) if upper => {
                        if !sm.ctors.iter().any(|(k, _)| *k == member) {
                            return None;
                        }
                        of_ctor(self.env.std_ctor(sm.name, member)?)
                    }
                    Target::Std(sm) => of_sig(self.env.std.function(sm.name, member)?),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether lambda `x` has a parameter written without a type.
    fn unannotated(&self, x: u32) -> bool {
        self.ast
            .node_of(x, SyntaxKind::LamParamList)
            .is_some_and(|l| {
                self.ast.nodes(l).any(|p| {
                    !self
                        .ast
                        .nodes(p)
                        .any(|c| self.ast.kind(c).is_some_and(SyntaxKind::is_type))
                })
            })
    }

    /// `t` with each occurrence of variable `var` a fresh join variable,
    /// added to `made`.
    fn privatize(&mut self, t: &Ty, var: u32, made: &mut Vec<u32>) -> Ty {
        let t = self.tab.resolve(t);
        map_var(&t, var, &mut || self.join_var(made), 0)
    }

    /// The arguments of join `j` in source order, each with its parameter
    /// type when it holds the variable nested.
    fn arg_order(j: &ArgJoin) -> Vec<(u32, Option<&Ty>)> {
        let mut order: Vec<(u32, Option<&Ty>)> = j
            .args
            .iter()
            .map(|a| (*a, None))
            .chain(j.nested.iter().map(|(a, p)| (*a, Some(p))))
            .collect();
        order.sort_by_key(|(a, _)| *a);
        order
    }

    /// The values at the variable of join `j` of its argument `a`, of type
    /// `t`, added to `at`; `a`'s expression is returned.
    fn arg_values(
        &mut self,
        j: &ArgJoin,
        (a, p): (u32, Option<&Ty>),
        t: &Ty,
        at: &mut Vec<Val>,
    ) -> u32 {
        // The argument's expression, where a refinement site is read.
        let e = self.ast.nodes(a).last().unwrap_or(a);
        match p {
            None => at.push(Val::Expr(e, t.clone())),
            Some(p) => self.values_at(j.var, p, (e, t), at, 0),
        }
        e
    }

    /// The head of join `j` for its argument `arg`: the first value at its
    /// variable, in source order, of the arguments typed in `kids` before
    /// `arg` that is not `Never` or `Unknown` (decisions RC-8h, RC-8i).
    /// Its node, `None` for a fixed value, and its type.
    pub(super) fn arg_head(
        &mut self,
        j: &ArgJoin,
        kids: &[(u32, Ty)],
        arg: u32,
    ) -> Option<(Option<u32>, Ty)> {
        for (a, p) in Self::arg_order(j) {
            if a >= arg {
                break;
            }
            let Some((_, t)) = kids.iter().find(|(k, _)| *k == a) else {
                continue;
            };
            let mut at = Vec::new();
            self.arg_values(j, (a, p), t, &mut at);
            let head = at.into_iter().find_map(|v| {
                let (n, t) = match v {
                    Val::Expr(n, t) => (Some(n), t),
                    Val::Fixed { ty, .. } => (None, ty),
                };
                let t = self.tab.resolve(&t);
                (!matches!(t, Ty::Never | Ty::Unknown)).then_some((n, t))
            });
            if head.is_some() {
                return head;
            }
        }
        None
    }

    /// Settles argument join `j` from the call's typed arguments `kids`
    /// (decisions RC-8b, RC-8h, IV-14): its variable becomes the join of
    /// its values, each private variable still open takes it, and each
    /// value built at the call is re-recorded at it (decision RC-8f).
    pub(super) fn close_arg_join(&mut self, j: &ArgJoin, kids: &[(u32, Ty)]) {
        let mut at = Vec::new();
        let mut built = Vec::new();
        self.rootless = false;
        for (a, p) in Self::arg_order(j) {
            let Some((_, t)) = kids.iter().find(|(k, _)| *k == a) else {
                continue;
            };
            let e = self.arg_values(j, (a, p), t, &mut at);
            built.push((e, p, t.clone()));
        }
        let rootless = std::mem::take(&mut self.rootless);
        if !self.env.inert_ops.is_empty() {
            let met = at.iter().map(|v| match v {
                Val::Expr(_, t) | Val::Fixed { ty: t, .. } => t.clone(),
            });
            self.var_args.entry(j.var).or_default().extend(met);
        }
        // A value that leaves a position open, as `None`, takes the join
        // there (decision RC-8g).
        let open: Vec<Ty> = at
            .iter()
            .filter_map(|v| match v {
                Val::Expr(_, t) => {
                    let mut vars = Vec::new();
                    self.tab.free_vars(t, &mut vars);
                    vars.iter()
                        .any(|v| !self.tab.is_literal(*v))
                        .then(|| t.clone())
                }
                Val::Fixed { .. } => None,
            })
            .collect();
        // A rootless value or parameter still lets the other values report
        // their own conflicts, then settles the variable quietly.
        let joined = self.join_arg_values(j.var, at);
        let joined = if rootless { Some(Ty::Unknown) } else { joined };
        let var = Ty::Var(j.var);
        if let Some(t) = &joined {
            self.try_unify(&var, t);
            for o in &open {
                self.try_unify(o, t);
            }
            for (e, p, et) in built {
                // A refined value built at a parameter of its base is
                // re-recorded at its own head: `mkf(…)` at `List<Int>` is
                // `Few<Int>`.
                let at = match p {
                    None => t.clone(),
                    Some(p) => {
                        let at = self.tab.resolve(&put_var(p, j.var, t, 0));
                        self.at_value_head(at, &et)
                    }
                };
                self.rerecord(e, &at, 0);
            }
        }
        let to = joined.unwrap_or(var);
        for p in &j.privs {
            if matches!(self.tab.shallow(&Ty::Var(*p)), Ty::Var(_)) {
                self.try_unify(&Ty::Var(*p), &to);
            }
        }
    }

    /// The values at variable `var` of node `n` of type `t`, typed against
    /// parameter type `p`, added to `at`: `n` itself where `p` is `var`; a
    /// container built at the call, its children at each position of `p`;
    /// any other value, its type at each of `var`'s positions in `p`, as a
    /// fixed value. An open position adds none, nor does a position a
    /// join found open (decision RC-8g), nor a held lambda leaf (design
    /// 523).
    fn values_at(&mut self, var: u32, p: &Ty, (n, t): (u32, &Ty), at: &mut Vec<Val>, depth: usize) {
        if depth > MAX_DEPTH || !self.live_kid(n, t) {
            return;
        }
        let p = self.tab.resolve(p);
        if matches!(p, Ty::Var(x) if x == var) {
            at.push(Val::Expr(n, t.clone()));
            return;
        }
        if !occurs(&self.tab, var, &p, 0) {
            return;
        }
        let whole = self.tab.resolve(t);
        // A value's positions line up with `p`'s only under the same head:
        // `Pairs<T>`'s one slot is not `List<U>`'s, so with differing heads
        // they are lined up at `p`'s level with the value's head, if any:
        // `["ab"]` at `Few<T>` is at `List<T>`.
        let level = if heads_differ(&p, &whole) {
            match &whole {
                Ty::Named(e, _) => self.env.level_at(&p, e),
                _ => None,
            }
        } else {
            Some(p.clone())
        };
        let Some(level) = level else {
            if self.built_at_base(var, &p, (n, &whole), at, depth) {
                return;
            }
            return self.fixed_top(var, (&p, &whole), n, at, depth);
        };
        if let Some(slots) = self.parts(n, 0)
            && let Ty::Named(_, pa) | Ty::Tuple(pa) = &level
            && pa.len() == slots.len()
        {
            for (q, kids) in pa.iter().zip(slots) {
                for (k, kt) in kids {
                    self.values_at(var, q, (k, &kt), at, depth + 1);
                }
            }
            return;
        }
        let (Ty::Named(_, pa) | Ty::Tuple(pa), Ty::Named(_, ta) | Ty::Tuple(ta)) = (&level, &whole)
        else {
            return self.fixed_top(var, (&p, &whole), n, at, depth);
        };
        if !(0..ta.len()).any(|i| self.open_slots.contains(&(n, i))) {
            return self.fixed_top(var, (&p, &whole), n, at, depth);
        }
        for (i, (q, u)) in pa.iter().zip(ta).enumerate() {
            if !self.open_slots.contains(&(n, i)) {
                self.fixed_at(var, (q, u), (n, &p, &whole), at, depth + 1);
            }
        }
    }

    /// [`Self::fixed_at`] at value `n`'s own top, of type `t` against
    /// parameter type `p`. There a refined container is a subtype of its
    /// base (DOC-SPEC 4, decision RC-8b): with differing heads the walk
    /// goes on at the first level of `p`'s chain whose head is in `t`'s,
    /// against `t`'s level there. First, a `p` or `t` whose chain has no
    /// root (E0254) marks the join rootless, which settles `var` quietly
    /// (decision IV-19), whatever `t` is: `mc(s)`, `s: String`, at
    /// `Ca<T>`. Below the top there is no covariance, so `fixed_at` never
    /// steps.
    fn fixed_top(&mut self, var: u32, (p, t): (&Ty, &Ty), n: u32, at: &mut Vec<Val>, depth: usize) {
        let rootless = |x: &Ty| matches!(x, Ty::Named(..)) && self.env.root(x) == Ty::Unknown;
        if rootless(p) || rootless(t) {
            self.rootless = true;
        }
        if !heads_differ(p, t) {
            return self.fixed_at(var, (p, t), (n, p, t), at, depth);
        }
        // `t`'s levels once, so the search is linear in the two chains.
        let tl: Vec<Ty> = self.env.levels(t).collect();
        let common = self.env.levels(p).find_map(|l| {
            let Ty::Named(d, _) = &l else {
                return None;
            };
            let lt = tl.iter().find(|x| matches!(x, Ty::Named(e, _) if e == d))?;
            Some((l, lt.clone()))
        });
        if let Some((l, lt)) = common {
            self.fixed_at(var, (&l, &lt), (n, p, t), at, depth);
        }
    }

    /// The values at `var` of value `n` of type `t`, built at the call,
    /// whose chain reaches the head of parameter type `p` (decisions RC-8h,
    /// RC-8k): `mkf(big())`, of `Few<T> = List<T> len 1..=9`, at `List<U>`.
    /// Each argument of `t`'s level there that is one of `t`'s own type
    /// arguments, bare, takes the children of that slot; any other is
    /// fixed at the level, as `Pairs<T> = List<(T, Int)>`'s `(T, Int)`.
    /// False, adding nothing, when there is no such level or `n` is not
    /// built.
    fn built_at_base(
        &mut self,
        var: u32,
        p: &Ty,
        (n, t): (u32, &Ty),
        at: &mut Vec<Val>,
        depth: usize,
    ) -> bool {
        let Ty::Named(d, pa) = p else {
            return false;
        };
        let Some(slots) = self.parts(n, 0) else {
            return false;
        };
        let Some(map) = self.slot_map(t, d) else {
            return false;
        };
        let Some(Ty::Named(_, la)) = self.env.level_at(t, d) else {
            return false;
        };
        let Ty::Named(_, ta) = t else {
            return false;
        };
        if slots.len() != ta.len() || map.len() != pa.len() || la.len() != pa.len() {
            return false;
        }
        for ((q, m), l) in pa.iter().zip(map).zip(&la) {
            match m.and_then(|i| slots.get(i)) {
                Some(kids) => {
                    for (k, kt) in kids {
                        self.values_at(var, q, (*k, kt), at, depth + 1);
                    }
                }
                None => self.fixed_at(var, (q, l), (n, p, t), at, depth + 1),
            }
        }
        true
    }

    /// For each type argument of the level of named type `t`'s chain with
    /// head `d`, the index of `t`'s own type argument it is, bare, if any:
    /// `Few<T>` at `List` is `[Some(0)]`, `Pairs<T>` at `List` `[None]`.
    /// `None` when `t` is not named or its chain does not reach `d`.
    fn slot_map(&mut self, t: &Ty, d: &Def) -> Option<Vec<Option<usize>>> {
        let Ty::Named(e, ta) = t else {
            return None;
        };
        let marks: Vec<Ty> = ta.iter().map(|_| self.tab.fresh(Origin::Param)).collect();
        let Ty::Named(_, la) = self.env.level_at(&Ty::Named(e.clone(), marks.clone()), d)? else {
            return None;
        };
        Some(
            la.iter()
                .map(|l| marks.iter().position(|m| m == l))
                .collect(),
        )
    }

    /// `t`, a type at a parameter, put at the head of the value of type
    /// `v` given there when `v`'s chain reaches `t`'s head: each of `v`'s
    /// type arguments that its level there carries bare takes `t`'s
    /// argument at that place, any other keeps its own. `List<Int>` for
    /// `mkf(…): Few<Pct>` is `Few<Int>`; for `mkp(…): Pairs<Int>` it stays
    /// `Pairs<Int>`. Otherwise `t` itself.
    fn at_value_head(&mut self, t: Ty, v: &Ty) -> Ty {
        let v = self.tab.resolve(v);
        let (Ty::Named(d, ta), Ty::Named(e, va)) = (&t, &v) else {
            return t;
        };
        if d == e {
            return t;
        }
        let Some(map) = self.slot_map(&v, d) else {
            return t;
        };
        let mut out = va.clone();
        for (a, m) in ta.iter().zip(map) {
            if let Some(i) = m
                && let Some(o) = out.get_mut(i)
            {
                *o = a.clone();
            }
        }
        Ty::Named(e.clone(), out)
    }

    /// The fixed values of node `n` (typed against `param`, of type
    /// `whole`) at `var`'s positions in `p`, walked alongside its type
    /// there `t`.
    fn fixed_at(
        &mut self,
        var: u32,
        (p, t): (&Ty, &Ty),
        (n, param, whole): (u32, &Ty, &Ty),
        at: &mut Vec<Val>,
        depth: usize,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        let t = self.tab.resolve(t);
        match (p, &t) {
            (Ty::Var(x), _) if *x == var => {
                let open = matches!(t, Ty::Var(v) if !self.tab.is_literal(v));
                if open || matches!(t, Ty::Never | Ty::Unknown) {
                    return;
                }
                at.push(Val::Fixed {
                    ty: t,
                    origin: n,
                    whole: whole.clone(),
                    want: Want::Param(param.clone(), var),
                });
            }
            (Ty::Named(d, pa), Ty::Named(e, ta)) if d == e && pa.len() == ta.len() => {
                for (q, u) in pa.iter().zip(ta) {
                    self.fixed_at(var, (q, u), (n, param, whole), at, depth + 1);
                }
            }
            (Ty::Tuple(pa), Ty::Tuple(ta)) if pa.len() == ta.len() => {
                for (q, u) in pa.iter().zip(ta) {
                    self.fixed_at(var, (q, u), (n, param, whole), at, depth + 1);
                }
            }
            (Ty::Fn(pp, pr), Ty::Fn(tp, tr)) if pp.len() == tp.len() => {
                for ((_, q), (_, u)) in pp.iter().zip(tp) {
                    self.fixed_at(var, (q, u), (n, param, whole), at, depth + 1);
                }
                self.fixed_at(var, (pr, tr), (n, param, whole), at, depth + 1);
            }
            _ => {}
        }
    }

    /// The type of variable `var` from its values `at`, `None` when it has
    /// none: `Unknown` after a value's E0200, or two fixed values that
    /// differ (E0200 at the later), or a value whose base is not the
    /// first's (E0200 at it). Bounded by `Add`, `Sub` or `Mul`, the fixed
    /// type, else the base of the first value; otherwise their join.
    fn join_arg_values(&mut self, var: u32, at: Vec<Val>) -> Option<Ty> {
        let vals: Vec<Val> = at
            .into_iter()
            .filter(|v| match v {
                Val::Expr(_, t) | Val::Fixed { ty: t, .. } => {
                    !matches!(self.tab.resolve(t), Ty::Never | Ty::Unknown)
                }
            })
            .collect();
        if vals.is_empty() {
            return None;
        }
        let exprs: Vec<(u32, Ty)> = vals
            .iter()
            .filter_map(|v| match v {
                Val::Expr(n, t) => Some((*n, self.tab.resolve(t))),
                Val::Fixed { .. } => None,
            })
            .collect();
        if exprs.iter().any(|(n, _)| self.mismatched_at(*n)) {
            return Some(Ty::Unknown);
        }
        let fixed: Vec<Val> = vals
            .iter()
            .filter(|v| matches!(v, Val::Fixed { .. }))
            .cloned()
            .collect();
        // Two fixed values that differ: E0200 at the later, and no other
        // fit check at the call.
        if fixed.len() > 1 && matches!(self.join_fixed(&fixed, 0), Ty::Unknown) {
            return Some(Ty::Unknown);
        }
        let fixed = fixed.first().and_then(|v| match v {
            Val::Fixed { ty, .. } => Some(ty.clone()),
            Val::Expr(..) => None,
        });
        let arith = self.arith_vars.contains(&var);
        // Bounded, the values meet the fixed type at its base only.
        let head = match (&fixed, arith) {
            (Some(f), true) => Some(self.env.root(f)),
            (None, _) => exprs.first().map(|(_, t)| t.clone()),
            (Some(_), false) => None,
        };
        if let Some(head) = head {
            let want = self.top_shape(&self.root_top(&head));
            let skip = usize::from(fixed.is_none());
            for (n, t) in exprs.iter().skip(skip) {
                let have = self.top_shape(t);
                if self.trial(|w| w.unify_top(&have, &want)) {
                    continue;
                }
                let at = self.tail_value(*n);
                if !self.inside_mismatch(at) {
                    self.mismatch(self.ast.span(at), &self.root_top(&head), t);
                }
                return Some(Ty::Unknown);
            }
        }
        if arith {
            return Some(match (fixed, exprs.first()) {
                (Some(f), _) => f,
                (None, Some((_, h))) => self.env.root(h),
                (None, None) => return None,
            });
        }
        self.join_at(vals, 0)
    }

    /// `t` at its base with a fresh variable at each type argument of a
    /// named type or tuple, so only its top level is compared.
    fn top_shape(&mut self, t: &Ty) -> Ty {
        match self.tab.resolve(t) {
            Ty::Named(d, a) => {
                Ty::Named(d, a.iter().map(|_| self.tab.fresh(Origin::Param)).collect())
            }
            Ty::Tuple(a) => Ty::Tuple(a.iter().map(|_| self.tab.fresh(Origin::Param)).collect()),
            r => self.root_top(&r),
        }
    }
}

/// Whether `p` and `t` are both a named type or tuple and do not share a
/// head: two names that differ, or a name and a tuple.
fn heads_differ(p: &Ty, t: &Ty) -> bool {
    match (p, t) {
        (Ty::Named(d, _), Ty::Named(e, _)) => d != e,
        (Ty::Named(..), Ty::Tuple(_)) | (Ty::Tuple(_), Ty::Named(..)) => true,
        _ => false,
    }
}

/// `t` with variable `var` replaced by `with`.
fn put_var(t: &Ty, var: u32, with: &Ty, depth: usize) -> Ty {
    map_var(t, var, &mut || with.clone(), depth)
}

/// `t` with each occurrence of variable `var` replaced by a call of
/// `with`, in order.
fn map_var(t: &Ty, var: u32, with: &mut impl FnMut() -> Ty, depth: usize) -> Ty {
    if depth > MAX_DEPTH {
        return t.clone();
    }
    match t {
        Ty::Var(x) if *x == var => with(),
        Ty::Named(d, a) => Ty::Named(
            d.clone(),
            a.iter().map(|x| map_var(x, var, with, depth + 1)).collect(),
        ),
        Ty::Tuple(a) => Ty::Tuple(a.iter().map(|x| map_var(x, var, with, depth + 1)).collect()),
        Ty::Fn(ps, r) => Ty::Fn(
            ps.iter()
                .map(|(m, x)| (*m, map_var(x, var, with, depth + 1)))
                .collect(),
            Box::new(map_var(r, var, with, depth + 1)),
        ),
        _ => t.clone(),
    }
}

/// Adds positions `p` to `into`, position by position: false when their
/// counts differ, as for a tuple beside a longer one.
fn merge_slots(into: &mut Option<Vec<Vec<(u32, Ty)>>>, p: Vec<Vec<(u32, Ty)>>) -> bool {
    match into {
        None => *into = Some(p),
        Some(o) if o.len() == p.len() => {
            for (slot, more) in o.iter_mut().zip(p) {
                slot.extend(more);
            }
        }
        Some(_) => return false,
    }
    true
}

/// Template `t` with each variable that `fresh` maps replaced, as
/// written: a variable bound since keeps its place.
fn renew(t: &Ty, fresh: &HashMap<u32, Ty>, depth: usize) -> Ty {
    if depth > MAX_DEPTH {
        return t.clone();
    }
    match t {
        Ty::Var(v) => fresh.get(v).cloned().unwrap_or_else(|| t.clone()),
        Ty::Named(d, a) => Ty::Named(
            d.clone(),
            a.iter().map(|x| renew(x, fresh, depth + 1)).collect(),
        ),
        Ty::Tuple(a) => Ty::Tuple(a.iter().map(|x| renew(x, fresh, depth + 1)).collect()),
        _ => t.clone(),
    }
}
