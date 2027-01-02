//! `@notrap` bodies (DOC-SPEC 5, "No-trap contract"; design 938):
//! `contract-trap-forbidden` at each place where a marked function could
//! raise `Assertion`, `Contract`, `Todo` or `Overflow`.
//!
//! The walk is local (NT-1): a call of a marked function is no site, since
//! its own body is checked where it is declared. It proves nothing itself:
//! an integer operation is accepted only where [`Facts::overflow`] says
//! that lowering drops its check. The sites, each reported once:
//! - an `assert`, a `todo`, each `requires` clause of the function and each
//!   `ensures` clause not proved (NT-3), none of them walked;
//! - integer `+ - * /` and negation not proved to fit;
//! - a call of anything but a function or method marked `@notrap`: every
//!   library function (NT-2), a foreign one, a function value, a call
//!   through an interface, a bound or a union;
//! - an operator or an f-string placeholder that runs an `impl` method not
//!   marked, or code chosen through a bound or a union (NT-6);
//! - a `for` over a `Seq` (NT-6);
//! - each record made or changed whose invariant is not proved there
//!   (design 937).
//!
//! The walk fails closed: a call it cannot place is a site. A value of
//! unknown type comes from an error, which has its own report, or from code
//! the checker does not see (a dependency that did not load, a library
//! module it does not model), which nothing else reports. Only the whole
//! package tells which, so its use is kept in the file's facts, and
//! [`unknowns`] reports it when no error explains it (NT-11). An operation
//! not proved to fit waits with it when its function has such a value,
//! since the proof may rest on what that value is.
//!
//! [`Facts::overflow`]: super::Facts::overflow

use super::interval::clip;
use super::marker::{Runs, operator_method, report};
use super::{Facts, Walk, is_expr};
use crate::Unit;
use crate::items::ItemKind;
use crate::types::invariant::{Proof, site_span};
use crate::types::ty::{Def, Ty};
use agl_ir::Overflow;
use agl_syntax::diag::Severity;
use agl_syntax::{Diagnostic, Keyword, Punct, Span, SyntaxKind, WalkEvent};

const CODE: &str = "contract-trap-forbidden";

const ATTR: &str = "notrap";

/// One place that can trap: its span, and its message.
struct Site {
    span: Span,
    what: String,
    says: Says,
}

/// What a site's message is about.
enum Says {
    /// The marked function's own code: the message ends by naming it.
    Own,
    /// The function called, which is not marked.
    Callee,
    /// A value of unknown type: a site only if no error left it so.
    Unknown,
    /// An operation not proved to fit. The proof may be missing only
    /// because a value of the function has an unknown type.
    Unproved,
}

impl Site {
    /// A site of the marked function's own.
    fn own(span: Span, what: String) -> Option<Site> {
        Some(Site {
            span,
            what,
            says: Says::Own,
        })
    }

    /// `this` runs code chosen by a value of unknown type.
    fn unknown(span: Span, this: &str) -> Option<Site> {
        Some(Site {
            span,
            what: format!("{this} a value whose type the compiler does not know, so it can trap"),
            says: Says::Unknown,
        })
    }

    /// Code run at `span` that is not marked: `this` runs `callee`.
    fn unmarked(span: Span, this: &str, callee: &str) -> Option<Site> {
        Some(Site {
            span,
            what: format!("{this} calls {callee}, which is not marked `@notrap`"),
            says: Says::Callee,
        })
    }
}

/// A use of a value of unknown type in a marked function, or an operation
/// not proved to fit in one that has such a value, for [`unknowns`].
pub(crate) struct Unknown {
    /// The marked function's `FnDecl`.
    pub(crate) f: u32,
    span: Span,
    what: String,
    /// The marked function's name and its attribute's span.
    name: String,
    attr: Span,
}

crate::cache::codec::record!(Unknown {
    f,
    span,
    what,
    name,
    attr,
});

/// Reports each [`Unknown`], when
/// the package has no error that could have left it unknown. Runs once
/// every other pass has reported, and only when every dependency given by
/// a path, a dependency's own included, loaded: `agl check` reports one that did not at its entry, and
/// `agl api` loads none, so neither says what the use runs. `facts` and
/// `out` are by unit.
pub(crate) fn unknowns(units: &[Unit], facts: &[Facts], out: &mut [Vec<Diagnostic>]) {
    // A layout report leaves no type unknown.
    let explains = |d: &Diagnostic| {
        d.severity == Severity::Error && d.code != CODE && !d.code.starts_with("format-")
    };
    let mut reports = (units.iter().flat_map(|u| &u.diagnostics)).chain(out.iter().flatten());
    if reports.any(explains) {
        return;
    }
    for (f, o) in facts.iter().zip(out) {
        for u in &f.notrap {
            let what = marked_too(&u.what, &u.name);
            o.push(report(CODE, u.span, what, ATTR, (&u.name, u.attr)));
        }
    }
}

/// `what`, ending by naming the marked function.
fn marked_too(what: &str, name: &str) -> String {
    format!("{what}, and `{name}` is marked `@notrap`")
}

impl Walk<'_, '_> {
    /// Reports each site of every `@notrap` function or method of the
    /// file. Runs once the file is typed and its proofs are settled.
    pub(super) fn notrap(&mut self) {
        let marked = self.marked_fns(ATTR);
        if marked.is_empty() {
            return;
        }
        // Reported once every function is walked: a site is judged by the
        // file's other reports.
        let mut found = Vec::new();
        let mut unknown = Vec::new();
        for (f, attr) in marked {
            self.notrap_fn(f, attr, &mut found, &mut unknown);
        }
        self.out.extend(found);
        self.facts.notrap = unknown;
    }

    /// Adds to `found` a report for each site of marked function `f`,
    /// whose attribute is `attr`, and to `unknown` each that rests on a
    /// value of unknown type.
    fn notrap_fn(
        &self,
        f: u32,
        attr: u32,
        found: &mut Vec<Diagnostic>,
        unknown: &mut Vec<Unknown>,
    ) {
        let ast = self.ast;
        let name = ast.lower(f).map_or("", |t| ast.text(t));
        let mut skipped: Option<u32> = None;
        // Whether a proof could be missing for want of a type.
        let unsure = std::cell::LazyCell::new(|| {
            ast.tree().preorder_from(f).any(|e| {
                matches!(e, WalkEvent::Enter(n)
                    if ast.kind(n).is_some_and(is_expr)
                        && self.unknown_at(n)
                        && !self.is_qualifier(n))
            })
        });
        for e in ast.tree().preorder_from(f) {
            let n = match e {
                WalkEvent::Enter(n) if skipped.is_none() => n,
                WalkEvent::Leave(n) if skipped == Some(n) => {
                    skipped = None;
                    continue;
                }
                _ => continue,
            };
            if ast.kind(n).is_some_and(is_leaf) {
                skipped = Some(n);
            }
            let attr = ast.span(attr);
            // A call of what is not marked is one site, whatever it changes.
            let sites = match self.trap_site(n) {
                Some(site) => vec![site],
                None => self.invariant_traps(n),
            };
            for site in sites {
                let waits = match site.says {
                    Says::Unknown => true,
                    Says::Unproved => *unsure,
                    Says::Own | Says::Callee => false,
                };
                let what = match site.says {
                    _ if waits => {
                        unknown.push(Unknown {
                            f,
                            span: site.span,
                            what: site.what,
                            name: name.to_string(),
                            attr,
                        });
                        continue;
                    }
                    Says::Callee => site.what,
                    Says::Own | Says::Unknown | Says::Unproved => marked_too(&site.what, name),
                };
                found.push(report(CODE, site.span, what, ATTR, (name, attr)));
            }
        }
    }

    /// A site for each record that node `n` makes or changes and whose
    /// invariant is not proved there (design 937).
    fn invariant_traps(&self, n: u32) -> Vec<Site> {
        let Some(checks) = self.facts.invariants.get(&n) else {
            return Vec::new();
        };
        let ast = self.ast;
        let span = site_span(&ast, n);
        (checks.records.iter())
            .filter(|r| r.proof == Proof::Checked)
            .filter_map(|r| {
                let inv = self.env.invariant(&r.ty)?;
                let decl = self.env.ast(inv.unit)?;
                let clause = clip(&decl.one_line(decl.span(inv.clause)), 80);
                let tn = self.name_of(&r.ty);
                let what = if r.place.is_none() {
                    format!(
                        "this `{}(…)` can trap with `Contract`: its `{clause}` is not proved",
                        ast.one_line(span)
                    )
                } else {
                    let this = match ast.kind(n) {
                        Some(SyntaxKind::AssignStmt) => "assignment",
                        _ => "call",
                    };
                    format!(
                        "this {this} can trap with `Contract`: the `{clause}` of `{tn}` is not proved after it"
                    )
                };
                Some(Site {
                    span,
                    what,
                    says: Says::Unproved,
                })
            })
            .collect()
    }

    /// The site at node `n`, if it is one.
    fn trap_site(&self, n: u32) -> Option<Site> {
        let ast = self.ast;
        let can = |what: &str, kind: &str| {
            Site::own(ast.span(n), format!("this {what} can trap with `{kind}`"))
        };
        match ast.kind(n)? {
            SyntaxKind::AssertStmt => can("`assert`", "Assertion"),
            SyntaxKind::TodoExpr => can("`todo`", "Todo"),
            SyntaxKind::Clause if ast.has_keyword(n, Keyword::Requires) => {
                can("`requires` clause", "Contract")
            }
            SyntaxKind::Clause
                if ast.has_keyword(n, Keyword::Ensures)
                    && !self.facts.ensures_proved.contains(&n) =>
            {
                can("`ensures` clause", "Contract")
            }
            SyntaxKind::BinExpr | SyntaxKind::PrefixExpr => self.operator_trap(n),
            SyntaxKind::CallExpr => self.call_trap(n),
            SyntaxKind::Interp => self.placeholder_trap(n),
            SyntaxKind::ForStmt => self.for_trap(n),
            _ => None,
        }
    }

    /// Operator expression `n`: integer arithmetic not proved to fit, or
    /// an operator that runs an `impl` method not marked.
    fn operator_trap(&self, n: u32) -> Option<Site> {
        let ast = self.ast;
        let op = self.punct(n)?;
        let prefix = ast.kind(n) == Some(SyntaxKind::PrefixExpr);
        let method = match op {
            Punct::Minus if prefix => None,
            Punct::Slash => None,
            _ => Some(operator_method(op)?),
        };
        let operands = || ast.nodes(n).filter(|&e| ast.kind(e).is_some_and(is_expr));
        // An operand with an error, a divisor that may be zero included, has
        // its own report.
        let wrong = |e| self.mismatched_at(e) || self.error_at(ast.span(e));
        if self.op_errs.contains(&n) || operands().any(wrong) {
            return None;
        }
        let at = self.operator_span(n);
        let sym = ast.one_line(at);
        let unknown = || Site::unknown(at, &format!("this `{sym}` takes"));
        // The recorded type is the known operand's when only one is known.
        if operands().any(|e| self.unknown_at(e)) {
            return unknown();
        }
        let root = |t: &Ty| self.env.root(&self.tab.settle(t));
        let Some(t) = self.facts.arith_ty(n) else {
            return unknown();
        };
        if self.facts.overflow(n, root) == Overflow::Checked && op_is_arith(op) {
            let tn = self.name_of(&root(t));
            let what = format!(
                "this `{sym}` can trap with `Overflow`: its result is not proved to fit `{tn}`"
            );
            return Some(Site {
                span: at,
                what,
                says: Says::Unproved,
            });
        }
        let (iface, member) = method?;
        match self.runs(t, &Def::Prelude(iface), member, ATTR) {
            Runs::Clean => None,
            Runs::Unmarked(name) => Site::unmarked(at, &format!("this `{sym}`"), &name),
            Runs::Unknown => unknown(),
        }
    }

    /// Placeholder `n` of an f-string: the `Show.show` it runs, for its
    /// expression's type as written.
    fn placeholder_trap(&self, n: u32) -> Option<Site> {
        let ast = self.ast;
        let e = ast.nodes(n).find(|&c| ast.kind(c).is_some_and(is_expr))?;
        let at = ast.span(e);
        let runs = match self.facts.show_tys.get(&e) {
            Some(t) => self.runs(t, &Def::Prelude("Show"), "show", ATTR),
            // A literal that is no text shows nothing.
            None if self.resolved_ty_of(e).is_some() && !self.unknown_at(e) => Runs::Clean,
            None => Runs::Unknown,
        };
        match runs {
            Runs::Clean => None,
            Runs::Unmarked(name) => Site::unmarked(at, "this placeholder", &name),
            Runs::Unknown => Site::unknown(at, "this placeholder shows"),
        }
    }

    /// `for` statement `n` when it pulls the items of a `Seq`, or of a
    /// value that may be one.
    fn for_trap(&self, n: u32) -> Option<Site> {
        let ast = self.ast;
        // `for i in a..<b`: its first expression is only a bound.
        let range = ast.tokens(n).any(|t| {
            matches!(
                ast.token(t).map(|k| k.kind),
                Some(agl_syntax::TokenKind::Punct(op)) if op.is_range_op()
            )
        });
        if range {
            return None;
        }
        let iter = ast.nodes(n).find(|&c| ast.kind(c).is_some_and(is_expr))?;
        let at = self.first_token_span(n);
        if self.unknown_at(iter) {
            return Site::unknown(at, "this `for` iterates");
        }
        if !self.is_seq(iter) {
            return None;
        }
        Site::own(at, "this `for` over a `Seq` runs code that can trap".into())
    }

    /// Call `call` of anything but a constructor, a conversion or a marked
    /// function, in the order lowering tells them apart.
    fn call_trap(&self, call: u32) -> Option<Site> {
        let ast = self.ast;
        let callee = ast.nodes(call).next()?;
        let f = &self.facts;
        let at = self.callee_span(callee);
        let text = || format!("`{}`", ast.one_line(ast.span(callee)));
        let unmarked = |name: &str| Site::unmarked(at, "this", name);
        let unknown = || {
            Some(Site {
                span: at,
                what: format!(
                    "this calls {}, which the compiler does not know, so it can trap",
                    text()
                ),
                says: Says::Unknown,
            })
        };
        if self.dep_callees.contains(&callee) {
            let what = format!(
                "this calls {}, from a dependency that is not loaded, so it can trap",
                text()
            );
            return Some(Site {
                span: at,
                what,
                says: Says::Unknown,
            });
        }
        if f.ctors.contains_key(&callee)
            || f.std_ctors.contains_key(&callee)
            || f.conversions.contains_key(&callee)
            || f.refine_of.contains_key(&callee)
        {
            return None;
        }
        // A value of an interface's type holds a call of each method.
        if let Some((Ty::Named(iface, _), of)) = f.iface_makes.get(&callee) {
            let methods = self.env.iface_fn_names(iface);
            return methods
                .iter()
                .find_map(|m| match self.runs(of, iface, m, ATTR) {
                    Runs::Unmarked(by) => Site::unmarked(at, "the value this makes", &by),
                    Runs::Clean | Runs::Unknown => None,
                });
        }
        if let Some(m) = f.test_methods.get(&callee) {
            return unmarked(&format!("`Test.{m}`"));
        }
        if let Some(s) = f.std.get(&callee) {
            return unmarked(&format!("`{}.{}`", s.owner, s.name));
        }
        // A library member the checker does not model; one that a modelled
        // type lacks is reported, and calls nothing.
        if self.std_unknown.contains(&callee) {
            return (!self.error_at(at)).then(|| unmarked(&text())).flatten();
        }
        let constant = (f.items.get(&callee)).is_some_and(|it| it.kind == ItemKind::Const);
        if !constant {
            if let Some(it) = f.items.get(&callee) {
                return if self.marked(it, ATTR) {
                    None
                } else {
                    unmarked(&text())
                };
            }
            if let Some(d) = f.dispatch.get(&callee) {
                let iface = self.name_of(&Ty::Named(d.iface.clone(), Vec::new()));
                return unmarked(&format!("`{iface}.{}`", d.member));
            }
            if f.causes.contains_key(&callee) {
                return unmarked(&text());
            }
            if self.unknown_at(callee) {
                return unknown();
            }
            // `Add.add(a, b)`: a function called through its interface is
            // reported, and calls nothing.
            if self.error_at(at) {
                return None;
            }
        }
        if constant || self.fn_value(callee) {
            let what = format!("this calls the function value {}, which can trap", text());
            return Site::own(at, what);
        }
        unknown()
    }

    /// Whether expression `e` was typed, as a type that is not known.
    pub(super) fn unknown_at(&self, e: u32) -> bool {
        self.resolved_ty_of(e)
            .is_some_and(|t| matches!(self.env.root(&self.tab.settle(&t)), Ty::Unknown))
    }

    /// Whether expression `n` names an imported module, `shapes` in
    /// `shapes.Span(…)`: no value, so its lack of a type hides none.
    pub(super) fn is_qualifier(&self, n: u32) -> bool {
        let ast = self.ast;
        ast.kind(n) == Some(SyntaxKind::NameExpr)
            && !self.res.locals.contains_key(&n)
            && ast
                .lower(n)
                .is_some_and(|t| self.env.import(self.unit, ast.text(t)).is_some())
    }

    /// Whether the file has an error at exactly `span`.
    fn error_at(&self, span: Span) -> bool {
        self.diag_ix.borrow_mut().error_at(self.out, span)
    }
}

/// Whether nothing inside a node of kind `k` runs, or is a site of its
/// own: an attribute, a type, and what is one site whole.
fn is_leaf(k: SyntaxKind) -> bool {
    k.is_type()
        || matches!(
            k,
            SyntaxKind::Attribute
                | SyntaxKind::Clause
                | SyntaxKind::AssertStmt
                | SyntaxKind::TodoExpr
        )
}

/// Whether `op` is arithmetic that can overflow, `%` not included.
fn op_is_arith(op: Punct) -> bool {
    matches!(op, Punct::Plus | Punct::Minus | Punct::Star | Punct::Slash)
}
