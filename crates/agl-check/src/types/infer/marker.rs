//! What `@noalloc` and `@notrap` share (DOC-SPEC 5 "Attributes"): the
//! marked functions of a file, whether a function carries a mark, and what
//! an interface method runs for a type.

use super::Walk;
use crate::items::Item;
use crate::types::ty::{Bound, Def, Tri, Ty};
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Punct, Span, SyntaxKind, TokenKind, WalkEvent};

/// What running `iface.member` on a value runs, for one mark.
pub(super) enum Runs {
    /// Built-in code, or an `impl` method that carries the mark.
    Clean,
    /// Code no mark covers, as a message names it: an unmarked `impl`
    /// method, one chosen through a bound or a union, a library type's.
    Unmarked(String),
    /// The type is not known, or has no such method, which is reported.
    Unknown,
}

/// The interface method that `op` runs on a type that is not built in, for
/// an operator a package can define.
pub(super) fn operator_method(op: Punct) -> Option<(&'static str, &'static str)> {
    match op {
        Punct::Plus => Some(("Add", "add")),
        Punct::Minus => Some(("Sub", "sub")),
        Punct::Star => Some(("Mul", "mul")),
        Punct::Lt | Punct::Le | Punct::Gt | Punct::Ge => Some(("Ord", "cmp")),
        _ => None,
    }
}

/// Error `code` at `span` in function `name`, which `attr` marks `@mark`.
pub(super) fn report(
    code: &'static str,
    span: Span,
    what: String,
    mark: &str,
    (name, attr): (&str, Span),
) -> Diagnostic {
    let mut d = Diagnostic::error(code, span, what);
    d.related.push(Related {
        span: attr,
        message: format!("`{name}` is marked `@{mark}` here"),
    });
    d
}

impl Walk<'_, '_> {
    /// Each function and method of the file marked `@attr`, with the
    /// attribute's node.
    pub(super) fn marked_fns(&self, attr: &str) -> Vec<(u32, u32)> {
        let ast = self.ast;
        let Some(root) = ast.tree().root() else {
            return Vec::new();
        };
        (ast.tree().preorder_from(root))
            .filter_map(|e| match e {
                WalkEvent::Enter(n) if ast.kind(n) == Some(SyntaxKind::FnDecl) => {
                    ast.attribute(n, attr).map(|a| (n, a))
                }
                _ => None,
            })
            .collect()
    }

    /// Whether package function or method `it` is declared `@attr`, in this
    /// package or a dependency (NA-11, NT-1).
    pub(super) fn marked(&self, it: &Item, attr: &str) -> bool {
        (self.env.ast(it.unit)).is_some_and(|a| a.attribute(it.node, attr).is_some())
    }

    /// What `iface.member` runs for a value of type `t`. The `impl` is
    /// looked up as lowering does: at `t` as written, then at each base of
    /// its refinement chain, before a built-in one.
    pub(super) fn runs(&self, t: &Ty, iface: &'static str, member: &str, attr: &str) -> Runs {
        let t = self.tab.settle(t);
        if let Ty::Union(_) = &t {
            let tn = self.name_of(&t);
            return Runs::Unmarked(format!("`{iface}.{member}` through the union `{tn}`"));
        }
        let def = Def::Prelude(iface);
        if let Some(imp) = self.env.impl_for(&t, &def) {
            return match imp.methods.get(member) {
                Some(it) if self.marked(it, attr) => Runs::Clean,
                Some(_) => Runs::Unmarked(format!("`{}.{member}`", self.name_of(&t))),
                None => Runs::Unknown,
            };
        }
        if self.env.implements(&t, &Bound::bare(def)) == Tri::No {
            return Runs::Unknown;
        }
        match self.env.root(&t) {
            Ty::Prim(_) | Ty::Unit | Ty::Never => Runs::Clean,
            Ty::Param(_) => {
                let tn = self.name_of(&t);
                Runs::Unmarked(format!("`{iface}.{member}` through the bound on `{tn}`"))
            }
            Ty::Named(Def::Std(..) | Def::Prelude(_), _) => {
                Runs::Unmarked(format!("`{}.{member}`", self.name_of(&t)))
            }
            _ => Runs::Unknown,
        }
    }

    /// Whether `callee` is a function value: a local, or an expression of
    /// function type that names no item.
    pub(super) fn fn_value(&self, callee: u32) -> bool {
        self.res.locals.contains_key(&callee)
            || self
                .resolved_ty_of(callee)
                .is_some_and(|t| matches!(self.tab.settle(&t), Ty::Fn(..)))
    }

    /// Where a call is reported: a method's or a qualified name's last
    /// name, so the report does not hold its receiver's own.
    pub(super) fn callee_span(&self, callee: u32) -> Span {
        let ast = self.ast;
        if ast.kind(callee) == Some(SyntaxKind::FieldExpr)
            && let Some(t) = ast.tokens(callee).last()
        {
            return ast.token_span(t);
        }
        ast.span(callee)
    }

    /// The operator token of operator expression `n`.
    pub(super) fn operator_span(&self, n: u32) -> Span {
        let ast = self.ast;
        (ast.tokens(n))
            .find(|&k| matches!(ast.token(k).map(|k| k.kind), Some(TokenKind::Punct(_))))
            .map_or(ast.span(n), |k| ast.token_span(k))
    }

    /// Whether expression `e` is a `Seq`.
    pub(super) fn is_seq(&self, e: u32) -> bool {
        self.resolved_ty_of(e).is_some_and(|t| {
            let t = self.env.root(&self.tab.settle(&t));
            matches!(t, Ty::Named(Def::Prelude("Seq"), _))
        })
    }

    /// The first token of node `n`: a statement's keyword.
    pub(super) fn first_token_span(&self, n: u32) -> Span {
        let ast = self.ast;
        (ast.tokens(n).next()).map_or(ast.span(n), |t| ast.token_span(t))
    }
}
