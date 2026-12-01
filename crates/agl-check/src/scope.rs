//! Names in one file (spec sections 1, 3, 5 and 7): E0160 shadowing, E0161
//! unused bindings, E0163 placeholders in plain literals, E0199 unknown
//! names and members, E0197 private members, E0170 uses of deprecated
//! functions, and the name-based foreign idioms.
//!
//! One preorder walk per file with explicit stacks; design notes 006 and
//! 007 give the scope of each binding form and how upper-case names and
//! members resolve.

use crate::deprecate::{Deprecations, FnKey, Home, Replacement};
use crate::imports::{FileImports, Target, delete_line};
use crate::items::{Item, ItemKind, ItemTable};
use crate::modules::Package;
use crate::std_lib;
use crate::syntax::Ast;
use agl_syntax::diag::{Edit, Related};
use agl_syntax::{
    Applicability, Diagnostic, Keyword, Span, StrForm, SyntaxKind, TokenKind, WalkEvent,
};
use std::collections::{HashMap, HashSet};

/// Unknown names that are idioms of other languages, and their codes.
const IDIOMS: &[(&str, &str, &str)] = &[
    (
        "throw",
        "E0020",
        "there are no exceptions: return an `Err` and propagate it with `?`",
    ),
    (
        "null",
        "E0021",
        "there is no null: a value that may be absent is an `Option`, `None` or `Some(x)`",
    ),
    (
        "nil",
        "E0021",
        "there is no nil: a value that may be absent is an `Option`, `None` or `Some(x)`",
    ),
    (
        "undefined",
        "E0021",
        "there is no undefined: a value that may be absent is an `Option`, `None` or `Some(x)`",
    ),
    (
        "range",
        "E0023",
        "there is no `range`: loop over a range, `for i in 0..n { … }`",
    ),
    (
        "this",
        "E0025",
        "there is no `this`: a method names its receiver `self`",
    ),
    (
        "await",
        "E0027",
        "there is no `await`: call the function and pass it `Io`",
    ),
    (
        "async",
        "E0027",
        "there is no `async`: call the function and pass it `Io`",
    ),
    (
        "print",
        "E0029",
        "printing goes through a capability: `io.console.print(…)` or `io.log.info(…)`",
    ),
    (
        "println",
        "E0029",
        "printing goes through a capability: `io.console.print(…)` or `io.log.info(…)`",
    ),
    (
        "console",
        "E0029",
        "printing goes through a capability: `io.console.print(…)` or `io.log.info(…)`",
    ),
    (
        "yield",
        "E0041",
        "there is no `yield`: return a `Seq` built with `Seq.unfold`",
    ),
];

#[derive(Clone, Debug)]
enum Fix {
    None,
    Safe(Span, String),
    Review(Span, String),
}

#[derive(Debug)]
struct Binding {
    name: String,
    span: Span,
    /// Parameters are never reported unused (decision N-5).
    param: bool,
    used: bool,
    fix: Fix,
}

/// Where a pattern's names go once the pattern is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// Into the current scope now (match arms, lambda patterns).
    Now,
    /// Held until the given node is left or its body is entered.
    Later(u32),
}

/// What a member `m.x` must be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    Value,
    Type,
    Ctor,
    /// A constructor, else a type (decision N-22).
    CtorOrType,
    /// A type, else a constructor: the base of a path, as `m.T` in `m.T.f`.
    TypeOrCtor,
    /// A type-parameter bound: a type, but one that cannot be qualified
    /// (decision N-30), so no fix can add a module.
    Bound,
}

/// The package-wide context of one file's walk.
pub(crate) struct Context<'b> {
    pub(crate) pkg: &'b Package,
    pub(crate) tables: &'b [ItemTable],
    pub(crate) deps: &'b Deprecations,
}

struct Walk<'a, 'b> {
    ast: &'b Ast<'a>,
    unit: usize,
    module: usize,
    table: &'b ItemTable,
    tables: &'b [ItemTable],
    pkg: &'b Package,
    deps: &'b Deprecations,
    imports: &'b mut FileImports,
    out: &'b mut Vec<Diagnostic>,
    bindings: Vec<Binding>,
    /// Each open scope's bindings.
    scopes: Vec<Vec<usize>>,
    visible: HashMap<String, Vec<usize>>,
    /// Bindings waiting for their scope, by the node that owns them.
    pending: HashMap<u32, Vec<usize>>,
    /// Open nodes, innermost last.
    open: Vec<u32>,
    ensures: usize,
    unknown_reported: HashSet<String>,
    /// Type parameters of the open items, by owning node.
    tparams: Vec<(u32, Vec<String>)>,
    /// The function an open `test name { }` names.
    test_name: Option<String>,
    /// Unresolved upper-case names and every span they were used at.
    unknown_upper: Vec<(String, Vec<(Span, Want)>)>,
    /// Index into `unknown_upper` by name.
    unknown_upper_at: HashMap<String, usize>,
    /// E0170 diagnostics with a rename fix, by index in `out`, and the
    /// import their path starts with.
    renamed: Vec<(usize, String)>,
}

/// Runs the scope walk over one file.
pub(crate) fn check_file(
    ast: &Ast<'_>,
    unit: usize,
    module: usize,
    cx: &Context<'_>,
    imports: &mut FileImports,
    out: &mut Vec<Diagnostic>,
) {
    let Some(table) = cx.tables.get(module) else {
        return;
    };
    let mut w = Walk {
        ast,
        unit,
        module,
        table,
        tables: cx.tables,
        pkg: cx.pkg,
        deps: cx.deps,
        imports,
        out,
        bindings: Vec::new(),
        scopes: Vec::new(),
        visible: HashMap::new(),
        pending: HashMap::new(),
        open: Vec::new(),
        ensures: 0,
        unknown_reported: HashSet::new(),
        tparams: Vec::new(),
        test_name: None,
        unknown_upper: Vec::new(),
        unknown_upper_at: HashMap::new(),
        renamed: Vec::new(),
    };
    for ev in ast.tree().preorder() {
        match ev {
            WalkEvent::Enter(n) => {
                w.enter(n);
                w.open.push(n);
            }
            WalkEvent::Leave(n) => {
                w.open.pop();
                w.leave(n);
            }
            WalkEvent::Token(_) => {}
        }
    }
    while !w.scopes.is_empty() {
        w.pop_scope();
    }
    w.report_unknown_upper();
    w.settle_renames();
}

/// The items that declare type parameters.
fn has_type_params(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::TypeDecl
            | SyntaxKind::InterfaceDecl
            | SyntaxKind::ImplDecl
            | SyntaxKind::FnDecl
            | SyntaxKind::FnSig
    )
}

fn opens_scope(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::FnDecl
            | SyntaxKind::LawDecl
            | SyntaxKind::Lambda
            | SyntaxKind::ForallStmt
            | SyntaxKind::MatchArm
            | SyntaxKind::Block
    )
}

impl Walk<'_, '_> {
    fn parent(&self) -> Option<u32> {
        self.open.last().copied()
    }

    fn enter(&mut self, n: u32) {
        let Some(kind) = self.ast.kind(n) else { return };
        if opens_scope(kind) {
            self.scopes.push(Vec::new());
        }
        if has_type_params(kind) {
            let names = self
                .ast
                .node_of(n, SyntaxKind::TypeParams)
                .map(|tp| {
                    self.ast
                        .nodes(tp)
                        .filter_map(|p| self.ast.upper(p))
                        .map(|t| self.ast.text(t).to_string())
                        .collect()
                })
                .unwrap_or_default();
            self.tparams.push((n, names));
        }
        match kind {
            SyntaxKind::Block => {
                // A loop body sees the loop pattern; a guard's else block
                // sees the error name.
                if let Some(p) = self.parent() {
                    let key = match self.ast.kind(p) {
                        Some(SyntaxKind::ForStmt | SyntaxKind::WhileLetStmt) => Some(p),
                        Some(SyntaxKind::GuardStmt) => self.ast.node_of(p, SyntaxKind::GuardElse),
                        _ => None,
                    };
                    if let Some(ids) = key.and_then(|k| self.pending.remove(&k)) {
                        self.activate_all(ids);
                    }
                }
            }
            SyntaxKind::Param => {
                let has_body = self
                    .open
                    .iter()
                    .rev()
                    .nth(1)
                    .and_then(|&g| self.ast.kind(g))
                    .is_some_and(|k| matches!(k, SyntaxKind::FnDecl | SyntaxKind::LawDecl));
                if has_body && let Some(t) = self.ast.lower(n) {
                    self.declare_param(t);
                }
            }
            SyntaxKind::LamParam | SyntaxKind::Binder => {
                if let Some(t) = self.ast.lower(n) {
                    self.declare_param(t);
                }
            }
            SyntaxKind::BindPat => {
                if let Some(t) = self.ast.lower(n) {
                    let fix = self.pattern_fix(t);
                    self.declare_pattern(t, fix);
                }
            }
            SyntaxKind::IsPat => {
                if let Some(t) = self.ast.lower(n) {
                    self.declare_pattern(t, Fix::None);
                }
            }
            SyntaxKind::Clause if self.ast.has_keyword(n, Keyword::Ensures) => {
                self.ensures += 1;
            }
            SyntaxKind::NameExpr => {
                if let Some(t) = self.ast.lower(n) {
                    self.use_name(n, t);
                } else if let Some(t) = self.ast.upper(n)
                    && !self.ctor_known(self.ast.text(t))
                    && !self.type_known(self.ast.text(t))
                {
                    self.unknown_upper(t, Want::CtorOrType);
                }
            }
            SyntaxKind::PathType | SyntaxKind::CtorPat => {
                let want = if kind == SyntaxKind::PathType {
                    Want::Type
                } else {
                    Want::Ctor
                };
                match (self.ast.qualifier(n), self.ast.upper(n)) {
                    (Some(q), Some(t)) => {
                        if self.use_qualifier(q) {
                            self.member(q, t, want);
                        }
                    }
                    (Some(q), None) => {
                        self.use_qualifier(q);
                    }
                    (None, Some(t)) => {
                        let name = self.ast.text(t);
                        let known = match want {
                            Want::Type => self.type_known(name),
                            _ => self.ctor_known(name),
                        };
                        if !known {
                            self.unknown_upper(t, want);
                        }
                    }
                    (None, None) => {}
                }
            }
            SyntaxKind::TypeParam => {
                // The first name is the parameter; the rest are its bounds.
                let bounds: Vec<u32> = self
                    .ast
                    .tokens(n)
                    .filter(|&t| {
                        self.ast
                            .token(t)
                            .is_some_and(|k| k.kind == TokenKind::Upper)
                    })
                    .skip(1)
                    .collect();
                for t in bounds {
                    if !self.type_known(self.ast.text(t)) {
                        self.unknown_upper(t, Want::Bound);
                    }
                }
            }
            SyntaxKind::FieldExpr => self.field_expr(n),
            SyntaxKind::TestDecl => {
                self.test_name = self.ast.lower(n).map(|t| self.ast.text(t).to_string());
            }
            SyntaxKind::FnPath => {
                // The rest of the path is checked with the clause (E0171).
                if let Some(t) = self.ast.qualifier(n) {
                    self.use_qualifier(t);
                }
            }
            SyntaxKind::StringLit => self.plain_literal(n),
            _ => {}
        }
    }

    fn leave(&mut self, n: u32) {
        let Some(kind) = self.ast.kind(n) else { return };
        match kind {
            SyntaxKind::LetStmt | SyntaxKind::GuardStmt => {
                if let Some(ids) = self.pending.remove(&n) {
                    self.activate_all(ids);
                }
            }
            SyntaxKind::VarStmt => {
                if let Some(t) = self.ast.lower(n) {
                    let span = self.ast.token_span(t);
                    let var_start = self.ast.span(n).start;
                    let fix = Fix::Review(
                        Span::new(var_start as usize, span.end as usize),
                        "let _".into(),
                    );
                    let id = self.new_binding(t, false, fix);
                    self.activate(id);
                }
            }
            SyntaxKind::Clause if self.ast.has_keyword(n, Keyword::Ensures) => {
                self.ensures = self.ensures.saturating_sub(1);
            }
            SyntaxKind::TestDecl => self.test_name = None,
            _ => {}
        }
        if has_type_params(kind) && self.tparams.last().is_some_and(|(o, _)| *o == n) {
            self.tparams.pop();
        }
        if opens_scope(kind) {
            self.pop_scope();
        }
    }

    fn new_binding(&mut self, t: u32, param: bool, fix: Fix) -> usize {
        self.bindings.push(Binding {
            name: self.ast.text(t).to_string(),
            span: self.ast.token_span(t),
            param,
            used: false,
            fix,
        });
        self.bindings.len() - 1
    }

    fn declare_param(&mut self, t: u32) {
        let id = self.new_binding(t, true, Fix::None);
        self.activate(id);
    }

    /// The owner of a pattern name: the nearest enclosing binding form.
    fn owner(&self) -> Owner {
        for &n in self.open.iter().rev() {
            match self.ast.kind(n) {
                Some(SyntaxKind::MatchArm | SyntaxKind::LamParam) => return Owner::Now,
                Some(
                    SyntaxKind::LetStmt
                    | SyntaxKind::ForStmt
                    | SyntaxKind::WhileLetStmt
                    | SyntaxKind::GuardStmt
                    | SyntaxKind::GuardElse,
                ) => return Owner::Later(n),
                _ => {}
            }
        }
        Owner::Now
    }

    fn declare_pattern(&mut self, t: u32, fix: Fix) {
        let id = self.new_binding(t, false, fix);
        match self.owner() {
            Owner::Now => self.activate(id),
            Owner::Later(n) => self.pending.entry(n).or_default().push(id),
        }
    }

    /// The E0161 fix for the name `t` of the `BindPat` being entered
    /// (design 006).
    fn pattern_fix(&self, t: u32) -> Fix {
        let span = self.ast.token_span(t);
        let name = self.ast.text(t);
        let parent = self.open.last().copied();
        match parent.and_then(|p| self.ast.kind(p)) {
            // `let x = e` binds the whole value: review until types exist
            // (decision N-15).
            Some(SyntaxKind::LetStmt) => Fix::Review(span, "_".into()),
            Some(SyntaxKind::GuardElse) => Fix::Safe(span, "_".into()),
            Some(SyntaxKind::SubPatList) => {
                let Some(list) = parent else { return Fix::None };
                // Two or more elements, or a `..`, is the field form.
                let field_form = self.ast.nodes(list).count() > 1;
                if field_form {
                    return Fix::Safe(span, format!("{name}: _"));
                }
                let ctor = self.open.iter().rev().nth(1).copied();
                match ctor.and_then(|c| self.field_count(c)) {
                    Some(1) => Fix::Safe(span, "_".into()),
                    Some(_) => Fix::Safe(span, format!("{name}: _")),
                    None => Fix::None,
                }
            }
            _ => Fix::Safe(span, "_".into()),
        }
    }

    /// The field count of the constructor a `CtorPat` names, when known:
    /// always, except for a dependency's (decision N-18).
    fn field_count(&self, ctor_pat: u32) -> Option<usize> {
        let name = self.ast.text(self.ast.upper(ctor_pat)?);
        match self.ast.qualifier(ctor_pat) {
            Some(q) => {
                let imp = self.imports.by_name.get(self.ast.text(q))?;
                match self.imports.list.get(*imp)?.target {
                    Target::Module(m) => self.tables.get(m)?.ctors.get(name).map(|c| c.fields),
                    Target::Std(sm) => sm.ctors.iter().find(|(c, _)| *c == name).map(|&(_, k)| k),
                    Target::Dependency | Target::Unknown => None,
                }
            }
            None => self
                .table
                .ctors
                .get(name)
                .map(|c| c.fields)
                .or_else(|| std_lib::prelude_ctor(name)),
        }
    }

    fn activate_all(&mut self, ids: Vec<usize>) {
        for id in ids {
            self.activate(id);
        }
    }

    /// Adds a binding to the innermost scope, or reports E0160 and drops it.
    fn activate(&mut self, id: usize) {
        let Some(b) = self.bindings.get(id) else {
            return;
        };
        let (name, span) = (b.name.clone(), b.span);
        let earlier = self.visible.get(&name).and_then(|v| v.last()).copied();
        let clash = if let Some(e) = earlier {
            let espan = self.bindings.get(e).map(|b| b.span);
            Some((
                format!("`{name}` is already bound here; there is no shadowing"),
                espan,
            ))
        } else if let Some(item) = self.table.lower.get(&name) {
            let what = item.kind.noun();
            let related = (item.unit == self.unit).then_some(item.span);
            Some((
                format!("`{name}` is already a {what} of this module; there is no shadowing"),
                related,
            ))
        } else if let Some(ispan) = self.imports.span_of(&name) {
            self.imports.use_name(&name);
            Some((
                format!("`{name}` is an imported module; a local cannot share its name"),
                Some(ispan),
            ))
        } else {
            None
        };
        if let Some((message, related)) = clash {
            let mut d = Diagnostic::error("E0160", span, message);
            if let Some(r) = related {
                d.related.push(Related {
                    span: r,
                    message: format!("`{name}` is bound here"),
                });
            }
            self.out.push(d);
            // Dropped: later uses resolve to the earlier binding, and the
            // dropped one is never reported unused.
            return;
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(id);
        }
        self.visible.entry(name).or_default().push(id);
    }

    fn pop_scope(&mut self) {
        let Some(ids) = self.scopes.pop() else { return };
        for id in ids.into_iter().rev() {
            let Some(b) = self.bindings.get(id) else {
                continue;
            };
            if let Some(v) = self.visible.get_mut(&b.name) {
                v.pop();
            }
            if b.param || b.used {
                continue;
            }
            let d = Diagnostic::error("E0161", b.span, format!("`{}` is never used", b.name));
            let d = match &b.fix {
                Fix::None => d,
                Fix::Safe(s, r) => d.with_fix(
                    format!("replace with `{r}`"),
                    Applicability::Safe,
                    vec![Edit {
                        span: *s,
                        replace: r.clone(),
                    }],
                ),
                Fix::Review(s, r) => d.with_fix(
                    format!("replace with `{r}`"),
                    Applicability::Review,
                    vec![Edit {
                        span: *s,
                        replace: r.clone(),
                    }],
                ),
            };
            self.out.push(d);
        }
    }

    /// Resolves a value name: a binding, an item, or an import.
    fn resolves(&mut self, name: &str) -> bool {
        if self.ensures > 0 && matches!(name, "result" | "old") {
            return true;
        }
        if let Some(&id) = self.visible.get(name).and_then(|v| v.last()) {
            if let Some(b) = self.bindings.get_mut(id) {
                b.used = true;
            }
            return true;
        }
        self.table.lower.contains_key(name) || self.imports.use_name(name)
    }

    fn use_name(&mut self, n: u32, t: u32) {
        let name = self.ast.text(t);
        if !self.resolves(name) {
            self.unknown(t);
            return;
        }
        let is_local = self.visible.get(name).is_some_and(|v| !v.is_empty());
        let is_fn = self
            .table
            .lower
            .get(name)
            .is_some_and(|i| i.kind == ItemKind::Fn);
        if !is_local && is_fn {
            let key = (self.module, None, name.to_string());
            self.deprecated_use(&key, n, self.ast.token_span(t));
        }
    }

    /// Marks the import `t` names used, or reports E0199. Says whether `t`
    /// is an import.
    fn use_qualifier(&mut self, t: u32) -> bool {
        let name = self.ast.text(t);
        if self.imports.use_name(name) {
            return true;
        }
        self.unknown(t);
        false
    }

    /// Whether `name` is a type here: a type parameter in scope, a type of
    /// this module, or a prelude type.
    fn type_known(&self, name: &str) -> bool {
        self.tparams
            .iter()
            .any(|(_, ps)| ps.iter().any(|p| p == name))
            || self.table.types.contains_key(name)
            || self.table.dropped.contains(name)
            || std_lib::PRELUDE_TYPES.contains(&name)
    }

    /// Whether `name` is a constructor of this module or of the prelude.
    fn ctor_known(&self, name: &str) -> bool {
        self.table.ctors.contains_key(name)
            || self.table.dropped.contains(name)
            || std_lib::prelude_ctor(name).is_some()
    }

    /// The import a lower-case name stands for, when it is not a local or
    /// an item.
    fn import_target(&self, name: &str) -> Option<Target> {
        if self.visible.get(name).is_some_and(|v| !v.is_empty())
            || self.table.lower.contains_key(name)
        {
            return None;
        }
        let i = *self.imports.by_name.get(name)?;
        self.imports.list.get(i).map(|imp| imp.target)
    }

    /// A `FieldExpr`: a member of an imported module, or an associated
    /// function path, `T.f` or `m.T.f`, that may be deprecated.
    fn field_expr(&mut self, n: u32) {
        let ast = self.ast;
        let Some(base) = ast.nodes(n).next() else {
            return;
        };
        let Some(member) = ast.tokens(n).last() else {
            return;
        };
        let member_kind = ast.token(member).map(|t| t.kind);
        let span = ast.span(n);
        let name = ast.text(member).to_string();
        match ast.kind(base) {
            Some(SyntaxKind::NameExpr) => {
                if let Some(q) = ast.lower(base) {
                    let Some(target) = self.import_target(ast.text(q)) else {
                        return;
                    };
                    let want = match member_kind {
                        Some(TokenKind::Lower) => Want::Value,
                        Some(TokenKind::Upper) if self.is_field_base(n) => Want::TypeOrCtor,
                        Some(TokenKind::Upper) => Want::CtorOrType,
                        _ => return,
                    };
                    self.member(q, member, want);
                    if let (Target::Module(m), Want::Value) = (target, want) {
                        self.deprecated_use(&(m, None, name), n, span);
                    }
                } else if let Some(t) = ast.upper(base) {
                    let ty = ast.text(t);
                    let is_param = self
                        .tparams
                        .iter()
                        .any(|(_, ps)| ps.iter().any(|p| p == ty));
                    if member_kind == Some(TokenKind::Lower) && !is_param {
                        self.deprecated_use(&(self.module, Some(ty.to_string()), name), n, span);
                    }
                }
            }
            Some(SyntaxKind::FieldExpr) => {
                // `m.T.f`
                let (Some(inner), Some(ty)) = (ast.nodes(base).next(), ast.tokens(base).last())
                else {
                    return;
                };
                let Some(q) = ast.lower(inner) else { return };
                if ast.kind(inner) != Some(SyntaxKind::NameExpr)
                    || ast.token(ty).map(|t| t.kind) != Some(TokenKind::Upper)
                    || member_kind != Some(TokenKind::Lower)
                {
                    return;
                }
                if let Some(Target::Module(m)) = self.import_target(ast.text(q)) {
                    let key = (m, Some(ast.text(ty).to_string()), name);
                    self.deprecated_use(&key, n, span);
                }
            }
            _ => {}
        }
    }

    /// Whether `n` is the base of the `FieldExpr` that holds it, as
    /// `m.Money` is in `m.Money.usd`.
    fn is_field_base(&self, n: u32) -> bool {
        self.parent().is_some_and(|p| {
            self.ast.kind(p) == Some(SyntaxKind::FieldExpr) && self.ast.nodes(p).next() == Some(n)
        })
    }

    /// Checks that member `t` of the import `q` exists and is visible: E0199
    /// or E0197, once per member per file.
    fn member(&mut self, q: u32, t: u32, want: Want) {
        let (qn, name) = (self.ast.text(q), self.ast.text(t));
        let Some(target) = self
            .imports
            .by_name
            .get(qn)
            .and_then(|&i| self.imports.list.get(i))
            .map(|imp| imp.target)
        else {
            return;
        };
        let what = match want {
            Want::Value => "function or constant",
            Want::Type => "type",
            Want::Ctor => "constructor",
            Want::CtorOrType | Want::TypeOrCtor => "constructor or type",
            Want::Bound => "interface",
        };
        let problem = match target {
            Target::Module(m) => {
                let (Some(table), Some(module)) = (self.tables.get(m), self.pkg.modules.get(m))
                else {
                    return;
                };
                let found: Option<&Item> = match want {
                    Want::Value => table.lower.get(name),
                    Want::Type | Want::Bound => table.types.get(name),
                    Want::Ctor => table.ctors.get(name),
                    Want::CtorOrType => table.ctors.get(name).or_else(|| table.types.get(name)),
                    Want::TypeOrCtor => table.types.get(name).or_else(|| table.ctors.get(name)),
                };
                match found {
                    None => Some((
                        "E0199",
                        format!("module `{}` has no {what} `{name}`", module.path),
                    )),
                    Some(it) if !it.public && it.kind == ItemKind::Ctor => Some((
                        "E0197",
                        format!(
                            "`{qn}.{name}` cannot be used here: module `{}` does not export the \
                             constructor, because its type is private or `pub opaque`",
                            module.path
                        ),
                    )),
                    Some(it) if !it.public => Some((
                        "E0197",
                        format!(
                            "`{qn}.{name}` is private to module `{}`; mark the {} `pub` there to \
                             use it here",
                            module.path,
                            it.kind.noun()
                        ),
                    )),
                    Some(_) => None,
                }
            }
            Target::Std(sm) if sm.closed => {
                let value = sm.values.contains(&name);
                let ty = sm.types.iter().find(|(n, _)| *n == name);
                let ctor = sm.ctors.iter().any(|(n, _)| *n == name);
                let opaque = ty.is_some_and(|&(_, o)| o);
                let found = match want {
                    Want::Value => value,
                    Want::Type | Want::Bound => ty.is_some(),
                    Want::Ctor => ctor,
                    Want::CtorOrType | Want::TypeOrCtor => ctor || ty.is_some(),
                };
                // Built as a value, an opaque type's name is its hidden
                // constructor (decision N-22).
                let hidden = !ctor && opaque && matches!(want, Want::Ctor | Want::CtorOrType);
                if hidden {
                    Some((
                        "E0197",
                        format!(
                            "`{qn}.{name}` cannot be built here: module `std.{}` exports the type \
                             `{name}` but no constructor for it",
                            sm.name
                        ),
                    ))
                } else if !found {
                    Some((
                        "E0199",
                        format!("module `std.{}` has no {what} `{name}`", sm.name),
                    ))
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some((code, message)) = problem else {
            return;
        };
        if !self.unknown_reported.insert(format!("{qn}.{name}")) {
            return;
        }
        let span = Span::new(
            self.ast.token_span(q).start as usize,
            self.ast.token_span(t).end as usize,
        );
        self.out.push(Diagnostic::error(code, span, message));
    }

    /// Records an unresolved upper-case name; reported after the walk.
    fn unknown_upper(&mut self, t: u32, want: Want) {
        let name = self.ast.text(t);
        let at = (self.ast.token_span(t), want);
        match self
            .unknown_upper_at
            .get(name)
            .and_then(|&i| self.unknown_upper.get_mut(i))
        {
            Some((_, uses)) => uses.push(at),
            None => {
                self.unknown_upper_at
                    .insert(name.to_string(), self.unknown_upper.len());
                self.unknown_upper.push((name.to_string(), vec![at]));
            }
        }
    }

    /// E0199 once per unresolved upper-case name. When exactly one import
    /// of the file exports the name in the namespace of every use, one safe
    /// fix qualifies every use (decision N-25).
    fn report_unknown_upper(&mut self) {
        for (name, uses) in std::mem::take(&mut self.unknown_upper) {
            let Some(&(first, _)) = uses.first() else {
                continue;
            };
            let mut via: Vec<&str> = Vec::new();
            for (seg, &i) in &self.imports.by_name {
                let Some(imp) = self.imports.list.get(i) else {
                    continue;
                };
                let (ctor, ty) = match imp.target {
                    Target::Module(m) => self.tables.get(m).map_or((false, false), |t| {
                        (
                            t.ctors.get(&name).is_some_and(|c| c.public),
                            t.types.get(&name).is_some_and(|c| c.public),
                        )
                    }),
                    Target::Std(sm) => (
                        sm.ctors.iter().any(|(n, _)| *n == name),
                        sm.types.iter().any(|(n, _)| *n == name),
                    ),
                    _ => (false, false),
                };
                let exports = uses.iter().all(|&(_, want)| match want {
                    Want::Bound => false,
                    Want::Type => ty,
                    Want::Ctor => ctor,
                    _ => ctor || ty,
                });
                if exports {
                    via.push(seg);
                }
            }
            via.sort_unstable();
            if let [seg] = via.as_slice() {
                let seg = seg.to_string();
                self.imports.use_name(&seg);
                let edits = uses
                    .iter()
                    .map(|(s, _)| insert(s.start as usize, &format!("{seg}.")))
                    .collect();
                self.out.push(
                    Diagnostic::error(
                        "E0199",
                        first,
                        format!(
                            "unknown name `{name}`: a name from another module is written \
                             through it, as `{seg}.{name}`"
                        ),
                    )
                    .with_fix(
                        format!("write `{seg}.{name}`"),
                        Applicability::Safe,
                        edits,
                    ),
                );
                continue;
            }
            let imported_other: Option<&str> = self.imports.list.iter().find_map(|imp| {
                let Target::Module(m) = imp.target else {
                    return None;
                };
                let t = self.tables.get(m)?;
                let has = t.ctors.get(&name).is_some_and(|c| c.public)
                    || t.types.get(&name).is_some_and(|c| c.public);
                has.then(|| self.pkg.modules.get(m).map(|md| md.path.as_str()))?
            });
            if let Some(path) = imported_other
                && uses.iter().any(|&(_, w)| w == Want::Bound)
            {
                let message = format!(
                    "unknown name `{name}`: a bound names an interface of this module or the \
                     prelude; `{name}` of module `{path}` cannot be written as a bound"
                );
                self.out.push(Diagnostic::error("E0199", first, message));
                continue;
            }
            if let Some(path) = imported_other {
                let wants_type = uses
                    .iter()
                    .any(|&(_, w)| matches!(w, Want::Type | Want::Bound));
                let (has, needs) = if wants_type {
                    ("a constructor", "a type")
                } else {
                    ("a type", "a constructor")
                };
                let message = format!(
                    "unknown name `{name}`: module `{path}` exports `{name}` as {has}, but \
                     {needs} is needed here"
                );
                self.out.push(Diagnostic::error("E0199", first, message));
                continue;
            }
            let elsewhere = self.pkg.modules.iter().enumerate().find(|&(m, _)| {
                m != self.module
                    && self.tables.get(m).is_some_and(|t| {
                        t.ctors.get(&name).is_some_and(|c| c.public)
                            || t.types.get(&name).is_some_and(|c| c.public)
                    })
            });
            let message = match elsewhere {
                Some((_, module)) => {
                    let last = module.path.rsplit('.').next().unwrap_or_default();
                    format!(
                        "unknown name `{name}`: it is declared in module `{}`; import that \
                         module and write `{last}.{name}`",
                        module.path
                    )
                }
                None => format!(
                    "unknown name `{name}`: not a type, variant or interface of this module, a \
                     type parameter, or a prelude name"
                ),
            };
            self.out.push(Diagnostic::error("E0199", first, message));
        }
    }

    /// E0170 when `key` is a deprecated function whose clause is usable.
    /// `node` is the use: a `NameExpr` or a `FieldExpr` path.
    fn deprecated_use(&mut self, key: &FnKey, node: u32, span: Span) {
        let Some(Some(repl)) = self.deps.map.get(key) else {
            return;
        };
        let exempt = key.0 == self.module
            && key.1.is_none()
            && self.test_name.as_deref() == Some(key.2.as_str());
        if exempt {
            return;
        }
        let written = self.ast.src.get(span.range()).unwrap_or_default();
        let (message, fix) = match &repl.home {
            Home::Unchecked(path) => (format!("`{written}` is deprecated: use `{path}`"), None),
            Home::Module(m) => match self.render(*m, repl) {
                Some((r, via)) => {
                    if let Some(seg) = &via {
                        // The fix makes this import used.
                        self.imports.use_name(seg);
                    }
                    (format!("`{written}` is deprecated: use `{r}`"), Some(r))
                }
                None => {
                    let module = self
                        .pkg
                        .modules
                        .get(*m)
                        .map(|m| m.path.clone())
                        .unwrap_or_default();
                    let last = module.rsplit('.').next().unwrap_or_default();
                    (
                        format!(
                            "`{written}` is deprecated: use `{last}.{}`, after importing \
                             `{module}` in this file",
                            tail(repl)
                        ),
                        None,
                    )
                }
            },
        };
        let mut d = Diagnostic::error("E0170", span, message);
        if let Some(r) = fix {
            let is_call = self.parent().is_some_and(|p| {
                self.ast.kind(p) == Some(SyntaxKind::CallExpr)
                    && self.ast.nodes(p).next() == Some(node)
            });
            let what = if is_call { "call" } else { "use" };
            d = d.with_fix(
                format!("rename the {what} to `{r}`"),
                Applicability::Safe,
                vec![Edit { span, replace: r }],
            );
            // The qualifier's import may lose its only use; settled after
            // the walk.
            if let Some(q) = self.qualifier_of(node) {
                self.renamed.push((self.out.len(), q));
            }
        }
        self.out.push(d);
    }

    /// The import named by the first segment of a `FieldExpr` path.
    fn qualifier_of(&self, node: u32) -> Option<String> {
        let mut n = node;
        while self.ast.kind(n) == Some(SyntaxKind::FieldExpr) {
            n = self.ast.nodes(n).next()?;
        }
        if n == node {
            return None;
        }
        let q = self.ast.text(self.ast.lower(n)?);
        self.imports.by_name.contains_key(q).then(|| q.to_string())
    }

    /// After the walk: a rename that takes away an import's only use also
    /// removes that import, so applying it adds no E0162.
    fn settle_renames(&mut self) {
        for (at, q) in std::mem::take(&mut self.renamed) {
            let Some(imp) = self
                .imports
                .by_name
                .get(&q)
                .and_then(|&i| self.imports.list.get(i))
            else {
                continue;
            };
            if imp.uses != 1 {
                continue;
            }
            let span = imp.span;
            let Some(edits) = self
                .out
                .get_mut(at)
                .and_then(|d| d.fixes.first_mut())
                .map(|f| &mut f.edits)
            else {
                continue;
            };
            let stays = edits
                .first()
                .is_some_and(|e| e.replace.starts_with(&format!("{q}.")));
            if !stays {
                edits.push(delete_line(self.ast.src, span));
            }
        }
    }

    /// The replacement as this file writes it, and the import it goes
    /// through, when it can be written without a new import (N-29).
    fn render(&self, m: usize, r: &Replacement) -> Option<(String, Option<String>)> {
        if m == self.module {
            return Some((tail(r), None));
        }
        // In source order, so the choice never depends on hashing.
        let imp = self
            .imports
            .list
            .iter()
            .find(|imp| imp.binds && matches!(imp.target, Target::Module(t) if t == m))?;
        let seg = imp.name.clone();
        Some((format!("{seg}.{}", tail(r)), Some(seg)))
    }

    /// E0199, or the idiom's code, once per name per file (decision N-17).
    fn unknown(&mut self, t: u32) {
        let name = self.ast.text(t);
        if !self.unknown_reported.insert(name.to_string()) {
            return;
        }
        let span = self.ast.token_span(t);
        let d = match IDIOMS.iter().find(|(w, _, _)| *w == name) {
            Some(&(_, code, message)) => Diagnostic::error(code, span, message),
            None => Diagnostic::error(
                "E0199",
                span,
                format!(
                    "unknown name `{name}`: not a local, a parameter, an item of this module, \
                     or a module imported in this file"
                ),
            ),
        };
        self.out.push(d);
    }

    /// E0163 for a plain literal in an expression.
    fn plain_literal(&mut self, n: u32) {
        let excluded = self
            .parent()
            .and_then(|p| self.ast.kind(p))
            .is_some_and(|k| {
                matches!(
                    k,
                    SyntaxKind::TestDecl
                        | SyntaxKind::BenchDecl
                        | SyntaxKind::ForeignDecl
                        | SyntaxKind::RefineDef
                        | SyntaxKind::LiteralPat
                )
            });
        if excluded {
            return;
        }
        let toks: Vec<u32> = self.ast.tokens(n).collect();
        let Some(&start) = toks.first() else { return };
        let plain = self.ast.token(start).is_some_and(|t| {
            matches!(t.kind, TokenKind::StrStart(StrForm::Plain | StrForm::Block))
        });
        if !plain {
            return;
        }
        let mut braces = Vec::new();
        for &t in &toks {
            if self
                .ast
                .token(t)
                .is_some_and(|tok| tok.kind == TokenKind::StrPart)
            {
                scan_braces(self.ast.src, self.ast.token_span(t), &mut braces);
            }
        }
        let mut first = None;
        let mut matched = HashSet::new();
        for (i, b) in braces.iter().enumerate() {
            let Some(name) = &b.name else { continue };
            if self.names_binding(name) {
                first.get_or_insert(i);
                matched.insert(i);
            }
        }
        let Some(first) = first.and_then(|i| braces.get(i)) else {
            return;
        };
        let start_at = self.ast.token_span(start).start as usize;
        let mut embed = vec![insert(start_at, "f")];
        let mut keep = Vec::new();
        for (i, b) in braces.iter().enumerate() {
            if matched.contains(&i) {
                if let Some(dollar) = b.dollar {
                    embed.push(Edit {
                        span: Span::new(dollar, dollar + 1),
                        replace: String::new(),
                    });
                }
                keep.push(insert(b.open, "\\"));
            } else {
                embed.push(insert(b.open, "\\"));
                if let Some(close) = b.close {
                    embed.push(insert(close, "\\"));
                }
            }
        }
        let name = first.name.clone().unwrap_or_default();
        let d = Diagnostic::error(
            "E0163",
            Span::new(first.dollar.unwrap_or(first.open), first.end),
            format!(
                "`{{{name}}}` in a plain literal is two braces and a word, not the value of \
                 `{name}`; a plain literal is a constant"
            ),
        )
        .with_fix(
            "embed the values with an `f` literal",
            Applicability::Review,
            embed,
        )
        .with_fix("keep the braces as text", Applicability::Review, keep);
        self.out.push(d);
    }

    /// Whether `name` is a binding in scope: a local, a parameter or a
    /// module constant (decision N-9). Marks a local used.
    fn names_binding(&mut self, name: &str) -> bool {
        if let Some(&id) = self.visible.get(name).and_then(|v| v.last()) {
            if let Some(b) = self.bindings.get_mut(id) {
                b.used = true;
            }
            return true;
        }
        self.table
            .lower
            .get(name)
            .is_some_and(|i| i.kind == ItemKind::Const)
    }
}

/// `T.f` or `f`.
fn tail(r: &Replacement) -> String {
    match &r.ty {
        Some(t) => format!("{t}.{}", r.name),
        None => r.name.clone(),
    }
}

fn insert(at: usize, text: &str) -> Edit {
    Edit {
        span: Span::new(at, at),
        replace: text.into(),
    }
}

/// An unescaped `{` in a plain literal: a placeholder-shaped `{ident}` (or
/// `${ident}`) when `name` is set, else a lone brace.
#[derive(Debug, PartialEq, Eq)]
struct Brace {
    open: usize,
    /// The unescaped `}` that closes a lone brace on the same part, if any.
    close: Option<usize>,
    /// The byte after the closing `}` of a placeholder shape.
    end: usize,
    name: Option<String>,
    dollar: Option<usize>,
}

/// Finds every unescaped brace in the raw text of one string part. A
/// lone `}` is recorded as a `Brace` with no name whose `open` is the `}`.
fn scan_braces(src: &str, span: Span, out: &mut Vec<Brace>) {
    let Some(text) = src.get(span.range()) else {
        return;
    };
    let base = span.start as usize;
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(&c) = bytes.get(i) {
        match c {
            b'\\' => {
                // `\u{HEX}` is one escape: its braces are not braces.
                if bytes.get(i + 1) == Some(&b'u') && bytes.get(i + 2) == Some(&b'{') {
                    let close = bytes
                        .get(i + 3..)
                        .and_then(|r| r.iter().position(|&b| b == b'}'));
                    i = close.map_or(bytes.len(), |k| i + 3 + k + 1);
                } else {
                    i += 2;
                }
            }
            b'{' => {
                let mut j = i + 1;
                let ident_start = j;
                while bytes
                    .get(j)
                    .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
                {
                    j += 1;
                }
                let ident = text.get(ident_start..j).unwrap_or_default();
                let shaped = !ident.is_empty()
                    && ident != "_"
                    && ident
                        .as_bytes()
                        .first()
                        .is_some_and(|b| !b.is_ascii_digit())
                    && bytes.get(j) == Some(&b'}');
                let dollar = (i > 0 && bytes.get(i - 1) == Some(&b'$') && !escaped(bytes, i - 1))
                    .then(|| base + i - 1);
                if shaped {
                    out.push(Brace {
                        open: base + i,
                        close: Some(base + j),
                        end: base + j + 1,
                        name: Some(ident.to_string()),
                        dollar,
                    });
                    i = j + 1;
                } else {
                    out.push(Brace {
                        open: base + i,
                        close: None,
                        end: base + i + 1,
                        name: None,
                        dollar: None,
                    });
                    i += 1;
                }
            }
            b'}' => {
                out.push(Brace {
                    open: base + i,
                    close: None,
                    end: base + i + 1,
                    name: None,
                    dollar: None,
                });
                i += 1;
            }
            _ => i += 1,
        }
    }
}

/// Whether the byte at `at` is preceded by an odd run of backslashes.
fn escaped(bytes: &[u8], at: usize) -> bool {
    let mut k = at;
    let mut n = 0;
    while k > 0 && bytes.get(k - 1) == Some(&b'\\') {
        n += 1;
        k -= 1;
    }
    n % 2 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<(Option<String>, bool)> {
        let mut out = Vec::new();
        scan_braces(text, Span::new(0, text.len()), &mut out);
        out.into_iter()
            .map(|b| (b.name, b.dollar.is_some()))
            .collect()
    }

    #[test]
    fn braces_skip_escapes_and_find_shapes() {
        assert_eq!(
            names(r"\{a} {b}"),
            vec![(None, false), (Some("b".into()), false)]
        );
        assert_eq!(names("${x}"), vec![(Some("x".into()), true)]);
        assert_eq!(names(r"\${x}"), vec![(Some("x".into()), false)]);
        assert_eq!(names("{3}"), vec![(None, false), (None, false)]);
        assert_eq!(names("{ a }"), vec![(None, false), (None, false)]);
        assert_eq!(names(r"\u{ab} {c}"), vec![(Some("c".into()), false)]);
        assert_eq!(names(r"line\u{a}{b}"), vec![(Some("b".into()), false)]);
    }
}
