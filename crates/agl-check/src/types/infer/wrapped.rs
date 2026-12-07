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
use std::collections::HashSet;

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
                "E0422",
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
    /// `f: fn(T) -> Bool`, when `gen`'s `T` was. Only a package function's
    /// signature is read; a std callee's call reports on its own.
    fn reported_lit_params(&self) -> HashSet<usize> {
        let mut out = HashSet::new();
        if self.targ_reported.is_empty() {
            return out;
        }
        let (ast, env) = (self.ast, self.env);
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
                        .filter(|&k| ast.kind(k) == Some(SyntaxKind::Lambda))
                        .filter_map(|l| ast.node_of(l, SyntaxKind::LamParamList))
                        .flat_map(|l| ast.nodes(l));
                    for (lp, (_, pt)) in lits.zip(ps) {
                        if matches!(pt, Ty::Param(x) if x == q)
                            && let Some(&id) = self.res.binds.get(&lp)
                        {
                            out.insert(id);
                        }
                    }
                }
            }
        }
        out
    }
}
