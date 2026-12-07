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

use super::{Callee, Expect, Frame, Param, Walk};
use crate::types::ty::{Def, MAX_DEPTH, Origin, Ty, any_sub};
use agl_syntax::SyntaxKind;
use std::collections::HashMap;

/// A container's children, recorded as its frame closes.
pub(super) enum Site {
    /// The values filling each type-argument position of its type.
    Slots(Vec<Vec<(u32, Ty)>>),
    /// An `if`'s or `match`'s branches: a container when each live one is.
    Branches(Vec<(u32, Ty)>),
}

/// One value at a position of a join.
#[derive(Clone)]
enum Val {
    /// An expression at the position, and its type.
    Expr(u32, Ty),
    /// The type argument `index` of value `origin`, of type `whole`, that
    /// is not built at the join: the position's type is fixed to `ty`.
    Fixed {
        ty: Ty,
        origin: u32,
        whole: Ty,
        index: usize,
    },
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
        let mut plan = Vec::new();
        for slot in slots {
            let Ty::Var(var) = slot else {
                return;
            };
            let bounded = match targs.iter().find(|(_, t)| *t == Ty::Var(*var)) {
                Some((p, _)) => !self.env.bounds(p).is_empty(),
                None => true,
            };
            if bounded || !Self::held_bare(&callee.params, *var) {
                return;
            }
            plan.push(
                args.iter()
                    .copied()
                    .filter(|a| matches!(expects.get(a), Some(Ty::Var(x)) if x == var))
                    .collect(),
            );
        }
        self.call_plans.insert(list, plan);
    }

    /// Whether every parameter of `params` that mentions variable `var`,
    /// as instantiated, holds it bare.
    fn held_bare(params: &[Param], var: u32) -> bool {
        params.iter().all(|p| {
            matches!(p.ty, Ty::Var(x) if x == var)
                || !any_sub(&p.ty, 0, &|s, _| matches!(s, Ty::Var(x) if *x == var))
        })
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
        let slots = plan
            .into_iter()
            .map(|args| {
                kids.iter()
                    .filter(|(n, _)| args.contains(n))
                    .cloned()
                    .collect()
            })
            .collect();
        self.sites.insert(call, Site::Slots(slots));
    }

    /// The children filling each position of container `n`'s type, looking
    /// through blocks, parentheses and the branches of an `if` or `match`
    /// each live one of which is a container; `None` for a value not built
    /// at the join.
    fn parts(&self, n: u32, depth: usize) -> Option<Vec<Vec<(u32, Ty)>>> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.sites.get(&self.tail_value(n))? {
            Site::Slots(s) => Some(s.clone()),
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
        // The first value that is not `Never`, as the join counts them.
        let piece = match parent.kind {
            Some(SyntaxKind::ListExpr)
                if parent
                    .kids
                    .iter()
                    .all(|(_, k)| matches!(self.tab.walk(k), Ty::Never)) =>
            {
                match t {
                    Ty::Named(Def::Prelude("List"), a) => a.into_iter().next(),
                    _ => None,
                }
            }
            Some(SyntaxKind::IfExpr) if parent.first.is_none() => Some(t),
            Some(SyntaxKind::MatchExpr)
                if kind == SyntaxKind::MatchArm && parent.first.is_none() =>
            {
                Some(t)
            }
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
    /// is neither a join's nor a literal's, as `None`'s (decision RC-8g).
    /// A function type is a leaf.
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
            let open = matches!(self.tab.shallow(a), Ty::Var(v)
                if !self.join_vars.contains(&v) && !self.tab.is_literal(v));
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
    /// 295, §2), `None` when none is live.
    pub(super) fn join_values(&mut self, vals: &[(u32, Ty)]) -> Option<Ty> {
        let vals = vals.iter().map(|(n, t)| Val::Expr(*n, t.clone())).collect();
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
                    index,
                } => {
                    let ty = self.tab.resolve(&ty);
                    (!matches!(ty, Ty::Never | Ty::Unknown)).then_some(Val::Fixed {
                        ty,
                        origin,
                        whole,
                        index,
                    })
                }
            })
            .collect();
        let first = vals.first()?;
        // A value with its E0200 makes the join `Unknown` (#264).
        if vals
            .iter()
            .any(|v| matches!(v, Val::Expr(n, _) if self.mismatched_at(*n)))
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
        let Some((fixed, fixed_at)) = vals.iter().find_map(|v| match v {
            Val::Fixed { ty, origin, .. } => Some((ty.clone(), *origin)),
            Val::Expr(..) => None,
        }) else {
            return Ty::Unknown;
        };
        let mut ok = true;
        for v in vals {
            match v {
                Val::Fixed {
                    ty,
                    origin,
                    whole,
                    index,
                } => {
                    if *origin == fixed_at || self.trial(|w| w.unify(ty, &fixed, 0)) {
                        continue;
                    }
                    ok = false;
                    if self.mismatched_at(*origin) || self.inside_mismatch(*origin) {
                        continue;
                    }
                    let expected = match self.tab.resolve(whole) {
                        Ty::Named(d, mut a) => {
                            if let Some(x) = a.get_mut(*index) {
                                *x = fixed.clone();
                            }
                            Ty::Named(d, a)
                        }
                        Ty::Tuple(mut a) => {
                            if let Some(x) = a.get_mut(*index) {
                                *x = fixed.clone();
                            }
                            Ty::Tuple(a)
                        }
                        other => other,
                    };
                    let at = self.ast.span(self.tail_value(*origin));
                    self.mismatch(at, &expected, whole);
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
        if self.inside_mismatch(at) || self.out.iter().any(|d| d.code == "E0197" && d.span == span)
        {
            return;
        }
        let (on, bn) = (self.name_of(o), self.name_of(base));
        self.error(
            "E0197",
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
            members.extend(filled);
        }
        let ok = self.join_slot(vals, 0, depth)?;
        if matches!(ok, Ty::Unknown) {
            return Some(Ty::Unknown);
        }
        let err = if members.is_empty() {
            open.first().cloned().unwrap_or(Ty::Unknown)
        } else {
            Ty::union(members)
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
                    let kids = slots.get(i).cloned().unwrap_or_default();
                    let live = kids
                        .iter()
                        .any(|(_, k)| !matches!(self.tab.resolve(k), Ty::Never | Ty::Unknown));
                    if !live {
                        open.push(arg);
                    }
                    at.extend(kids.into_iter().map(|(k, kt)| Val::Expr(k, kt)));
                }
                // A value whose type there is still open, as `None`'s
                // beside `Some(n)`, takes no part either.
                None if matches!(self.tab.resolve(&arg), Ty::Var(v) if !self.tab.is_literal(v)) => {
                    open.push(arg);
                }
                None => at.push(Val::Fixed {
                    ty: arg,
                    origin: *n,
                    whole: t.clone(),
                    index: i,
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
