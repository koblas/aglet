//! A type built by inference whose chain of refinement bases, with each
//! level's type arguments put in, is deeper than 128 levels (DOC-SPEC 12):
//! E0254 once per cause, at the smallest expression or pattern binding
//! whose type holds one, its variables decided by its own typing or by the
//! call it is an argument of (decision SR-G2i, design 546). That
//! expression or binding is then `Unknown`, and so is a call one of whose
//! arguments or receiver is, without a report: what is built on it reports
//! nothing more. Written types are [`crate::types::deep_uses`]'.

use super::Walk;
use crate::types::deep_uses::MESSAGE;
use crate::types::env::Env;
use crate::types::ty::{Table, Ty};
use agl_syntax::SyntaxKind;
use std::collections::{HashMap, HashSet};

/// Whether `t`, its variables followed as `tab` binds them now, holds at
/// any depth a refinement chain deeper than 128 levels. Walks the table
/// lazily rather than through `resolve`, which gives up at `MAX_DEPTH`
/// counted from the top of `t`; a variable met twice is walked once.
/// `rooted` is [`Env::too_deep_by`]'s.
fn deep_chain(tab: &Table, env: &Env<'_>, rooted: &mut HashMap<Ty, usize>, t: &Ty) -> bool {
    let mut seen: HashSet<u32> = HashSet::new();
    let mut work: Vec<&Ty> = Vec::new();
    let mut next = Some(t);
    while let Some(t) = next.take().or_else(|| work.pop()) {
        if let Ty::Var(v) = t
            && !seen.insert(*v)
        {
            continue;
        }
        match tab.walk(t) {
            s @ Ty::Named(_, args) => {
                if env.too_deep_by(s, rooted, |l| tab.shallow(&l)) {
                    return true;
                }
                work.extend(args);
            }
            Ty::Tuple(ts) | Ty::Union(ts) => work.extend(ts),
            Ty::Fn(ps, r) => {
                work.extend(ps.iter().map(|(_, p)| p));
                work.push(r);
            }
            _ => {}
        }
    }
    false
}

impl Walk<'_, '_> {
    /// [`deep_chain`] over this walk's table.
    pub(super) fn deep_chain(&mut self, t: &Ty) -> bool {
        deep_chain(&self.tab, self.env, &mut self.deep_rooted, t)
    }

    /// Site 1: expression `n` of type `ty`, as its typing leaves it. A
    /// call one of whose arguments or receiver is in `deep_unknown`, and a
    /// read of a binding's field already reported, and an expression that
    /// holds one already made `Unknown`, are `Unknown` without a report of
    /// their own.
    pub(super) fn judge_depth(&mut self, n: u32, ty: Ty) -> Ty {
        let paren_of_deep = self.ast.kind(n) == Some(SyntaxKind::ParenExpr)
            && (self.ast.nodes(n).next()).is_some_and(|c| self.deep_unknown.contains(&c));
        if self.silent_calls.remove(&n) || paren_of_deep {
            self.deep_unknown.insert(n);
            return Ty::Unknown;
        }
        if !self.deep_chain(&ty) {
            return ty;
        }
        self.deep_unknown.insert(n);
        // An expression built on one the check already made `Unknown` (a
        // list or tuple element, an `if` or `match` arm, a block's tail)
        // can still be deep: a call's parameter type (`W<?T>`) is unified
        // into the part while it is typed. That part's report covers it.
        let span = self.ast.span(n);
        let built_on_deep = self.deep_unknown.iter().any(|&d| {
            let s = self.ast.span(d);
            d != n && span.start <= s.start && s.end <= span.end
        });
        if built_on_deep {
            return Ty::Unknown;
        }
        if let Some(key) = self.field_key(n)
            && !self.deep_fields.insert(key)
        {
            return Ty::Unknown;
        }
        self.error(
            "type-refinement-chain-excessive",
            self.ast.span(n),
            MESSAGE.to_string(),
        );
        Ty::Unknown
    }

    /// The binding and field of read `n` when it is `name.field`.
    fn field_key(&self, n: u32) -> Option<(usize, String)> {
        if self.ast.kind(n) != Some(SyntaxKind::FieldExpr) {
            return None;
        }
        let base = self.ast.nodes(n).next()?;
        let id = *self.res.locals.get(&base)?;
        let member = self.ast.tokens(n).last()?;
        Some((id, self.ast.text(member).to_string()))
    }

    /// Site 2: once argument list `list` of call `call` has decided the
    /// call's variables, each argument and the receiver is judged again;
    /// one that is now too deep is reported and recorded as `Unknown`. A
    /// call with such an argument, or with one already `Unknown` for a
    /// chain, is then not judged ([`Self::judge_depth`]): the expected
    /// type its parameter gave the argument may have decided the call's
    /// variables from the argument's chain.
    pub(super) fn judge_args_depth(&mut self, list: u32) {
        let Some(call) = self.frames.last().map(|f| f.node) else {
            return;
        };
        let ast = self.ast;
        let receiver = ast
            .nodes(call)
            .next()
            .filter(|&c| ast.kind(c) == Some(SyntaxKind::FieldExpr))
            .and_then(|c| ast.nodes(c).next());
        let args = ast.nodes(list).filter_map(|a| ast.nodes(a).next());
        let mut hit = false;
        for e in receiver.into_iter().chain(args) {
            if self.deep_unknown.contains(&e) {
                hit = true;
                continue;
            }
            let Some(&i) = self.node_ty_at.get(&e) else {
                continue;
            };
            let (tab, env, rooted) = (&self.tab, self.env, &mut self.deep_rooted);
            if !self
                .node_tys
                .get(i)
                .is_some_and(|(_, t)| deep_chain(tab, env, rooted, t))
            {
                continue;
            }
            self.error(
                "type-refinement-chain-excessive",
                ast.span(e),
                MESSAGE.to_string(),
            );
            if let Some(entry) = self.node_tys.get_mut(i) {
                entry.1 = Ty::Unknown;
            }
            self.deep_unknown.insert(e);
            hit = true;
        }
        if hit {
            self.silent_calls.insert(call);
        }
    }

    /// Site 3: a name bound by a pattern to `ty`, before `ty` is resolved.
    /// Too deep, it is reported at the name and bound as `Unknown`.
    pub(super) fn judge_binding_depth(&mut self, p: u32, ty: &Ty) -> bool {
        if !self.deep_chain(ty) {
            return false;
        }
        self.error(
            "type-refinement-chain-excessive",
            self.ast.span(p),
            MESSAGE.to_string(),
        );
        true
    }
}
