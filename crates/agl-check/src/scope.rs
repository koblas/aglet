//! Local names (spec section 7, "Bindings and assignment", and section 1):
//! E0160 shadowing, E0161 unused bindings, E0163 placeholders in plain
//! literals, E0199 unknown names and the name-based foreign idioms.
//!
//! One preorder walk per file with explicit stacks; design note 006 gives
//! the scope of each binding form.

use crate::imports::{FileImports, Target};
use crate::items::{ItemKind, ItemTable};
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

/// Prelude constructors with one field.
const PRELUDE_ONE_FIELD: &[&str] = &["Some", "Ok", "Err"];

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

struct Walk<'a, 'b> {
    ast: &'b Ast<'a>,
    unit: usize,
    table: &'b ItemTable,
    tables: &'b [ItemTable],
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
}

/// Runs the scope walk over one file.
pub(crate) fn check_file(
    ast: &Ast<'_>,
    unit: usize,
    table: &ItemTable,
    tables: &[ItemTable],
    imports: &mut FileImports,
    out: &mut Vec<Diagnostic>,
) {
    let mut w = Walk {
        ast,
        unit,
        table,
        tables,
        imports,
        out,
        bindings: Vec::new(),
        scopes: Vec::new(),
        visible: HashMap::new(),
        pending: HashMap::new(),
        open: Vec::new(),
        ensures: 0,
        unknown_reported: HashSet::new(),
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
                    self.use_name(t);
                }
            }
            SyntaxKind::PathType | SyntaxKind::CtorPat => {
                if let Some(t) = self.ast.qualifier(n) {
                    self.use_qualifier(t);
                }
            }
            SyntaxKind::FnPath => {
                // The rest of a `deprecated use` path is slice 007's.
                if let Some(t) = self.ast.qualifier(n) {
                    self.imports.use_name(self.ast.text(t));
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
            _ => {}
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

    /// The field count of the constructor a `CtorPat` names, when known.
    fn field_count(&self, ctor_pat: u32) -> Option<usize> {
        let name = self.ast.text(self.ast.upper(ctor_pat)?);
        match self.ast.qualifier(ctor_pat) {
            Some(q) => {
                let imp = self.imports.by_name.get(self.ast.text(q))?;
                match self.imports.list.get(*imp)?.target {
                    Target::Module(m) => self.tables.get(m)?.ctors.get(name).copied(),
                    _ => None,
                }
            }
            None => self
                .table
                .ctors
                .get(name)
                .copied()
                .or_else(|| PRELUDE_ONE_FIELD.contains(&name).then_some(1)),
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
            let what = match item.kind {
                ItemKind::Fn => "function",
                ItemKind::Const => "constant",
                ItemKind::Foreign => "foreign function",
            };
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

    fn use_name(&mut self, t: u32) {
        let name = self.ast.text(t);
        if !self.resolves(name) {
            self.unknown(t);
        }
    }

    fn use_qualifier(&mut self, t: u32) {
        let name = self.ast.text(t);
        if !self.imports.use_name(name) {
            self.unknown(t);
        }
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
