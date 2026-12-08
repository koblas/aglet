//! A resource inside `Option` or `Result` (spec section 6, "Type
//! arguments"): it can only be matched or propagated with `?`, so a method
//! call on such a value is E0422. Design note 064, decision STB-3.
//!
//! This is also what keeps a std function that decides how often to call
//! its argument pure (spec section 8): `o.map(fn(r) { … })` over a reader
//! would give a function a resource parameter. Every other route to such a
//! function is closed by its own rule: a capability in a type argument is
//! E0440, a captured one E0441, a captured resource E0421, a collection of
//! resources E0422 at its type, and a function that takes `Io` does not fit
//! `fn(T) -> U` (E0200).

use super::Walk;
use super::capture::resource_head;
use crate::types::ty::{Def, MAX_DEPTH, Ty};
use agl_syntax::{SyntaxKind, WalkEvent};
use std::collections::{HashMap, HashSet};

/// A std method call on a prelude `Option` or `Result`, judged once the
/// file's types are settled.
pub(super) struct WrappedCall {
    /// The callee node, `o.map`.
    pub(super) callee: u32,
    /// The receiver's type.
    pub(super) receiver: Ty,
    pub(super) method: String,
}

/// Whether `t` is a resource, or an `Option`, `Result` or tuple holding one
/// directly. A resource deeper inside another type (`Option<List<R>>`) is
/// that type's E0422 (decision FL-5), not this call's.
fn direct_resource(w: &Walk<'_, '_>, t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match t {
        Ty::Named(Def::Prelude("Option" | "Result"), a) | Ty::Tuple(a) => {
            a.iter().any(|x| direct_resource(w, x, depth + 1))
        }
        Ty::Named(d, _) => resource_head(w.env, d),
        _ => false,
    }
}

impl Walk<'_, '_> {
    /// E0422 at each method call on an `Option` or `Result` that holds a
    /// resource. A call on a function literal's parameter whose type a
    /// reported type argument gave it has that report (#312).
    pub(super) fn check_wrapped_calls(&mut self) {
        let calls = std::mem::take(&mut self.wrapped_calls);
        if calls.is_empty() {
            return;
        }
        let quiet = self.reported_lit_params();
        for c in calls {
            let t = self.tab.resolve(&c.receiver);
            if !matches!(t, Ty::Named(Def::Prelude("Option" | "Result"), _))
                || !direct_resource(self, &t, 0)
            {
                continue;
            }
            let recv = self.ast.nodes(c.callee).next();
            if recv
                .and_then(|r| self.res.locals.get(&r))
                .is_some_and(|id| quiet.contains(id))
            {
                continue;
            }
            let tn = self.name_of(&t);
            let span = self.ast.span(c.callee);
            self.error(
                "resource-wrapped-call-forbidden",
                span,
                format!(
                    "`{tn}` holds a resource, which can only be matched or propagated with `?`, so `{}` cannot be called on it: take the resource out with `match`",
                    c.method
                ),
            );
        }
    }

    /// The bindings of the function literal parameters passed to a call
    /// whose type argument was reported, at a position the callee declares
    /// as that type parameter: `p` in `gen(o, fn(p) { … })` with
    /// `f: fn(T) -> Bool`, when `gen`'s `T` was, and the bindings inside
    /// that literal that copy one of them whole. Only a package function's
    /// signature is read; a std callee's call reports on its own.
    fn reported_lit_params(&self) -> HashSet<usize> {
        let mut out = HashSet::new();
        if self.targ_reported.is_empty() {
            return out;
        }
        let (ast, env) = (self.ast, self.env);
        let mut lambdas: Vec<u32> = Vec::new();
        for ev in ast.tree().preorder() {
            let WalkEvent::Enter(call) = ev else { continue };
            if ast.kind(call) != Some(SyntaxKind::CallExpr) {
                continue;
            }
            let Some(qs) = ast
                .nodes(call)
                .next()
                .and_then(|c| self.targ_reported.get(&c))
            else {
                continue;
            };
            let args: Vec<u32> = ast
                .node_of(call, SyntaxKind::ArgList)
                .map(|l| ast.nodes(l).collect())
                .unwrap_or_default();
            for q in qs {
                if env.ast(q.unit).and_then(|a| a.kind(q.owner)) != Some(SyntaxKind::FnDecl) {
                    continue;
                }
                let sig = env.sig(q.unit, q.owner, None);
                // Arguments meet parameters as the call typed them.
                let mut positional = sig.params.iter().filter(|p| !p.labeled);
                let mut labeled = sig.params.iter().filter(|p| p.labeled);
                for &a in &args {
                    let param = if super::arg_label(&ast, a).is_some() {
                        labeled.next()
                    } else {
                        positional.next()
                    };
                    let Some(Ty::Fn(ps, _)) = param.map(|p| &p.ty) else {
                        continue;
                    };
                    let lits = ast
                        .nodes(a)
                        .filter(|&k| ast.kind(k) == Some(SyntaxKind::Lambda));
                    for l in lits {
                        let lps = ast
                            .node_of(l, SyntaxKind::LamParamList)
                            .into_iter()
                            .flat_map(|l| ast.nodes(l));
                        for (lp, (_, pt)) in lps.zip(ps) {
                            if matches!(pt, Ty::Param(x) if x == q)
                                && let Some(&id) = self.res.binds.get(&lp)
                            {
                                out.insert(id);
                                lambdas.push(l);
                            }
                        }
                    }
                }
            }
        }
        // A binding inside such a literal that copies one of them whole is
        // the same value: the report covers it too (decision STB-3b).
        let mut defs: HashMap<usize, Src> = HashMap::new();
        lambdas.sort_unstable();
        lambdas.dedup();
        for l in lambdas {
            self.bound_values(l, &mut defs);
        }
        let mut memo = HashMap::new();
        let copies: Vec<usize> = defs
            .keys()
            .copied()
            .filter(|&id| self.copies_of(id, &out, &defs, &mut memo))
            .collect();
        out.extend(copies);
        out
    }

    /// What each binding a pattern inside literal `l` introduces is bound
    /// to: a `let` initializer or a `match` scrutinee, and the tuple
    /// position a tuple pattern takes it from (`q` in `let ((q, _), _) =
    /// …` is position 0 of position 0).
    fn bound_values(&self, l: u32, defs: &mut HashMap<usize, Src>) {
        let ast = self.ast;
        for ev in ast.tree().preorder_from(l) {
            let WalkEvent::Enter(n) = ev else { continue };
            let kids: Vec<u32> = ast
                .nodes(n)
                .filter(|&k| !ast.kind(k).is_some_and(SyntaxKind::is_type))
                .collect();
            let mut work: Vec<(u32, Src)> = Vec::new();
            match ast.kind(n) {
                Some(SyntaxKind::LetStmt) => {
                    if let (Some(&pat), Some(&value)) = (kids.first(), kids.last())
                        && pat != value
                    {
                        work.push((pat, (Base::Expr(value), Vec::new())));
                    }
                }
                Some(SyntaxKind::MatchExpr) => {
                    let Some(&scrut) = kids.first() else { continue };
                    for arm in kids.iter().skip(1) {
                        if let Some(p) = ast.nodes(*arm).next() {
                            work.push((p, (Base::Expr(scrut), Vec::new())));
                        }
                    }
                }
                _ => {}
            }
            while let Some((p, (base, path))) = work.pop() {
                match ast.kind(p) {
                    Some(SyntaxKind::BindPat | SyntaxKind::IsPat) => {
                        if let Some(&id) = self.res.binds.get(&p) {
                            defs.insert(id, (base, path));
                        }
                    }
                    Some(SyntaxKind::TuplePat) if path.len() < MAX_DEPTH => {
                        for (i, sub) in ast.nodes(p).enumerate() {
                            let mut at = path.clone();
                            at.push(i);
                            work.push((sub, (base, at)));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Whether binding `id` holds, whole, the value of one in `quiet`:
    /// through names, parentheses and the tuple positions it was taken
    /// from. `memo` keeps the answer for every binding and tuple path a
    /// walk passed, so each is followed once however long the chain of
    /// copies (#411).
    fn copies_of(
        &self,
        id: usize,
        quiet: &HashSet<usize>,
        defs: &HashMap<usize, Src>,
        memo: &mut HashMap<(usize, Vec<usize>), bool>,
    ) -> bool {
        let ast = self.ast;
        let (mut base, mut path) = (Base::Bind(id), Vec::new());
        // The binding states this walk passed. A binding only copies an
        // earlier one and a tuple step goes into a smaller literal, so a
        // walk ends; the check for a state seen twice only guards that.
        // A path longer than tuples nest (E0059) can never be taken apart
        // again, so it ends the walk: tuple patterns chained on an
        // ill-typed value cannot grow it without bound.
        let mut passed: HashSet<(usize, Vec<usize>)> = HashSet::new();
        let found = 'walk: loop {
            match base {
                Base::Bind(b) => {
                    let state = (b, path.clone());
                    if let Some(&known) = memo.get(&state) {
                        break known;
                    }
                    if !passed.insert(state) {
                        break false;
                    }
                    if path.is_empty() && quiet.contains(&b) {
                        break true;
                    }
                    let Some((from, at)) = defs.get(&b) else {
                        break false;
                    };
                    base = *from;
                    path = at.iter().chain(&path).copied().collect();
                    if path.len() > MAX_DEPTH {
                        break false;
                    }
                }
                Base::Expr(mut e) => {
                    while ast.kind(e) == Some(SyntaxKind::ParenExpr) {
                        match ast.nodes(e).next() {
                            Some(k) => e = k,
                            None => break 'walk false,
                        }
                    }
                    if let Some(&b) = self.res.locals.get(&e) {
                        base = Base::Bind(b);
                    } else if ast.kind(e) == Some(SyntaxKind::TupleExpr)
                        && let Some((&i, rest)) = path.split_first()
                        && let Some(k) = ast.nodes(e).nth(i)
                    {
                        base = Base::Expr(k);
                        path = rest.to_vec();
                    } else {
                        break false;
                    }
                }
            }
        };
        for state in passed {
            memo.insert(state, found);
        }
        found
    }
}

/// Where a binding's value comes from: an expression or another binding.
#[derive(Clone, Copy)]
enum Base {
    Expr(u32),
    Bind(usize),
}

/// A binding's value: its base and the tuple positions taken from it,
/// outermost first.
type Src = (Base, Vec<usize>);
