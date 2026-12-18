//! `@noalloc` bodies (DOC-SPEC 10, "Allocation contract"; design 638):
//! `contract-allocation-forbidden` at each place where a marked function's
//! body or contract clauses allocate.
//!
//! The walk is local (NA-1): a call to a marked function allocates nothing
//! here, since its own body is checked where it is declared. The sites,
//! each reported once at its own span:
//! - a list literal, the empty one included (NA-4);
//! - an f-string with a placeholder;
//! - a function literal that captures a binding from outside it, each
//!   nested one included;
//! - a constructor whose value, as built, is of a recursive sum type
//!   (NA-10);
//! - a call of anything but a function or method marked `@noalloc`: every
//!   library function not on the marked list (NA-2, NA-14), a function value (NA-3), an interface or a
//!   bound (NA-5); a dependency's marked function counts (NA-11);
//! - `+ - * < <= > >=` that runs a package `impl` method not marked, or
//!   goes through a bound (NA-5);
//! - a `for` over a `Seq` (NA-9).
//!
//! Not walked: `todo` and an `assert`'s message, built only on the way to
//! a trap (NA-8). Not reported: a value whose type is unknown, a call whose
//! callee did not resolve, and a literal already reported for what it
//! captures.

use super::{Walk, is_expr};
use crate::items::Item;
use crate::types::ty::{Def, Ty};
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Keyword, Punct, Span, SyntaxKind, TokenKind, WalkEvent};
use std::collections::HashMap;

const CODE: &str = "contract-allocation-forbidden";

/// The diagnostics that already report what a literal captures.
const CAPTURE_CODES: &[&str] = &[
    "closure-resource-capture-forbidden",
    "closure-capability-capture-forbidden",
];

/// One allocation: where, and what the message says of it.
struct Site {
    span: Span,
    what: String,
    /// `what` names a call and the callee's missing marker; any other
    /// site's message adds the marked function's.
    call: bool,
}

impl Site {
    fn allocates(span: Span, what: String) -> Option<Site> {
        Some(Site {
            span,
            what,
            call: false,
        })
    }

    fn calls(span: Span, what: String) -> Option<Site> {
        Some(Site {
            span,
            what,
            call: true,
        })
    }
}

fn within(inner: Span, outer: Span) -> bool {
    inner.start >= outer.start && inner.end <= outer.end
}

impl Walk<'_, '_> {
    /// Reports each allocation site of every `@noalloc` function or method
    /// of the file. Runs once the file is typed.
    pub(super) fn noalloc(&mut self) {
        let ast = self.ast;
        let Some(root) = ast.tree().root() else {
            return;
        };
        let marked: Vec<(u32, u32)> = (ast.tree().preorder_from(root))
            .filter_map(|e| match e {
                WalkEvent::Enter(n) if ast.kind(n) == Some(SyntaxKind::FnDecl) => {
                    ast.attribute(n, "noalloc").map(|a| (n, a))
                }
                _ => None,
            })
            .collect();
        if marked.is_empty() {
            return;
        }
        let binders: HashMap<usize, u32> = self.res.binds.iter().map(|(&n, &id)| (id, n)).collect();
        for (f, attr) in marked {
            self.noalloc_fn(f, attr, &binders);
        }
    }

    /// Reports the sites of marked function `f`, whose attribute is `attr`.
    fn noalloc_fn(&mut self, f: u32, attr: u32, binders: &HashMap<usize, u32>) {
        let ast = self.ast;
        let name = ast.lower(f).map_or("", |t| ast.text(t)).to_string();
        let mut sites: Vec<Site> = Vec::new();
        let mut parents: Vec<u32> = Vec::new();
        let mut skipped: Option<u32> = None;
        for e in ast.tree().preorder_from(f) {
            match e {
                WalkEvent::Enter(n) => {
                    let parent = parents.last().copied();
                    parents.push(n);
                    if skipped.is_some() {
                        continue;
                    }
                    if self.not_walked(n, parent) {
                        skipped = Some(n);
                        continue;
                    }
                    if let Some(site) = self.alloc_site(n, parent, binders) {
                        sites.push(site);
                    }
                }
                WalkEvent::Leave(n) => {
                    parents.pop();
                    if skipped == Some(n) {
                        skipped = None;
                    }
                }
                WalkEvent::Token(_) => {}
            }
        }
        let attr_span = ast.span(attr);
        for s in sites {
            let what = if s.call {
                s.what
            } else {
                format!("{}, and `{name}` is marked `@noalloc`", s.what)
            };
            let mut d = Diagnostic::error(CODE, s.span, what);
            d.related.push(Related {
                span: attr_span,
                message: format!("`{name}` is marked `@noalloc` here"),
            });
            self.out.push(d);
        }
    }

    /// Whether node `n`, a child of `parent`, is left out of the walk with
    /// everything in it: the attribute, `todo`, and an `assert`'s message
    /// (NA-8).
    fn not_walked(&self, n: u32, parent: Option<u32>) -> bool {
        let ast = self.ast;
        match ast.kind(n) {
            Some(SyntaxKind::Attribute | SyntaxKind::TodoExpr) => true,
            Some(k) if is_expr(k) => parent.is_some_and(|p| {
                ast.kind(p) == Some(SyntaxKind::AssertStmt)
                    && ast.nodes(p).find(|&c| ast.kind(c).is_some_and(is_expr)) != Some(n)
            }),
            _ => false,
        }
    }

    /// The span and message of the allocation at node `n`, a child of
    /// `parent`, if it is one.
    fn alloc_site(
        &self,
        n: u32,
        parent: Option<u32>,
        binders: &HashMap<usize, u32>,
    ) -> Option<Site> {
        let ast = self.ast;
        match ast.kind(n)? {
            SyntaxKind::ListExpr => {
                Site::allocates(ast.span(n), "this list literal allocates".into())
            }
            SyntaxKind::StringLit if ast.node_of(n, SyntaxKind::Interp).is_some() => {
                Site::allocates(ast.span(n), "this f-string allocates".into())
            }
            SyntaxKind::Lambda => self.capture_site(n, binders),
            SyntaxKind::CallExpr => self.call_site(n),
            SyntaxKind::NameExpr | SyntaxKind::FieldExpr => {
                // A constructor's callee and a member's base are judged
                // with their call or member.
                let first = parent.and_then(|p| {
                    matches!(
                        ast.kind(p),
                        Some(SyntaxKind::CallExpr | SyntaxKind::FieldExpr)
                    )
                    .then(|| ast.nodes(p).next())
                    .flatten()
                });
                if first == Some(n) {
                    return None;
                }
                self.ctor_site(n, n)
            }
            SyntaxKind::BinExpr => self.operator_site(n),
            SyntaxKind::ForStmt => self.seq_for_site(n),
            _ => None,
        }
    }

    /// A function literal that captures a binding from outside it, unless
    /// a capture diagnostic already reports it.
    fn capture_site(&self, lambda: u32, binders: &HashMap<usize, u32>) -> Option<Site> {
        let ast = self.ast;
        let span = ast.span(lambda);
        let captured = ast.tree().preorder_from(lambda).find_map(|e| match e {
            // A literal binds no `self`: one inside it is the method's.
            WalkEvent::Enter(m)
                if ast.kind(m) == Some(SyntaxKind::NameExpr)
                    && ast.has_keyword(m, Keyword::SelfValue) =>
            {
                Some(m)
            }
            WalkEvent::Enter(m) => {
                let id = self.res.locals.get(&m)?;
                let b = binders.get(id)?;
                (!within(ast.span(*b), span)).then_some(m)
            }
            _ => None,
        })?;
        let reported = self
            .out
            .iter()
            .any(|d| CAPTURE_CODES.contains(&d.code) && within(d.span, span));
        if reported {
            return None;
        }
        let at = ast
            .tokens(lambda)
            .next()
            .map_or(span, |t| ast.token_span(t));
        let name = ast.one_line(ast.span(captured));
        Site::allocates(
            at,
            format!("this closure captures `{name}`, so it allocates"),
        )
    }

    /// Call `call`: a constructor's value, or a call of anything but a
    /// marked function.
    fn call_site(&self, call: u32) -> Option<Site> {
        let ast = self.ast;
        let callee = ast.nodes(call).next()?;
        let f = &self.facts;
        if f.ctors.contains_key(&callee) || f.std_ctors.contains_key(&callee) {
            return self.ctor_site(callee, call);
        }
        if f.conversions.contains_key(&callee) || f.refine_of.contains_key(&callee) {
            return None;
        }
        let name = if let Some(it) = f.items.get(&callee) {
            if self.marked(it) {
                return None;
            }
            ast.one_line(ast.span(callee))
        } else if let Some(s) = f.std.get(&callee) {
            if self.env.std.noalloc(s.owner, &s.name) {
                return self.marked_std_site(s.owner, &s.name, callee, call);
            }
            format!("{}.{}", s.owner, s.name)
        } else if let Some(d) = f.dispatch.get(&callee) {
            let iface = self.name_of(&Ty::Named(d.iface.clone(), Vec::new()));
            format!("{iface}.{}", d.member)
        } else if self.fn_value(callee) {
            ast.one_line(ast.span(callee))
        } else {
            return None;
        };
        Site::calls(
            self.callee_span(callee),
            format!("this calls `{name}`, which is not marked `@noalloc`"),
        )
    }

    /// Call `call` of library member `owner.name`, marked `@noalloc`
    /// (NA-14): a site only when its `Option` result, as built, is of a
    /// recursive sum type (NA-16), or when it looks up a key whose ordering
    /// runs a `cmp` not marked (NA-17).
    fn marked_std_site(&self, owner: &str, name: &str, callee: u32, call: u32) -> Option<Site> {
        let at = self.callee_span(callee);
        if let Some(t) = self.resolved_ty_of(call) {
            let t = self.tab.settle(&t);
            let option = matches!(self.env.root(&t), Ty::Named(Def::Prelude("Option"), _));
            if option && self.env.recursive_sum(&t) {
                let tn = self.name_of(&t);
                let what = format!(
                    "this `{owner}.{name}` builds a value of the recursive type `{tn}`, which allocates"
                );
                return Site::allocates(at, what);
            }
        }
        if !matches!((owner, name), ("Map", "get" | "has") | ("Set", "has")) {
            return None;
        }
        let base = self.ast.nodes(callee).next()?;
        let t = self.tab.settle(&self.resolved_ty_of(base)?);
        let Ty::Named(Def::Prelude("Map" | "Set"), args) = self.env.root(&t) else {
            return None;
        };
        let by = self.unmarked_member(args.first()?, "Ord", "cmp")?;
        Site::calls(
            at,
            format!(
                "this `{owner}.{name}` compares keys with {by}, which is not marked `@noalloc`"
            ),
        )
    }

    /// The method `iface.member` that a value of `t` runs when it is not
    /// marked `@noalloc`, named: through a bound, a package type's `impl`
    /// method not marked, or a library type's, which no marker covers
    /// (NA-5). `None` when it is built in or marked.
    fn unmarked_member(&self, t: &Ty, iface: &'static str, member: &str) -> Option<String> {
        let t = self.tab.settle(t);
        match self.env.root(&t) {
            Ty::Param(_) => {
                let tn = self.name_of(&t);
                Some(format!("`{iface}.{member}` through the bound on `{tn}`"))
            }
            Ty::Named(Def::Pkg { .. }, _) => {
                let imp = self.env.impl_for(&t, &Def::Prelude(iface))?;
                let it = imp.methods.get(member)?;
                (!self.marked(it)).then(|| format!("`{}.{member}`", self.name_of(&t)))
            }
            Ty::Named(Def::Std(..), _) => Some(format!("`{}.{member}`", self.name_of(&t))),
            _ => None,
        }
    }

    /// Whether `callee` is a function value: a local, or an expression of
    /// function type that names no item.
    fn fn_value(&self, callee: u32) -> bool {
        self.res.locals.contains_key(&callee)
            || self
                .resolved_ty_of(callee)
                .is_some_and(|t| matches!(self.tab.settle(&t), Ty::Fn(..)))
    }

    /// Where a call is reported: a method's or a qualified name's last
    /// name, so the report does not hold its receiver's own.
    fn callee_span(&self, callee: u32) -> Span {
        let ast = self.ast;
        if ast.kind(callee) == Some(SyntaxKind::FieldExpr)
            && let Some(t) = ast.tokens(callee).last()
        {
            return ast.token_span(t);
        }
        ast.span(callee)
    }

    /// Constructor `ctor`, whose value is node `value`'s: a site when that
    /// value is of a recursive sum type as built.
    fn ctor_site(&self, ctor: u32, value: u32) -> Option<Site> {
        let f = &self.facts;
        if !f.ctors.contains_key(&ctor) && !f.std_ctors.contains_key(&ctor) {
            return None;
        }
        let t = self.tab.settle(&self.resolved_ty_of(value)?);
        if !self.env.recursive_sum(&t) {
            return None;
        }
        let ast = self.ast;
        let name = ast.one_line(ast.span(ctor));
        let tn = self.name_of(&t);
        Site::allocates(
            self.callee_span(ctor),
            format!("this `{name}` builds a value of the recursive type `{tn}`, which allocates"),
        )
    }

    /// Operator expression `n` when it runs a package `impl` method not
    /// marked or a library type's method, or goes through a bound (NA-5).
    fn operator_site(&self, n: u32) -> Option<Site> {
        let t = self.facts.ops.get(&n)?;
        let op = self.punct(n)?;
        let (iface, member) = match op {
            Punct::Plus => ("Add", "add"),
            Punct::Minus => ("Sub", "sub"),
            Punct::Star => ("Mul", "mul"),
            Punct::Lt | Punct::Le | Punct::Gt | Punct::Ge => ("Ord", "cmp"),
            _ => return None,
        };
        let ast = self.ast;
        let at = (ast.tokens(n))
            .find(|&k| matches!(ast.token(k).map(|k| k.kind), Some(TokenKind::Punct(_))))
            .map_or(ast.span(n), |k| ast.token_span(k));
        let sym = ast.one_line(at);
        let name = self.unmarked_member(t, iface, member)?;
        Site::calls(
            at,
            format!("this `{sym}` calls {name}, which is not marked `@noalloc`"),
        )
    }

    /// `for` statement `n` when it iterates a `Seq` (NA-9).
    fn seq_for_site(&self, n: u32) -> Option<Site> {
        let ast = self.ast;
        let iter = ast.nodes(n).find(|&c| ast.kind(c).is_some_and(is_expr))?;
        let t = self.tab.settle(&self.resolved_ty_of(iter)?);
        if !matches!(self.env.root(&t), Ty::Named(Def::Prelude("Seq"), _)) {
            return None;
        }
        let at = ast
            .tokens(n)
            .next()
            .map_or(ast.span(n), |k| ast.token_span(k));
        Site::allocates(at, "this `for` over a `Seq` allocates".into())
    }

    /// Whether package function or method `it` is declared `@noalloc`, in
    /// this package or a dependency (NA-11).
    fn marked(&self, it: &Item) -> bool {
        (self.env.ast(it.unit)).is_some_and(|a| a.attribute(it.node, "noalloc").is_some())
    }
}
