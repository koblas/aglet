//! `old(e)` in an `ensures` clause (DOC-SPEC 12): `e`'s value on entry,
//! of `e`'s type, so an operator on it dispatches as on `e` (design 142).
//!
//! - `old` with other than one argument is E0200 at the call (OL-1).
//! - `result` inside `old` is E0200 at that `result`: it has no value on
//!   entry (OL-1).
//! - A name bound inside the clause, outside the `old`, is E0200 at that
//!   name inside it: it has no value on entry either (OL-4).
//! - A local or a package item named `old` or `result` is that name
//!   (OL-2). The checker records which calls are the `old` form and which
//!   names are the clause's `result` ([`super::Facts::old_calls`]); lowering
//!   reads that record.
//! - `old(old(e))` is `old(e)` (OL-3).

use super::{Walk, is_expr};
use crate::types::ty::Ty;
use agl_syntax::{Span, SyntaxKind};
use std::collections::HashSet;

impl Walk<'_, '_> {
    /// The type of call `n` when it is the `old` form of an `ensures`
    /// clause, reporting a malformed one; `None` for any other call.
    /// `errs_at`: how many diagnostics were out when the call opened.
    pub(super) fn old_form(&mut self, n: u32, errs_at: usize) -> Option<Ty> {
        if self.ensures == 0 || !self.is_old_call(n) {
            return None;
        }
        self.facts.old_calls.insert(n);
        let args: Vec<u32> = self
            .ast
            .node_of(n, SyntaxKind::ArgList)
            .map(|l| {
                self.ast
                    .nodes(l)
                    .filter(|&a| {
                        matches!(
                            self.ast.kind(a),
                            Some(SyntaxKind::Arg | SyntaxKind::ArgRest)
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let arg = match args.as_slice() {
            [a] if !super::update::is_rest(&self.ast, *a) => self
                .ast
                .nodes(*a)
                .find(|&c| self.ast.kind(c).is_some_and(is_expr)),
            _ => None,
        };
        let Some(arg) = arg else {
            self.error(
                "call-arguments-mismatch",
                self.ast.span(n),
                "`old` takes one expression: the one whose value on entry it reads".to_string(),
            );
            return Some(Ty::Unknown);
        };
        if let Some((at, msg)) = self.entry_fault(arg) {
            // The name's one report: a type error at it inside the call
            // has the same root cause.
            let span = self.ast.span(at);
            self.drop_errors_at(errs_at, span);
            self.error("type-value-mismatch", span, msg);
            return Some(Ty::Unknown);
        }
        let t = self
            .node_tys
            .iter()
            .rev()
            .find(|(m, _)| *m == arg)
            .map_or(Ty::Unknown, |(_, t)| t.clone());
        Some(t)
    }

    /// Whether the node being typed is inside the argument of an `old`
    /// form.
    pub(super) fn in_old_form(&self) -> bool {
        self.frames
            .iter()
            .any(|f| f.kind == Some(SyntaxKind::CallExpr) && self.is_old_call(f.node))
    }

    /// Drops the diagnostics at `span` reported since the first `from`.
    fn drop_errors_at(&mut self, from: usize, span: Span) {
        let from = from.min(self.out.len());
        let tail = self.out.split_off(from);
        self.out.extend(tail.into_iter().filter(|d| d.span != span));
        self.diag_ix.borrow_mut().reset();
    }

    /// Whether call `n` names `old` with no local or item of that name.
    fn is_old_call(&self, n: u32) -> bool {
        let Some(callee) = self.ast.nodes(n).next() else {
            return false;
        };
        self.ast.kind(callee) == Some(SyntaxKind::NameExpr) && self.is_clause_word(callee, "old")
    }

    /// Whether `NameExpr` `n` is `word`, read as a clause's own word: no
    /// local and no package item has that name.
    fn is_clause_word(&self, n: u32, word: &str) -> bool {
        let Some(t) = self.ast.lower(n) else {
            return false;
        };
        let name = self.ast.text(t);
        name == word
            && !self.res.locals.contains_key(&n)
            && !self.res.shadowed.contains(&n)
            && !self
                .env
                .table(self.module)
                .is_some_and(|tb| tb.lower.contains_key(name))
    }

    /// The first name inside `old` argument `e` that has no value on
    /// entry, with its message: `result`, or a name bound inside the
    /// clause outside `e`. An `old` form within `e` reports its own.
    fn entry_fault(&self, e: u32) -> Option<(u32, String)> {
        let inner = self.clause_bindings(e);
        let mut stack = vec![e];
        while let Some(m) = stack.pop() {
            match self.ast.kind(m) {
                Some(SyntaxKind::NameExpr) if self.is_clause_word(m, "result") => {
                    let msg =
                        "`result` has no value on entry: `old` reads a value as the call found it";
                    return Some((m, msg.to_string()));
                }
                Some(SyntaxKind::NameExpr)
                    if self.res.locals.get(&m).is_some_and(|id| inner.contains(id)) =>
                {
                    let name = self.ast.lower(m).map_or("", |t| self.ast.text(t));
                    let msg = format!(
                        "`{name}` is bound inside the clause, so it has no value on entry for `old` to read"
                    );
                    return Some((m, msg));
                }
                Some(SyntaxKind::CallExpr) if self.is_old_call(m) => continue,
                _ => {}
            }
            let kids: Vec<u32> = self.ast.nodes(m).collect();
            stack.extend(kids.into_iter().rev());
        }
        None
    }

    /// The bindings made inside the enclosing clause but outside `e`, or
    /// outside the outermost `old` form around `e` (OL-3: the inner one
    /// reads what the outer one reads).
    fn clause_bindings(&self, e: u32) -> HashSet<usize> {
        let mut out = HashSet::new();
        let e = self
            .frames
            .iter()
            .find(|f| f.kind == Some(SyntaxKind::CallExpr) && self.is_old_call(f.node))
            .map_or(e, |f| f.node);
        let Some(clause) = self
            .frames
            .iter()
            .rev()
            .find(|f| f.kind == Some(SyntaxKind::Clause))
            .map(|f| f.node)
        else {
            return out;
        };
        let mut stack = vec![clause];
        while let Some(m) = stack.pop() {
            if m == e {
                continue;
            }
            if let Some(&id) = self.res.binds.get(&m) {
                out.insert(id);
            }
            stack.extend(self.ast.nodes(m));
        }
        out
    }
}
