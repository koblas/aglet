//! Captures, second-class storage and overlapping `mut` arguments (spec
//! sections 5, 8 and 10): E0410, E0421, E0440 and E0441. E0420 is the
//! scope walk's, and the method-call half of it is in `member.rs`. Design
//! note 025.

use super::{Expect, Walk, has_type_params};
use crate::types::env::Env;
use crate::types::ty::{Def, MAX_DEPTH, Tri, Ty};
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Keyword, Span, SyntaxKind, WalkEvent};
use std::collections::HashSet;

/// The prelude types whose values are second-class: the capabilities and
/// `Task` (spec section 8). `Test` is a capability too (spec section 12).
pub(super) const SECOND_CLASS: &[&str] = &[
    "Io", "Clock", "Net", "Fs", "Rand", "Env", "Proc", "Console", "Log", "Group", "Test", "Task",
];

/// Whether a value of `t` is itself second-class.
pub(super) fn second_class(t: &Ty) -> bool {
    matches!(t, Ty::Named(Def::Prelude(n), _) if SECOND_CLASS.contains(n))
}

/// Whether `t` is or holds a second-class type anywhere.
fn holds_second_class(t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    if second_class(t) {
        return true;
    }
    match t {
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
            a.iter().any(|x| holds_second_class(x, depth + 1))
        }
        _ => false,
    }
}

/// Whether `t`, unresolved, has a type variable anywhere.
fn has_var(t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    match t {
        Ty::Var(_) => true,
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => a.iter().any(|x| has_var(x, depth + 1)),
        Ty::Fn(ps, r) => ps.iter().any(|(_, x)| has_var(x, depth + 1)) || has_var(r, depth + 1),
        _ => false,
    }
}

/// Collects the type variables in `t`, unresolved.
fn var_ids(t: &Ty, out: &mut Vec<u32>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    match t {
        Ty::Var(v) => out.push(*v),
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
            a.iter().for_each(|x| var_ids(x, out, depth + 1));
        }
        Ty::Fn(ps, r) => {
            ps.iter().for_each(|(_, x)| var_ids(x, out, depth + 1));
            var_ids(r, out, depth + 1);
        }
        _ => {}
    }
}

/// What a second-class value is, for a message.
fn what(t: &Ty) -> &'static str {
    match t {
        Ty::Named(Def::Prelude("Task"), _) => "a task",
        _ => "a capability",
    }
}

impl Walk<'_, '_> {
    /// E0440 at each written type that stores a second-class type: a type
    /// argument, a tuple element or a field. A function type's parameters
    /// and result are not storage. Returns the callee spans of the calls
    /// that hold one as an explicit type argument: they get no second
    /// report.
    pub(super) fn written_second_class(&mut self) -> Vec<Span> {
        let mut open: Vec<u32> = Vec::new();
        let mut hit: Vec<Span> = Vec::new();
        // `Test` outside a test file is E0800's alone.
        let e0800: HashSet<Span> = self
            .out
            .iter()
            .filter(|d| d.code == "E0800")
            .map(|d| d.span)
            .collect();
        // A type of this file named like a capability is E0196's alone.
        let declared: HashSet<String> = self
            .ast
            .tree()
            .preorder()
            .filter_map(|ev| match ev {
                WalkEvent::Enter(n)
                    if matches!(
                        self.ast.kind(n),
                        Some(SyntaxKind::TypeDecl | SyntaxKind::InterfaceDecl)
                    ) =>
                {
                    self.ast.upper(n).map(|t| self.ast.text(t).to_string())
                }
                _ => None,
            })
            .collect();
        // Type parameters in scope: `fn f<Group>(x: List<Group>)` names one.
        let mut tparams: Vec<(u32, Vec<String>)> = Vec::new();
        for ev in self.ast.tree().preorder() {
            match ev {
                WalkEvent::Enter(n) => {
                    let parent = open.last().copied();
                    open.push(n);
                    if self.ast.kind(n).is_some_and(has_type_params) {
                        tparams.push((n, Env::tparam_names(&self.ast, n)));
                    }
                    if self.ast.kind(n) == Some(SyntaxKind::PathType) {
                        let Some(t) = self.ast.upper(n) else { continue };
                        let name = self.ast.text(t);
                        let stored = matches!(
                            parent.and_then(|p| self.ast.kind(p)),
                            Some(SyntaxKind::TypeArgs | SyntaxKind::TupleType | SyntaxKind::Field)
                        );
                        if stored
                            && self.ast.qualifier(n).is_none()
                            && SECOND_CLASS.contains(&name)
                            && !e0800.contains(&self.ast.span(n))
                            && !tparams.iter().any(|(_, ps)| ps.iter().any(|p| p == name))
                            && !declared.contains(name)
                        {
                            let kind = if name == "Task" {
                                "a task"
                            } else {
                                "a capability"
                            };
                            self.error(
                                "E0440",
                                self.ast.span(n),
                                format!(
                                    "`{name}` is {kind}, a second-class type: it may be a parameter, a `let` binding or a function's result, but not stored in a type argument, a tuple or a field"
                                ),
                            );
                            // An explicit type argument (`t.forall<Io>(…)`):
                            // the call's callee, which its bound uses name.
                            let grand =
                                open.len().checked_sub(3).and_then(|i| open.get(i)).copied();
                            if let Some(g) = grand
                                && self.ast.kind(g) == Some(SyntaxKind::CallExpr)
                                && let Some(callee) = self.ast.nodes(g).next()
                            {
                                hit.push(self.ast.span(callee));
                            }
                        }
                    }
                }
                WalkEvent::Leave(n) => {
                    open.pop();
                    if tparams.last().is_some_and(|(o, _)| *o == n) {
                        tparams.pop();
                    }
                }
                WalkEvent::Token(_) => {}
            }
        }
        hit
    }

    /// E0440 at a `var` whose value is second-class (spec section 8).
    pub(super) fn var_second_class(&mut self, stmt: u32, t: &Ty) {
        let t = self.tab.resolve(t);
        if !second_class(&t) {
            return;
        }
        let span = self
            .ast
            .lower(stmt)
            .map(|t| self.ast.token_span(t))
            .unwrap_or_else(|| self.ast.span(stmt));
        let kind = what(&t);
        let tn = self.name_of(&t);
        self.error(
            "E0440",
            span,
            format!(
                "`{tn}` is {kind}, a second-class value: it cannot be held in a `var`; bind it with `let`"
            ),
        );
    }

    /// Whether `t` stores a second-class type inside it (`Option<Io>`,
    /// `(Io, Int)`): such a type is written somewhere and reported there.
    /// A bare `Io` is not storage and was never reported.
    fn stores(&self, t: &Ty) -> bool {
        let t = self.tab.resolve(t);
        !second_class(&t) && holds_second_class(&t, 0)
    }

    /// Whether expectation `e` is a written type that stores a
    /// second-class type. One with a type variable in it was inferred, so
    /// nothing reported it yet.
    fn reported(&self, e: &Expect) -> bool {
        matches!(e, Expect::Ty(t) if !has_var(t, 0) && self.stores(t))
    }

    /// Records the type variables of call `call` that a type already
    /// storing a second-class type decides, written and reported elsewhere:
    /// its written expected type (`Ok(io)` returned as `Result<Io, F>`) or
    /// a parameter's, as its argument decided it (`first(cs)` with
    /// `cs: List<Clock>`). Those type arguments get no second E0440; the
    /// call's other type arguments are still judged (decision FL-7).
    pub(super) fn expected_second_class(&mut self, e: &Expect, params: &[Ty], result: &Ty) {
        let mut vars = Vec::new();
        for p in params {
            if self.stores(&self.tab.resolve(p)) {
                var_ids(p, &mut vars, 0);
            }
        }
        if self.reported(e) {
            var_ids(result, &mut vars, 0);
        }
        self.sc_vars.extend(vars);
    }

    /// E0440 at the elements of a tuple or list expression that are
    /// second-class, unless the expected type already holds one (written,
    /// and reported where it is written).
    pub(super) fn element_second_class(
        &mut self,
        kind: SyntaxKind,
        kids: &[(u32, Ty)],
        e: &Expect,
    ) {
        if self.reported(e) {
            return;
        }
        let container = if kind == SyntaxKind::TupleExpr {
            "a tuple"
        } else {
            "a list"
        };
        for (e, t) in kids {
            let t = self.tab.resolve(t);
            if second_class(&t) {
                let tn = self.name_of(&t);
                self.error(
                    "E0440",
                    self.ast.span(*e),
                    format!(
                        "`{tn}` is {}, a second-class value: it cannot be stored in {container}; pass it on its own",
                        what(&t)
                    ),
                );
                return;
            }
        }
    }

    /// E0440 when a call's type argument is second-class: `Some(io)`,
    /// `identity(io)` (spec section 6). A type parameter of an `impl` is
    /// decided by the receiver's type, which is reported where written.
    pub(super) fn type_arg_second_class(
        &mut self,
        var: &Ty,
        t: &Ty,
        owner_kind: Option<SyntaxKind>,
        callee: &str,
        param: &str,
        span: Span,
    ) -> bool {
        if owner_kind == Some(SyntaxKind::ImplDecl) || !second_class(t) {
            return false;
        }
        // A call with a written one (`t.forall<Io>(…)`) has its report; the
        // bounds are not judged either.
        if matches!(var, Ty::Var(v) if self.sc_vars.contains(v)) || self.sc_written.contains(&span)
        {
            return true;
        }
        let tn = self.name_of(t);
        self.error(
            "E0440",
            span,
            format!(
                "`{callee}`'s type argument `{param}` would be `{tn}`, {}, a second-class type: a type argument cannot be one",
                what(t)
            ),
        );
        true
    }

    /// E0441 or E0421 when name `n`, of type `t`, is a binding an
    /// enclosing closure captures: a second-class value or a resource
    /// (spec sections 5, 8 and 10). Once per binding and closure.
    pub(super) fn check_capture(&mut self, n: u32, t: &Ty) {
        let Some(&(id, lambda)) = self.res.captures.get(&n) else {
            return;
        };
        self.report_capture(n, t, id, lambda);
    }

    /// E0441 or E0421 when `self` is used inside a closure of its method:
    /// the outermost closure captures it.
    pub(super) fn check_self_capture(&mut self, n: u32, t: &Ty) {
        let Some(lambda) = self
            .frames
            .iter()
            .find(|f| f.kind == Some(SyntaxKind::Lambda))
            .map(|f| f.node)
        else {
            return;
        };
        self.report_capture(n, t, SELF_ID, lambda);
    }

    fn report_capture(&mut self, n: u32, t: &Ty, id: usize, lambda: u32) {
        let name = || {
            if id == SELF_ID {
                "self".to_string()
            } else {
                self.ast
                    .lower(n)
                    .map(|x| self.ast.text(x).to_string())
                    .unwrap_or_default()
            }
        };
        if self.capture_seen.contains(&(id, lambda)) {
            return;
        }
        let t = self.tab.resolve(t);
        let at = self
            .ast
            .tokens(lambda)
            .next()
            .map(|k| self.ast.token_span(k))
            .unwrap_or_else(|| self.ast.span(lambda));
        let d = if second_class(&t) {
            let name = name();
            let tn = self.name_of(&t);
            Diagnostic::error(
                "E0441",
                self.ast.span(n),
                format!(
                    "this closure captures `{name}`, {} (`{tn}`): a closure that needs it takes it as a parameter",
                    what(&t)
                ),
            )
        } else if !holds_second_class(&t, 0) && self.env.holds_resource(&t) == Tri::Yes {
            let name = name();
            let tn = self.name_of(&t);
            Diagnostic::error(
                "E0421",
                self.ast.span(n),
                format!(
                    "this closure captures `{name}`, a resource (`{tn}`), which is never copied: pass it to the closure as a parameter"
                ),
            )
        } else {
            return;
        };
        self.capture_seen.insert((id, lambda));
        let mut d = d;
        d.related.push(Related {
            span: at,
            message: "the closure".to_string(),
        });
        self.out.push(d);
    }

    /// E0410: one call passes the same variable as `mut` twice, or as
    /// `mut` and by read (spec section 5). Judged by the root variable; a
    /// read argument counts only when it is a place (decision FL-4).
    pub(super) fn overlapping_mut(&mut self, call: u32) {
        let mut seen: Vec<(Root, bool, u32)> = Vec::new();
        let mut positions: Vec<(u32, bool)> = Vec::new();
        if let Some(callee) = self.ast.nodes(call).next()
            && self.ast.kind(callee) == Some(SyntaxKind::FieldExpr)
            && let Some(base) = self.ast.nodes(callee).next()
        {
            positions.push((base, self.mut_receivers.contains(&base)));
        }
        if let Some(list) = self.ast.node_of(call, SyntaxKind::ArgList) {
            for a in self.ast.nodes(list) {
                let Some(e) = self.ast.nodes(a).next() else {
                    continue;
                };
                positions.push((e, self.ast.has_keyword(a, Keyword::Mut)));
            }
        }
        let in_closure = self
            .frames
            .iter()
            .any(|f| f.kind == Some(SyntaxKind::Lambda));
        for (e, m) in positions {
            let Some((root, name, node)) = self.place_root_of(e) else {
                continue;
            };
            // A captured variable cannot change at all (E0420): an overlap
            // on it is no second mistake. A `let` one (E0400) is: making it
            // a `var` leaves the overlap standing. Only that root is
            // skipped: the call's other positions are still judged.
            if self.res.captures.contains_key(&node) || (root == Root::SelfValue && in_closure) {
                continue;
            }
            if let Some(&(_, pm, at)) = seen.iter().find(|(r, pm, _)| *r == root && (m || *pm)) {
                let first = if pm { "as `mut`" } else { "by read" };
                let now = if m { "as `mut`" } else { "by read" };
                let mut d = Diagnostic::error(
                    "E0410",
                    self.ast.span(e),
                    format!(
                        "`{name}` is passed {now} here and {first} earlier in the same call: a call may change a variable only through one argument, and read it through no other"
                    ),
                );
                d.related.push(Related {
                    span: self.ast.span(at),
                    message: format!("`{name}` is passed {first} here"),
                });
                self.out.push(d);
                return;
            }
            seen.push((root, m, e));
        }
    }

    /// The root variable of place expression `e` (a name or a field path
    /// of one), with its name.
    fn place_root_of(&self, e: u32) -> Option<(Root, String, u32)> {
        let mut root = e;
        while matches!(
            self.ast.kind(root),
            Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
        ) {
            root = self.ast.nodes(root).next()?;
        }
        if self.ast.kind(root) != Some(SyntaxKind::NameExpr) {
            return None;
        }
        if self.ast.has_keyword(root, Keyword::SelfValue) {
            return Some((Root::SelfValue, "self".to_string(), root));
        }
        let id = *self.res.locals.get(&root)?;
        let name = self.ast.text(self.ast.lower(root)?).to_string();
        Some((Root::Local(id), name, root))
    }
}

/// The binding id that stands for `self` in `capture_seen`.
const SELF_ID: usize = usize::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Root {
    Local(usize),
    SelfValue,
}
