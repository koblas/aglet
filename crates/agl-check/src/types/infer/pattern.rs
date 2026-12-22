//! Constructor sub-patterns and refutability (spec sections 2 and 7): the
//! E0200s of a sub-pattern list, E0109 and E0111. Design note 009.
//!
//! A constructor with one field takes one positional sub-pattern; with two
//! or more, its sub-patterns are field patterns, `field` or `field: p`, in
//! declaration order (decision PM-7). Whether a pattern can fail is decided
//! from the pattern and its constructor's declaration, not from the value's
//! type, so a refutable `let` over an `Unknown` value is still E0109.

use super::super::env::{Ctor, prelude_ctor};
use super::Walk;
use crate::imports::Target;
use crate::std_lib::PRELUDE_CTORS;
use crate::syntax::Ast;
use crate::types::StdShape;
use crate::types::ty::{Def, Ty};
use agl_syntax::diag::Edit;
use agl_syntax::{Applicability, Diagnostic, Span, SyntaxKind, TokenKind};
use std::collections::VecDeque;

/// Where a pattern that must not fail binds.
#[derive(Clone, Copy, Debug)]
pub(super) enum Site {
    /// `let pat = value`; `annotated` when it writes `: Type`.
    Let {
        stmt: u32,
        value: Option<u32>,
        annotated: bool,
    },
    /// The pattern of a `for` loop.
    For,
    /// A lambda's tuple parameter.
    Param,
}

/// Whether a pattern can fail to match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refut {
    /// It matches every value.
    No,
    /// It names a constructor that does not resolve, and nothing in it is
    /// known to fail.
    Unknown,
    /// This node, the outermost that can fail.
    Yes(u32),
}

impl Walk<'_, '_> {
    /// The constructor a `CtorPat` names, when it resolves and is visible
    /// here. A private or unknown one is E0197 or E0199 already.
    pub(super) fn pattern_ctor(&self, p: u32) -> Option<(String, Ctor)> {
        let t = self.ast.upper(p)?;
        let name = self.ast.text(t).to_string();
        let ctor = match self.ast.qualifier(p) {
            Some(q) => match self.env.import(self.unit, self.ast.text(q)) {
                Some(Target::Module(m)) => self
                    .env
                    .table(m)
                    .and_then(|tb| tb.ctors.get(&name))
                    .filter(|c| m == self.module || c.public)
                    .and_then(|_| self.env.pkg_ctor(m, &name)),
                Some(Target::Std(sm)) => sm
                    .ctors
                    .iter()
                    .any(|(c, _)| *c == name)
                    .then(|| self.env.std_ctor(sm.name, &name))
                    .flatten(),
                _ => None,
            },
            None => self
                .env
                .table(self.module)
                .filter(|tb| tb.ctors.contains_key(&name))
                .and_then(|_| self.env.pkg_ctor(self.module, &name))
                .or_else(|| prelude_ctor(&name)),
        }?;
        Some((name, ctor))
    }

    /// How many constructors the type `owner` has: one for a record, a
    /// newtype and a one-variant sum.
    fn ctor_count(&self, owner: &Ty) -> Option<usize> {
        match owner {
            Ty::Named(Def::Prelude(n), _) => {
                let count = PRELUDE_CTORS
                    .iter()
                    .filter_map(|(c, _)| prelude_ctor(c))
                    .filter(|c| matches!(&c.owner, Ty::Named(Def::Prelude(m), _) if m == n))
                    .count();
                (count > 0).then_some(count)
            }
            Ty::Named(Def::Std(m, n), _) => match self.env.std.shape(m, n)? {
                StdShape::Sum(vs) => Some(vs.len()),
                _ => Some(1),
            },
            Ty::Named(Def::Pkg { module, name }, _) => {
                let (unit, decl) = self.env.type_decl(*module, name)?;
                let ast = self.env.ast(unit)?;
                match ast.node_of(decl, SyntaxKind::SumDef) {
                    Some(sum) => Some(
                        ast.nodes(sum)
                            .filter(|&v| ast.kind(v) == Some(SyntaxKind::Variant))
                            .count(),
                    ),
                    None => Some(1),
                }
            }
            _ => None,
        }
    }

    /// Reads the sub-patterns of constructor pattern `p` against `c`'s
    /// fields (spec section 2, "Constructor patterns"), reporting the first
    /// problem as one E0200. Returns each sub-pattern to type, with the
    /// type of the field it names, or `Unknown`.
    pub(super) fn sub_patterns(
        &mut self,
        p: u32,
        name: &str,
        fields: &[(String, Ty)],
    ) -> Vec<(u32, Ty)> {
        let list = self.ast.node_of(p, SyntaxKind::SubPatList);
        let subs: Vec<u32> = list
            .map(|l| self.ast.nodes(l).collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        let plural = |n: usize| if n == 1 { "field" } else { "fields" };
        match (fields.len(), list) {
            (0, None) => {}
            (0, Some(l)) => {
                out.extend(subs.iter().filter_map(|&s| untyped(&self.ast, s)));
                self.error(
                    "match-field-count-mismatch",
                    self.ast.span(l),
                    format!("`{name}` has no fields: write `{name}` alone"),
                );
            }
            (n, None) => self.error(
                "match-field-count-mismatch",
                self.ast.span(p),
                format!(
                    "`{name}` has {n} {}: write `{name}(…)` with a pattern for each",
                    plural(n)
                ),
            ),
            (1, Some(l)) => self.one_field(l, name, &subs, fields, &mut out),
            (_, Some(l)) => self.field_patterns(l, name, &subs, fields, &mut out),
        }
        out
    }

    fn one_field(
        &mut self,
        list: u32,
        name: &str,
        subs: &[u32],
        fields: &[(String, Ty)],
        out: &mut Vec<(u32, Ty)>,
    ) {
        let field_ty = fields
            .first()
            .map(|(_, t)| t.clone())
            .unwrap_or(Ty::Unknown);
        match subs {
            [s] if self.ast.kind(*s) == Some(SyntaxKind::FieldPat) => {
                let Some(inner) = self.ast.nodes(*s).next() else {
                    return;
                };
                out.push((inner, field_ty));
                // `agl fmt` writes `value: value` as `value`, the positional
                // pattern, so its E0010 is the one diagnostic (PM-12).
                if self.shorthand(*s) {
                    return;
                }
                let (outer, at) = (self.ast.span(*s), self.ast.span(inner));
                let mut d = Diagnostic::error(
                    "match-field-form-invalid",
                    outer,
                    format!(
                        "`{name}` has one field, so it takes its sub-pattern positionally, without a label"
                    ),
                );
                if let Some(edits) =
                    self.deletion(Span::new(outer.start as usize, at.start as usize))
                {
                    d = d.with_fix("remove the label", Applicability::Safe, edits);
                }
                self.out.push(d);
            }
            [s] => out.push((*s, field_ty)),
            _ => {
                out.extend(subs.iter().filter_map(|&s| untyped(&self.ast, s)));
                self.error(
                    "match-field-count-mismatch",
                    self.ast.span(list),
                    format!("`{name}` has one field: write one pattern, `{name}(p)`"),
                );
            }
        }
    }

    /// Field patterns: each names a field of the constructor, once, in
    /// declaration order; every field is named unless `..` ends the list,
    /// and a `..` must skip something (decisions PM-7, PM-8).
    fn field_patterns(
        &mut self,
        list: u32,
        name: &str,
        subs: &[u32],
        fields: &[(String, Ty)],
        out: &mut Vec<(u32, Ty)>,
    ) {
        let mut problem: Option<Diagnostic> = None;
        let mut note = |d: Diagnostic| {
            if problem.is_none() {
                problem = Some(d);
            }
        };
        let mut seen = vec![false; fields.len()];
        let mut last: Option<usize> = None;
        let mut rest: Option<(u32, Option<u32>)> = None;
        let mut prev: Option<u32> = None;
        // Bare names that are not fields: their E0200 is the root cause.
        let mut stray: Vec<Span> = Vec::new();
        let mut strays: Vec<Span> = Vec::new();
        // The parts while every one is positional (design 660).
        let mut parts: Option<Vec<Part>> = Some(Vec::new());
        for (pos, &s) in subs.iter().enumerate() {
            match self.ast.kind(s) {
                Some(SyntaxKind::RestPat | SyntaxKind::FieldPat) => parts = None,
                _ => {
                    if let Some(ps) = parts.as_mut() {
                        ps.push(Part::pattern(&self.ast, s));
                    }
                }
            }
            let (label, target) = match self.ast.kind(s) {
                Some(SyntaxKind::RestPat) => {
                    rest = Some((s, prev));
                    continue;
                }
                Some(SyntaxKind::FieldPat) => (
                    self.ast.lower(s).map(|t| self.ast.text(t)),
                    self.ast.nodes(s).next(),
                ),
                Some(SyntaxKind::BindPat) => (self.ast.lower(s).map(|t| self.ast.text(t)), Some(s)),
                _ => {
                    out.push((s, Ty::Unknown));
                    note(Diagnostic::error(
                        "match-field-form-invalid",
                        self.ast.span(s),
                        format!(
                            "`{name}` has {} fields, so each sub-pattern is `field` or `field: pattern`",
                            fields.len()
                        ),
                    ));
                    prev = Some(s);
                    continue;
                }
            };
            prev = Some(s);
            let index = label.and_then(|l| fields.iter().position(|(f, _)| f == l));
            let ty = index
                .and_then(|i| fields.get(i))
                .map(|(_, t)| t.clone())
                .unwrap_or(Ty::Unknown);
            if let Some(t) = target {
                out.push((t, ty));
            }
            let label = label.unwrap_or_default();
            let span = self.ast.span(s);
            match index {
                None => {
                    // Only the reported problem's name: the others keep
                    // their E0161 until this E0200 is fixed.
                    let bare = self.ast.kind(s) == Some(SyntaxKind::BindPat);
                    if bare {
                        if stray.is_empty() {
                            stray.push(span);
                        }
                        strays.push(span);
                    }
                    // The example names the field at the part's own
                    // position, or the first past the field count.
                    let message = match fields.get(pos).or(fields.first()) {
                        Some((first, _)) if bare => {
                            let list: Vec<String> =
                                fields.iter().map(|(f, _)| format!("`{f}`")).collect();
                            format!(
                                "`{name}` has no field `{label}`: its fields are {}, and a pattern names each one, as `{first}` or `{first}: {label}`",
                                list.join(", ")
                            )
                        }
                        _ => format!("`{name}` has no field `{label}`"),
                    };
                    note(Diagnostic::error("match-field-unknown", span, message));
                }
                Some(i) if seen.get(i).copied().unwrap_or(false) => note(Diagnostic::error(
                    "match-field-duplicate",
                    span,
                    format!("the field `{label}` is named twice in this pattern"),
                )),
                Some(i) => {
                    if last.is_some_and(|l| l > i) {
                        let order: Vec<String> =
                            fields.iter().map(|(f, _)| format!("`{f}`")).collect();
                        note(Diagnostic::error(
                            "match-field-order-invalid",
                            span,
                            format!(
                                "write the fields of `{name}` in declaration order: {}",
                                order.join(", ")
                            ),
                        ));
                    }
                    if let Some(x) = seen.get_mut(i) {
                        *x = true;
                    }
                    last = Some(last.map_or(i, |l| l.max(i)));
                }
            }
        }
        let missing: Vec<String> = fields
            .iter()
            .zip(&seen)
            .filter(|(_, s)| !**s)
            .map(|((f, _), _)| format!("`{f}`"))
            .collect();
        // A `..` drops the fields it skips, as `_` would (linearity).
        if let Some((r, _)) = rest {
            let skipped: Vec<Ty> = fields
                .iter()
                .zip(&seen)
                .filter(|(_, s)| !**s)
                .map(|((_, t), _)| t.clone())
                .collect();
            self.lin.wilds.insert(r, Ty::Tuple(skipped));
        }
        match rest {
            None if !missing.is_empty() => note(Diagnostic::error(
                "match-field-missing",
                self.ast.span(list),
                format!(
                    "this pattern does not name {}; name each field, or end the list with `..`",
                    missing.join(", ")
                ),
            )),
            Some((r, Some(before))) if missing.is_empty() => {
                // A trailing comma after the `..` goes with it.
                let mut end = self.ast.span(r).end as usize;
                if let Some(rest) = self.ast.src.get(end..)
                    && let Some(after) = rest.strip_prefix(',')
                    && after.trim_start().starts_with(')')
                {
                    end += 1;
                }
                let span = Span::new(self.ast.span(before).end as usize, end);
                let mut d = Diagnostic::error(
                    "match-rest-unused",
                    self.ast.span(r),
                    format!("this pattern names every field of `{name}`, so `..` skips nothing"),
                );
                if let Some(edits) = self.deletion(span) {
                    d = d.with_fix("remove the `..`", Applicability::Safe, edits);
                }
                note(d);
            }
            _ => {}
        }
        if let Some(mut d) = problem {
            if let Some(mut ps) = parts {
                for p in &mut ps {
                    p.unused = strays.contains(&p.span)
                        && self
                            .out
                            .iter()
                            .any(|u| u.code == "name-binding-unused" && u.span == p.span);
                }
                let names: Vec<&str> = fields.iter().map(|(f, _)| f.as_str()).collect();
                if let Some(edits) = label_edits(&names, &ps, false) {
                    d = d.with_fix("label the fields", Applicability::Safe, edits);
                    // VL-5: the fix labels every stray, an unused one as
                    // `field: _`, so none keeps its E0161.
                    stray = strays;
                }
            }
            self.out.push(d);
            // PAT-1: the scope walk's E0161 on such a name, and its fix
            // `t: _`, would leave the E0200 standing.
            self.stray_names.extend(stray);
        }
    }

    /// Whether pattern `p` can fail to match. Walks the pattern breadth
    /// first, so the node returned is the outermost that can fail.
    pub(super) fn refutable(&self, p: u32) -> Refut {
        let mut work = VecDeque::from([p]);
        let mut unknown = false;
        while let Some(q) = work.pop_front() {
            match self.ast.kind(q) {
                Some(SyntaxKind::WildcardPat | SyntaxKind::BindPat | SyntaxKind::UnitPat) => {}
                Some(SyntaxKind::TuplePat) => work.extend(self.ast.nodes(q)),
                Some(SyntaxKind::LiteralPat | SyntaxKind::RangePat | SyntaxKind::IsPat) => {
                    return Refut::Yes(q);
                }
                // On an error union it matches one member only (design 750).
                Some(SyntaxKind::CtorPat)
                    if self.facts.ctor_member(q, |t| self.tab.resolve(t)).is_some() =>
                {
                    return Refut::Yes(q);
                }
                Some(SyntaxKind::CtorPat) => {
                    let count = self
                        .pattern_ctor(q)
                        .and_then(|(_, c)| self.ctor_count(&c.owner));
                    match count {
                        Some(1) => {
                            let list = self.ast.node_of(q, SyntaxKind::SubPatList);
                            for s in list.into_iter().flat_map(|l| self.ast.nodes(l)) {
                                match self.ast.kind(s) {
                                    Some(SyntaxKind::FieldPat) => {
                                        work.extend(self.ast.nodes(s).next());
                                    }
                                    Some(SyntaxKind::RestPat) => {}
                                    _ => work.push_back(s),
                                }
                            }
                        }
                        Some(_) => return Refut::Yes(q),
                        None => unknown = true,
                    }
                }
                _ => unknown = true,
            }
        }
        if unknown { Refut::Unknown } else { Refut::No }
    }

    /// The one positional sub-pattern of `Some(p)` or `Ok(p)`.
    pub(super) fn only_sub(&self, p: u32) -> Option<u32> {
        let list = self.ast.node_of(p, SyntaxKind::SubPatList)?;
        let mut subs = self.ast.nodes(list);
        let s = subs.next()?;
        let positional = !matches!(
            self.ast.kind(s),
            Some(SyntaxKind::FieldPat | SyntaxKind::RestPat)
        );
        (positional && subs.next().is_none()).then_some(s)
    }

    /// Whether field pattern `s` is `name: name` with nothing between but
    /// spaces: the form `agl fmt` rewrites to `name` (spec section 7).
    fn shorthand(&self, s: u32) -> bool {
        let Some(label) = self.ast.lower(s) else {
            return false;
        };
        let Some(inner) = self.ast.nodes(s).next() else {
            return false;
        };
        let name = self.ast.text(label);
        let text = self
            .ast
            .src
            .get(self.ast.span(s).range())
            .unwrap_or_default();
        self.ast.kind(inner) == Some(SyntaxKind::BindPat)
            && text.split_whitespace().collect::<String>() == format!("{name}:{name}")
    }

    /// The source text of `n` on one line, for a message.
    pub(super) fn source(&self, n: u32) -> String {
        let text = self
            .ast
            .src
            .get(self.ast.span(n).range())
            .unwrap_or_default();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// One edit deleting `span`, unless it holds a comment: a safe fix
    /// must not lose the author's text.
    pub(super) fn deletion(&self, span: Span) -> Option<Vec<Edit>> {
        let text = self.ast.src.get(span.range())?;
        (!text.contains("//")).then(|| {
            vec![Edit {
                span,
                replace: String::new(),
            }]
        })
    }

    /// E0109 when a binding pattern can fail: a `let`, a `for` loop's
    /// pattern or a lambda's tuple parameter (spec section 7). A `let`
    /// offers a review fix: `guard let … else { todo }` for an unannotated
    /// `let Some(p)` (PM-2), and `let p = value?` for an unannotated
    /// `let Ok(p)` in a function that returns a `Result` (PM-2, rev 241).
    /// `p` must not fail in either.
    pub(super) fn refutable_binding(&mut self, site: Site, pat: u32) {
        let Refut::Yes(at) = self.refutable(pat) else {
            return;
        };
        let what = self.source(at);
        let head = (self.ast.kind(pat) == Some(SyntaxKind::CtorPat)
            && self.ast.qualifier(pat).is_none())
        .then(|| self.ast.upper(pat).map(|t| self.ast.text(t)))
        .flatten();
        let message = match site {
            Site::Let { .. } => {
                // `guard let` takes only `Some(p)` and `Ok(p)` (E0111).
                let how = if matches!(head, Some("Some" | "Ok")) {
                    "take the value apart with `match`, or with `guard let … else`"
                } else {
                    "take the value apart with `match`"
                };
                format!(
                    "this `let` pattern can fail to match (`{what}` does not cover every value); {how}"
                )
            }
            Site::For => format!(
                "this `for` pattern can fail to match (`{what}` does not cover every value); bind a name and take it apart with `match` in the body"
            ),
            Site::Param => format!(
                "this parameter pattern can fail to match (`{what}` does not cover every value); take a name and use `match` in the body"
            ),
        };
        let mut d = Diagnostic::error(
            "match-binding-pattern-refutable",
            self.ast.span(pat),
            message,
        );
        let inner = self
            .only_sub(pat)
            .filter(|&s| self.refutable(s) == Refut::No);
        if let Site::Let {
            stmt,
            value: Some(v),
            annotated,
        } = site
            && let Some(sub) = inner
        {
            match head {
                Some("Some") if !annotated => {
                    let edits = self.guard_edits(stmt, v);
                    d = d.with_fix(
                        "rewrite as `guard let … else { todo }`",
                        Applicability::Review,
                        edits,
                    );
                }
                Some("Ok") if self.returns_result() => {
                    let text = self.source(sub);
                    let end = self.ast.span(v).end as usize;
                    let mut edits = vec![Edit {
                        span: self.ast.span(pat),
                        replace: text.clone(),
                    }];
                    // `let Ok(p): Result<T, E> = v` becomes `let p: T = v?`;
                    // an annotation of another form gets no fix.
                    let ann = if annotated {
                        self.ok_annotation(stmt)
                    } else {
                        Some(Vec::new())
                    };
                    if let Some(more) = ann {
                        edits.extend(more);
                        edits.push(Edit {
                            span: Span::new(end, end),
                            replace: "?".to_string(),
                        });
                        d = d.with_fix(
                            format!("rewrite as `let {text} = …?`"),
                            Applicability::Review,
                            edits,
                        );
                    }
                }
                _ => {}
            }
        }
        self.out.push(d);
    }

    /// The edit of a `let`'s `: Result<T, E>` to `: T`, or `None` when the
    /// annotation is not written that way.
    fn ok_annotation(&self, stmt: u32) -> Option<Vec<Edit>> {
        let ann = self
            .ast
            .nodes(stmt)
            .find(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type))?;
        let named = self.ast.kind(ann) == Some(SyntaxKind::PathType)
            && self.ast.qualifier(ann).is_none()
            && self
                .ast
                .upper(ann)
                .is_some_and(|t| self.ast.text(t) == "Result");
        if !named {
            return None;
        }
        let args = self.ast.node_of(ann, SyntaxKind::TypeArgs)?;
        let ok = self.ast.nodes(args).next()?;
        Some(vec![Edit {
            span: self.ast.span(ann),
            replace: self.source(ok),
        }])
    }

    /// Whether the innermost function or closure returns a `Result`: in a
    /// closure, its own result decides (PM-13).
    fn returns_result(&self) -> bool {
        self.fn_result().is_some_and(|t| {
            matches!(
                self.env.root(&self.tab.resolve(&t)),
                Ty::Named(Def::Prelude("Result"), _)
            )
        })
    }

    /// The edits of `let Some(p) = v` → `guard let Some(p) = v else { todo }`.
    fn guard_edits(&self, stmt: u32, v: u32) -> Vec<Edit> {
        let start = self.ast.span(stmt).start as usize;
        let end = self.ast.span(v).end as usize;
        let line = self
            .ast
            .src
            .get(..start)
            .and_then(|s| s.rfind('\n'))
            .map_or(0, |i| i + 1);
        let indent = self
            .ast
            .src
            .get(line..start)
            .unwrap_or_default()
            .chars()
            .take_while(|c| *c == ' ')
            .count();
        let pad = " ".repeat(indent);
        vec![
            Edit {
                span: Span::new(start, start),
                replace: "guard ".to_string(),
            },
            Edit {
                span: Span::new(end, end),
                replace: format!(" else {{\n{pad}  todo\n{pad}}}"),
            },
        ]
    }

    /// E0110 when a `while let` pattern is not `Some(p)` (spec section 7,
    /// IMP-22); [`Self::refutable_loop`] checks `p`. Returns whether the pattern
    /// is to be bound against an unknown value: when its head is not
    /// `Some`, matching it against the value would only repeat the mistake
    /// as an E0200.
    pub(super) fn loop_pattern(&mut self, pat: u32) -> bool {
        let is_some = self.ast.kind(pat) == Some(SyntaxKind::CtorPat)
            && self.pattern_ctor(pat).is_some_and(|(n, c)| {
                n == "Some" && matches!(c.owner, Ty::Named(Def::Prelude("Option"), _))
            });
        if !is_some {
            if self.ast.kind(pat) == Some(SyntaxKind::CtorPat) && self.pattern_ctor(pat).is_none() {
                return false;
            }
            let what = self.source(pat);
            self.error(
                "match-loop-pattern-invalid",
                self.ast.span(pat),
                format!(
                    "`while let` takes only `Some(p)`, not `{what}`: it loops while an `Option` is `Some`; use `while` with a `match` in the body"
                ),
            );
            return true;
        }
        false
    }

    /// E0110 when the pattern inside a `while let`'s `Some(…)` can fail.
    /// Runs once the pattern is bound: a constructor on an error union
    /// fails by the type it is bound to (design 750).
    pub(super) fn refutable_loop(&mut self, pat: u32) {
        if let Some(inner) = self.only_sub(pat)
            && let Refut::Yes(at) = self.refutable(inner)
        {
            let what = self.source(at);
            self.error(
                "match-loop-pattern-refutable",
                self.ast.span(inner),
                format!(
                    "the pattern inside `Some(…)` of a `while let` must match every value, but `{what}` can fail; bind a name and use `match` in the body"
                ),
            );
        }
    }

    /// E0111 when the pattern inside a guard's `Some(…)` or `Ok(…)` can fail.
    pub(super) fn refutable_guard(&mut self, head: u32) {
        let Some(inner) = self.only_sub(head) else {
            return;
        };
        if let Refut::Yes(at) = self.refutable(inner) {
            let what = self.source(at);
            let Some(wrapper) = self.ast.upper(head).map(|t| self.ast.text(t)) else {
                return;
            };
            self.error(
                "match-guard-pattern-refutable",
                self.ast.span(inner),
                format!(
                    "the pattern inside `{wrapper}(…)` must match every value, but `{what}` can fail; use `match`"
                ),
            );
        }
    }
}

/// One positional part of a constructor pattern or call, for
/// [`label_edits`].
pub(super) struct Part {
    pub(super) span: Span,
    /// The part's name when it is one lower-case identifier and nothing
    /// else: the name the swap guard and the own-name rule read.
    pub(super) name: Option<String>,
    /// Whether the part is a pattern name nothing uses (decision VL-5);
    /// always false for a call argument.
    pub(super) unused: bool,
}

impl Part {
    /// Sub-pattern `s` of a constructor pattern: a name pattern is its name.
    pub(super) fn pattern(ast: &Ast<'_>, s: u32) -> Self {
        let name = (ast.kind(s) == Some(SyntaxKind::BindPat))
            .then(|| ast.lower(s).map(|t| ast.text(t).to_string()))
            .flatten();
        Self {
            span: ast.span(s),
            name,
            unused: false,
        }
    }

    /// Argument `a` of a constructor call: a name expression of one
    /// lower-case token is its name.
    pub(super) fn argument(ast: &Ast<'_>, a: u32) -> Self {
        let name = ast.nodes(a).next().and_then(|e| {
            let mut toks = ast.tokens(e);
            let (Some(t), None) = (toks.next(), toks.next()) else {
                return None;
            };
            (ast.kind(e) == Some(SyntaxKind::NameExpr) && ast.token(t)?.kind == TokenKind::Lower)
                .then(|| ast.text(t).to_string())
        });
        Self {
            span: ast.span(a),
            name,
            unused: false,
        }
    }
}

/// The positional label fix (design 660): the edits that label each of
/// `parts` with the field at its position, or `None` when the parts are
/// not one per field or a bare name is another position's field, which
/// reads as a swap (VL-2). In a pattern (`call` false) a part already
/// named as its own field stays bare, and an unused name becomes
/// `field: _`.
pub(super) fn label_edits(fields: &[&str], parts: &[Part], call: bool) -> Option<Vec<Edit>> {
    if fields.len() < 2 || parts.len() != fields.len() {
        return None;
    }
    let swapped = parts.iter().enumerate().any(|(i, p)| {
        p.name
            .as_deref()
            .and_then(|n| fields.iter().position(|f| *f == n))
            .is_some_and(|j| j != i)
    });
    if swapped {
        return None;
    }
    let mut edits = Vec::new();
    for (p, f) in parts.iter().zip(fields) {
        if !call && p.name.as_deref() == Some(*f) {
            continue;
        }
        edits.push(if p.unused {
            Edit {
                span: p.span,
                replace: format!("{f}: _"),
            }
        } else {
            Edit {
                span: Span::new(p.span.start as usize, p.span.start as usize),
                replace: format!("{f}: "),
            }
        });
    }
    Some(edits)
}

/// Sub-pattern `s` typed `Unknown`: a field pattern's inner pattern, or
/// `s` itself; nothing for `..`.
pub(super) fn untyped(ast: &Ast<'_>, s: u32) -> Option<(u32, Ty)> {
    match ast.kind(s) {
        Some(SyntaxKind::FieldPat) => ast.nodes(s).next().map(|i| (i, Ty::Unknown)),
        Some(SyntaxKind::RestPat) => None,
        _ => Some((s, Ty::Unknown)),
    }
}

#[cfg(test)]
mod tests {
    use super::{Part, label_edits};
    use agl_syntax::Span;
    use agl_syntax::diag::apply_edits;

    /// The parts of `src`, split at `, `, each a bare name unless it holds
    /// a parenthesis or is `_`; `unused` names the unused ones.
    fn parts(src: &str, unused: &[&str]) -> Vec<Part> {
        let mut out = Vec::new();
        let mut at = 0;
        for p in src.split(", ") {
            let bare = !p.contains('(') && p != "_";
            out.push(Part {
                span: Span::new(at, at + p.len()),
                name: bare.then(|| p.to_string()),
                unused: unused.contains(&p),
            });
            at += p.len() + 2;
        }
        out
    }

    fn fixed(src: &str, unused: &[&str], call: bool) -> Option<String> {
        label_edits(&["left", "right"], &parts(src, unused), call).map(|e| apply_edits(src, &e))
    }

    #[test]
    fn labels_each_part_by_position() {
        assert_eq!(
            fixed("l, r", &[], false).as_deref(),
            Some("left: l, right: r")
        );
        assert_eq!(
            fixed("Num(n), _", &[], false).as_deref(),
            Some("left: Num(n), right: _")
        );
    }

    #[test]
    fn own_name_stays_bare_in_a_pattern_only() {
        assert_eq!(
            fixed("left, r", &[], false).as_deref(),
            Some("left, right: r")
        );
        assert_eq!(
            fixed("left, x", &[], true).as_deref(),
            Some("left: left, right: x")
        );
    }

    #[test]
    fn unused_pattern_name_becomes_wildcard() {
        assert_eq!(
            fixed("l, r", &["r"], false).as_deref(),
            Some("left: l, right: _")
        );
    }

    #[test]
    fn no_fix_on_swap_or_wrong_count() {
        assert_eq!(fixed("right, l", &[], false), None);
        assert_eq!(fixed("x, left", &[], true), None);
        assert_eq!(fixed("a", &[], false), None);
        assert_eq!(fixed("a, b, c", &[], false), None);
    }
}
