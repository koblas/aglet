//! `type-error-never-returned`: an error type a function declares and never
//! returns (spec section 9, "Dropping an error"). Design note 1097.
//!
//! The errors a body returns are read from each value it ends or returns
//! with, and from each `?`, with the type each has before it is widened to
//! the declared result. Whatever is not known makes the rule silent.

use super::dropped::End;
use super::{Walk, unread};
use crate::types::ty::{Def, Ty, has_unknown};
use agl_syntax::SyntaxKind;

/// The errors one body returns.
#[derive(Default)]
struct Returned {
    errors: Vec<Ty>,
    /// The body has a way out other than a call of its own function.
    ends: bool,
}

impl Walk<'_, '_> {
    /// Judges each function and method of the file with a body, outside
    /// test files.
    pub(super) fn never_returned(&mut self) {
        let declared = std::mem::take(&mut self.declared);
        if !self.errors_kept() {
            return;
        }
        for (f, result) in declared {
            let Ty::Named(Def::Prelude("Result"), args) = self.tab.settle(&result) else {
                continue;
            };
            let (Some(ok), Some(error)) = (args.first(), args.get(1)) else {
                continue;
            };
            let Some(body) = self.ast.node_of(f, SyntaxKind::Block) else {
                continue;
            };
            if self.fixed_result(f) || self.has_error(self.ast.span(body)) {
                continue;
            }
            let Some(returned) = self.returned_errors(f, body).filter(|r| r.ends) else {
                continue;
            };
            let members = error.members();
            let missing: Vec<&Ty> = members
                .iter()
                .filter(|m| matches!(m, Ty::Named(..) | Ty::Prim(_) | Ty::Tuple(_) | Ty::Unit))
                .filter(|m| !returned.errors.iter().any(|t| self.covers(t, m)))
                .collect();
            if missing.is_empty() {
                continue;
            }
            let message = if missing.len() == members.len() {
                format!(
                    "this function never returns an error: make its result `{}`, not a `Result`",
                    self.name_of(ok)
                )
            } else {
                let names: Vec<String> = (missing.iter())
                    .map(|m| format!("`{}`", self.name_of(m)))
                    .collect();
                let it = if names.len() == 1 { "it" } else { "them" };
                format!(
                    "this function never returns the error {}: take {it} out of its result",
                    names.join(" or ")
                )
            };
            let at = (self.ast.nodes(f))
                .filter(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type))
                .last()
                .unwrap_or(f);
            self.error("type-error-never-returned", self.ast.span(at), message);
        }
    }

    /// Whether something other than its body decides the result of function
    /// `f`: it is `main`, or an `impl` line of its package relies on it.
    fn fixed_result(&self, f: u32) -> bool {
        let ast = self.ast;
        let named_main =
            ast.owner(f).is_none() && ast.lower(f).is_some_and(|t| matches!(ast.text(t), "main"));
        let package = self.env.pkg.package_of(self.unit);
        named_main
            || (self.env.relied.lines(self.unit, f).iter())
                .any(|r| self.env.pkg.package_of(r.line.unit) == package)
    }

    /// The errors `body` of function `f` returns; `None` when it has a
    /// `todo`, or an error type in it is not known.
    fn returned_errors(&self, f: u32, body: u32) -> Option<Returned> {
        let mut out = Returned::default();
        self.add_values(f, body, &mut out)?;
        // Each node, with whether a closure holds it.
        let mut work = vec![(body, false)];
        while let Some((n, closure)) = work.pop() {
            let kind = self.ast.kind(n)?;
            let value = match kind {
                SyntaxKind::TodoExpr => return None,
                SyntaxKind::ReturnStmt | SyntaxKind::TryExpr if !closure => {
                    self.ast.nodes(n).next()
                }
                _ => None,
            };
            if let Some(v) = value {
                self.add_values(f, v, &mut out)?;
            }
            let closure = closure || kind == SyntaxKind::Lambda;
            work.extend(self.ast.nodes(n).map(|c| (c, closure)));
        }
        Some(out)
    }

    /// Adds the error types of the values `n` may have.
    fn add_values(&self, f: u32, n: u32, out: &mut Returned) -> Option<()> {
        for end in self.ends(n) {
            let End::Value(v) = end else { continue };
            if self.calls(v, f) {
                continue;
            }
            out.ends = true;
            if self.result_ctor(v, "Ok").is_some() {
                continue;
            }
            let error = match self.result_ctor(v, "Err") {
                Some(x) => self.type_at(x)?,
                None => match self.type_at(v)? {
                    Ty::Named(Def::Prelude("Result"), args) => args.get(1)?.clone(),
                    // `?` on an `Option`, in a body with its own error.
                    _ => return None,
                },
            };
            if has_unknown(&error, 0) {
                return None;
            }
            out.errors.extend(error.members());
        }
        Some(())
    }

    /// Whether `v` is a call of function `f` of this file.
    fn calls(&self, v: u32, f: u32) -> bool {
        let v = unread::bare(self.ast, v);
        self.ast.kind(v) == Some(SyntaxKind::CallExpr)
            && (self.ast.nodes(v).next())
                .and_then(|c| self.facts.items.get(&c))
                .is_some_and(|it| it.unit == self.unit && it.node == f)
    }

    /// Whether an error of type `t` may be one of member `m`: the same type,
    /// whatever its type arguments, or a level of one refinement.
    fn covers(&self, t: &Ty, m: &Ty) -> bool {
        let same = |a: &Ty, b: &Ty| match (a, b) {
            (Ty::Named(a, _), Ty::Named(b, _)) => a == b,
            _ => a == b,
        };
        same(t, m) || same(&self.env.root(t), &self.env.root(m))
    }
}
