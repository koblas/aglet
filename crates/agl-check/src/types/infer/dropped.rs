//! An error dropped without its name (spec section 9, "Dropping an error"):
//! `match-error-ignored`, the fix of `name-binding-unused` on an error, and
//! `let _ =` of one. Design note 1097.
//!
//! What a `_` covers is found as its `match` or `guard let` closes
//! ([`super::exhaust`]), and judged here once the file is typed: every way out
//! of its arm or block must then be another error, unless the value matched
//! is read again. Test files are exempt.

use super::exhaust::{Leftover, SHOWN};
use super::place::Root;
use super::{Walk, unread};
use crate::types::ty::{Def, Ty, has_unknown};
use agl_syntax::tree::WalkEvent;
use agl_syntax::{Diagnostic, Span, SyntaxKind};
use std::collections::{HashMap, HashSet};

/// A `_`, or a name nothing reads, that covers an error.
pub(super) struct Dropped {
    /// The pattern's node.
    pub(super) at: u32,
    pub(super) left: Left,
    /// The arm or the `guard let` it is of.
    pub(super) form: u32,
    /// The local that is matched there, if the value matched is a name.
    pub(super) of: Option<usize>,
}

/// What a `_` covers of an error.
#[derive(Clone)]
pub(super) enum Left {
    /// Nothing that has to be named.
    Nothing,
    Named(Leftover),
    /// The search took too long to say.
    Unsure,
}

/// The ways to drop an error with no pattern.
enum Lost<'a> {
    /// The name of an error.
    Name(&'a str),
    /// `r.is_ok()` or `r.is_err()`, by the method's name.
    Asked(String),
}

impl Lost<'_> {
    fn advice(&self) -> &'static str {
        match self {
            Lost::Name(_) => "name the error in the pattern, or use it",
            Lost::Asked(_) => "handle the `Result` with `?` or `match`",
        }
    }
}

/// Where the locals of the file are named.
struct Locals {
    /// Every name of each local that is matched, in source order.
    uses: HashMap<usize, Vec<u32>>,
    /// The node that declares each local.
    decls: HashMap<usize, u32>,
}

/// Where a matched local is read again.
#[derive(Default)]
struct Again {
    /// In the arm or the block itself.
    within: bool,
    /// Where the last read starts that can follow the `match`.
    after: Option<u32>,
}

impl Walk<'_, '_> {
    /// Whether the rules on dropped errors hold in this file.
    pub(super) fn errors_kept(&self) -> bool {
        !self.env.pkg.is_test(self.unit)
    }

    /// Records the `_` or name `at` after the `else` of guard `stmt`, on an
    /// error of type `error`.
    pub(super) fn guard_error(&mut self, stmt: u32, at: u32, error: &Ty) {
        if !self.errors_kept() {
            return;
        }
        let name = self.ast.kind(at) == Some(SyntaxKind::BindPat);
        if name {
            self.error_names.extend(self.res.binds.get(&at));
        }
        if name && !self.unused_names.contains(&self.ast.span(at)) {
            return;
        }
        self.guard_errors.push((at, stmt, error.clone()));
    }

    /// `call-discard-forbidden` for a `let _ =` at `stmt` of `value`, when
    /// that is the name of an error, or asks a `Result` which it is.
    pub(super) fn discarded_error(&mut self, stmt: u32, value: u32) {
        let Some(lost) = self.lost_error(value) else {
            return;
        };
        let how = lost.advice();
        let message = match &lost {
            Lost::Name(name) => format!("`let _ =` drops the error `{name}`: {how}"),
            Lost::Asked(name) => {
                format!("`let _ =` discards the answer of `{name}`, and the error with it: {how}")
            }
        };
        self.error("call-discard-forbidden", self.ast.span(stmt), message);
    }

    /// What to do with `value` instead of `let _ =`, where that is refused
    /// as the drop of an error.
    pub(super) fn discard_advice(&self, value: u32) -> Option<&'static str> {
        self.lost_error(value).map(|l| l.advice())
    }

    /// The error that is dropped when nothing uses `value`. Always `None` in
    /// a test file.
    fn lost_error(&self, value: u32) -> Option<Lost<'_>> {
        if !self.errors_kept() {
            return None;
        }
        let mut value = self.ast.unparen(value);
        // `!r.is_ok()` is `r.is_err()`, but `!e` uses an error `e`.
        let negated = self.ast.kind(value) == Some(SyntaxKind::PrefixExpr);
        while self.ast.kind(value) == Some(SyntaxKind::PrefixExpr) {
            value = self.ast.unparen(self.ast.nodes(value).next()?);
        }
        match self.ast.kind(value)? {
            SyntaxKind::NameExpr if !negated => {
                let id = self.res.locals.get(&value)?;
                self.error_names
                    .contains(id)
                    .then(|| Lost::Name(self.ast.lower(value).map_or("", |t| self.ast.text(t))))
            }
            SyntaxKind::CallExpr => {
                let callee = self.ast.nodes(value).next()?;
                let f = (self.facts.std.get(&callee))
                    .filter(|f| f.owner == "Result" && matches!(&*f.name, "is_ok" | "is_err"))?;
                let of = self.type_at(self.ast.nodes(callee).next()?)?;
                (!has_unknown(&of, 0)).then(|| Lost::Asked(f.name.to_string()))
            }
            _ => None,
        }
    }

    /// `call-result-ok-forbidden` at the name of std member `owner.name`
    /// that node `n` names: whether that is refused here.
    pub(super) fn result_ok(&mut self, n: u32, owner: &str, name: &str) -> bool {
        if (owner, name) != ("Result", "ok") || !self.errors_kept() {
            return false;
        }
        let span = self.ast.tokens(n).last().map(|t| self.ast.token_span(t));
        self.error(
            "call-result-ok-forbidden",
            span.unwrap_or(self.ast.span(n)),
            "`ok` turns every error into `None`, so only a test file may call it: handle the `Result` with `match`, or pass the error on with `?`".to_string(),
        );
        true
    }

    /// Judges what the walk recorded, and the fixes of the unused names.
    pub(super) fn dropped_errors(&mut self) {
        if !self.errors_kept() {
            return;
        }
        let mut found = std::mem::take(&mut self.dropped);
        for (at, form, error) in std::mem::take(&mut self.guard_errors) {
            let known = !matches!(self.tab.resolve(&error), Ty::Unknown | Ty::Var(_));
            if known {
                found.push(Dropped {
                    at,
                    left: self.named_errors(&error).map_or(Left::Nothing, Left::Named),
                    form,
                    of: (self.ast.nodes(form).nth(1)).and_then(|v| self.local_at(v)),
                });
            }
        }
        let locals = Locals {
            uses: self.uses_of(found.iter().filter_map(|d| d.of).collect()),
            decls: self.res.binds.iter().map(|(&n, &id)| (id, n)).collect(),
        };
        // Whether `_` is accepted in place of each unused name.
        let mut names: HashMap<Span, bool> = HashMap::new();
        let mut refused: Vec<(u32, Leftover)> = Vec::new();
        let mut unsure: Vec<Span> = Vec::new();
        for d in found {
            let broken = self.has_error(self.ast.span(d.form));
            let kept = matches!(d.left, Left::Nothing)
                || !broken && self.leaves_with_error(d.form, d.of, &locals);
            if self.ast.kind(d.at) == Some(SyntaxKind::BindPat) {
                *names.entry(self.ast.span(d.at)).or_insert(true) &= kept;
                continue;
            }
            if kept || broken {
                continue;
            }
            match d.left {
                Left::Nothing => {}
                // One `_` over two `Result`s is one report.
                Left::Named(left) => match refused.last_mut() {
                    Some((at, first)) if *at == d.at => {
                        first.open |= left.open;
                        first.patterns.extend(left.patterns);
                    }
                    _ => refused.push((d.at, left)),
                },
                Left::Unsure => {
                    let m = self.origins().parent(d.form).unwrap_or(d.form);
                    unsure.push(self.ast.span(m));
                }
            }
        }
        for (at, left) in refused {
            let d = self.ignored(at, &left);
            self.out.push(d);
        }
        for m in unsure {
            // The check of its coverage may have given up as well, and this
            // adds nothing to another error of the whole `match`.
            if !self.out.iter().any(|d| d.span == m) {
                self.too_complex(m);
            }
        }
        self.unused_error_fixes(&names);
    }

    /// The local that expression `v` is the name of.
    pub(super) fn local_at(&self, v: u32) -> Option<usize> {
        self.res.locals.get(&self.ast.unparen(v)).copied()
    }

    /// Every name of each of `locals` in the file, in source order.
    fn uses_of(&self, locals: HashSet<usize>) -> HashMap<usize, Vec<u32>> {
        let mut out: HashMap<usize, Vec<u32>> = HashMap::new();
        if locals.is_empty() {
            return out;
        }
        for (&n, id) in &self.res.locals {
            if locals.contains(id) {
                out.entry(*id).or_default().push(n);
            }
        }
        for uses in out.values_mut() {
            uses.sort_unstable_by_key(|&n| self.ast.span(n).start);
        }
        out
    }

    /// Whether an error in `body`, other than a name nothing reads, may have
    /// left a type of it unknown.
    pub(super) fn has_error(&self, body: Span) -> bool {
        self.out.iter().any(|d| {
            body.start <= d.span.start
                && d.span.end <= body.end
                && d.code != "name-binding-unused"
                && !agl_syntax::codes::is_format(d.code)
        })
    }

    /// The report at `at`, a `_` or a `..`.
    fn ignored(&self, at: u32, left: &Leftover) -> Diagnostic {
        let rest = self.ast.kind(at) == Some(SyntaxKind::RestPat);
        let sign = if rest { ".." } else { "_" };
        let error = self.name_of(&left.error);
        let shown: Vec<String> = (left.patterns.iter().take(SHOWN))
            .map(|p| format!("`{p}`"))
            .collect();
        let message = if left.open {
            format!(
                "this `{sign}` drops an error of type `{error}`, which each caller chooses, so no pattern here names it: return the error, or pass it on"
            )
        } else {
            let how = if shown.is_empty() {
                "bind the error and use it".to_string()
            } else {
                format!("name what may be dropped, as in {}", shown.join(", "))
            };
            format!(
                "this `{sign}` drops a `{error}` without naming it: {how}; or leave with another error"
            )
        };
        Diagnostic::error("match-error-ignored", self.ast.span(at), message)
    }

    /// Takes the fix to `_` from each `name-binding-unused` on an error, or
    /// on an answer about one, where `_` is refused or that is not known.
    fn unused_error_fixes(&mut self, names: &HashMap<Span, bool>) {
        if self.unused_names.is_empty() {
            return;
        }
        for &(index, value, _) in &self.res.wholes {
            if let Some(how) = self.discard_advice(value)
                && let Some(d) = self.out.get_mut(index)
            {
                d.fixes.clear();
                d.message.push_str("; ");
                d.message.push_str(how);
            }
        }
        let errors = self.error_patterns();
        for d in self.out.iter_mut() {
            if d.code != "name-binding-unused" {
                continue;
            }
            let refused = match names.get(&d.span) {
                Some(accepted) => !accepted,
                None => errors.contains(&d.span),
            };
            if refused {
                d.fixes.clear();
                d.message
                    .push_str("; name the error in the pattern, or use it");
            }
        }
    }

    /// The names written for an error, `Err(e)`, `Err(e is T)` and `else e`.
    fn error_patterns(&self) -> HashSet<Span> {
        let ast = self.ast;
        let mut out = HashSet::new();
        for ev in ast.tree().preorder() {
            let WalkEvent::Enter(n) = ev else { continue };
            let list = match ast.kind(n) {
                Some(SyntaxKind::GuardElse) => Some(n),
                Some(SyntaxKind::CtorPat)
                    if ast.qualifier(n).is_none()
                        && ast.upper(n).is_some_and(|t| ast.text(t) == "Err") =>
                {
                    ast.node_of(n, SyntaxKind::SubPatList)
                }
                _ => None,
            };
            out.extend(
                list.into_iter()
                    .flat_map(|l| ast.nodes(l))
                    .filter(|&b| {
                        matches!(ast.kind(b), Some(SyntaxKind::BindPat | SyntaxKind::IsPat))
                    })
                    .filter_map(|b| ast.lower(b).map(|t| ast.token_span(t))),
            );
        }
        out
    }

    /// Whether the error that `form`, an arm or a `guard let` on local `of`,
    /// covers is kept: `of` is read again, or every way out of the body is an
    /// error: its value or one it assigns, each `return` in it, and no jump
    /// to a loop around it before such an assignment.
    fn leaves_with_error(&self, form: u32, of: Option<usize>, locals: &Locals) -> bool {
        let again = of.map_or(Again::default(), |id| self.read_again(form, id, locals));
        if again.within {
            return true;
        }
        let assigned = self.assigned_error(form, locals);
        if again.after.is_none() && assigned.is_none() && !self.ends_with_error(form) {
            return false;
        }
        let within = self.ast.span(form);
        let mut work: Vec<u32> = self.ast.nodes(form).last().into_iter().collect();
        while let Some(n) = work.pop() {
            match self.ast.kind(n) {
                Some(SyntaxKind::Lambda) => continue,
                Some(SyntaxKind::ReturnStmt) => {
                    let value = self.ast.nodes(n).next();
                    if !value.is_some_and(|v| self.ends_with_error(v)) {
                        return false;
                    }
                }
                Some(SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt) => {
                    let target = self.ast.parsed.loops.target(n);
                    let drops = target.is_some_and(|t| {
                        let around = self.ast.span(t.node);
                        around.start < within.start
                            && again.after.is_none_or(|r| r < around.end)
                            && assigned.is_none_or(|end| self.ast.span(n).start < end)
                    });
                    if drops {
                        return false;
                    }
                }
                _ => {}
            }
            work.extend(self.ast.nodes(n));
        }
        true
    }

    /// Where the first statement of the body of `form` ends that assigns an
    /// error to a place from outside it, which nothing later there replaces.
    fn assigned_error(&self, form: u32, locals: &Locals) -> Option<u32> {
        let ast = self.ast;
        let body = ast.nodes(form).last()?;
        if ast.kind(body) != Some(SyntaxKind::Block) {
            return None;
        }
        let assigns = |s: u32| {
            let mut parts = ast.nodes(s);
            if ast.kind(s) != Some(SyntaxKind::AssignStmt) {
                return None;
            }
            let (place, value) = (self.place(parts.next()?)?, parts.next()?);
            Some((ast.span(s), place, self.holds_err(value)))
        };
        let outside = |root: Root| match root {
            Root::SelfValue => true,
            Root::Local(id) => {
                (locals.decls.get(&id)).is_none_or(|&d| ast.span(d).start < ast.span(body).start)
            }
        };
        let kept: Vec<_> = (ast.nodes(body).filter_map(assigns))
            .filter(|(_, place, error)| *error && outside(place.root))
            .collect();
        if kept.is_empty() {
            return None;
        }
        let mut replaced = Vec::new();
        let mut work = vec![body];
        while let Some(n) = work.pop() {
            replaced.extend(assigns(n).filter(|(_, _, error)| !error));
            work.extend(ast.nodes(n));
        }
        (kept.into_iter())
            .find(|(at, place, _)| {
                !(replaced.iter()).any(|(l, whole, _)| l.start >= at.end && whole.holds(place))
            })
            .map(|(at, ..)| at.end)
    }

    /// Where the value of local `id`, which `form`, an arm or a `guard let`,
    /// matches, is read again before it is replaced.
    fn read_again(&self, form: u32, id: usize, locals: &Locals) -> Again {
        let origins = self.origins();
        let Some(body) = self.ast.nodes(form).last() else {
            return Again::default();
        };
        let inside = self.ast.span(body);
        let whole = match self.ast.kind(form) {
            Some(SyntaxKind::MatchArm) => origins.parent(form).unwrap_or(form),
            _ => form,
        };
        let end = self.ast.span(whole).end;
        let holds = |a: Span, b: Span| a.start <= b.start && b.end <= a.end;
        // Each assignment to the local, with the block it is a statement of.
        let mut writes: Vec<(Span, u32)> = Vec::new();
        let mut reads: Vec<u32> = Vec::new();
        for &n in locals.uses.get(&id).into_iter().flatten() {
            let mut place = n;
            while let Some(p) = origins.parent(place)
                && self.ast.kind(p) == Some(SyntaxKind::FieldExpr)
            {
                place = p;
            }
            let assigned = origins.parent(place).filter(|&s| {
                self.ast.kind(s) == Some(SyntaxKind::AssignStmt)
                    && self.ast.nodes(s).next() == Some(place)
            });
            match assigned {
                None => reads.push(n),
                Some(s) if place == n => {
                    writes.extend(origins.parent(s).map(|b| (self.ast.span(s), b)));
                }
                Some(_) => {}
            }
        }
        let replaced = |read: Span| {
            writes.iter().any(|&(w, block)| {
                w.start >= inside.start
                    && w.end <= read.start
                    && (block == body || holds(self.ast.span(block), read))
            })
        };
        // The next turn of a loop may replace the value before a later read.
        let turns = self.loop_around(whole, locals.decls.get(&id).copied());
        let next_turn = turns.is_some_and(|l| writes.iter().any(|&(w, _)| holds(l, w)));
        let mut again = Again::default();
        for &n in reads.iter().rev() {
            let at = self.ast.span(n);
            if at.start < inside.start {
                break;
            }
            if holds(inside, at) {
                again.within |= !replaced(at);
            } else if !next_turn
                && again.after.is_none()
                && at.start >= end
                && !replaced(at)
                && self.can_follow(whole, n)
            {
                again.after = Some(at.start);
            }
        }
        again
    }

    /// The outermost loop around `n` that `decl` is not in.
    fn loop_around(&self, n: u32, decl: Option<u32>) -> Option<Span> {
        let origins = self.origins();
        let decl = decl.map(|d| self.ast.span(d).start);
        std::iter::successors(origins.parent(n), |&p| origins.parent(p))
            .filter(|&p| (self.ast.kind(p)).is_some_and(agl_syntax::loops::is_loop))
            .map(|p| self.ast.span(p))
            .take_while(|l| decl.is_none_or(|d| d < l.start || l.end <= d))
            .last()
    }

    /// Whether `later`, which starts after `m` ends, can run after it: it is
    /// in no other branch, and the code around `m` does not always leave.
    fn can_follow(&self, m: u32, later: u32) -> bool {
        let origins = self.origins();
        let read = self.ast.span(later);
        let mut at = m;
        loop {
            if self.never_ends(at) && !self.jumps(at) {
                return false;
            }
            let Some(up) = origins.parent(at) else {
                return false;
            };
            if read.end <= self.ast.span(up).end {
                return match self.ast.kind(up) {
                    Some(SyntaxKind::IfExpr) => self.ast.nodes(up).next() == Some(at),
                    Some(SyntaxKind::MatchExpr) => self.ast.kind(at) != Some(SyntaxKind::MatchArm),
                    Some(SyntaxKind::SelectExpr) => false,
                    _ => true,
                };
            }
            at = up;
        }
    }

    /// Whether a `break` or `continue` is in `n`.
    fn jumps(&self, n: u32) -> bool {
        let mut work = vec![n];
        while let Some(n) = work.pop() {
            match self.ast.kind(n) {
                Some(SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt) => return true,
                Some(SyntaxKind::Lambda) => {}
                _ => work.extend(self.ast.nodes(n)),
            }
        }
        false
    }

    /// Whether the value of `n`, through blocks, `if` and `match`, always
    /// has an `Err(…)` written in it, or there is none because `n` does not
    /// end.
    fn ends_with_error(&self, n: u32) -> bool {
        self.ends(n).into_iter().all(|e| match e {
            End::Value(v) | End::Assigned(v) => self.holds_err(v) || self.raises(v),
            End::Nothing => false,
        })
    }

    /// Whether `v` is `Err(…)`, or a tuple, record or variant written with
    /// one in it.
    fn holds_err(&self, v: u32) -> bool {
        let mut work = vec![v];
        while let Some(v) = work.pop() {
            let v = self.ast.unparen(v);
            if self.is_err_call(v) {
                return true;
            }
            match self.ast.kind(v) {
                Some(SyntaxKind::TupleExpr) => work.extend(self.ast.nodes(v)),
                Some(SyntaxKind::CallExpr)
                    if (self.ast.nodes(v).next())
                        .is_some_and(|c| self.facts.ctors.contains_key(&c)) =>
                {
                    let args = self.ast.node_of(v, SyntaxKind::ArgList);
                    work.extend(
                        (args.into_iter().flat_map(|l| self.ast.nodes(l)))
                            .filter(|&a| self.ast.kind(a) == Some(SyntaxKind::Arg))
                            .filter_map(|a| self.ast.nodes(a).last()),
                    );
                }
                _ => {}
            }
        }
        false
    }

    /// Whether `v` is `Err(…)?`, which leaves with that error.
    fn raises(&self, v: u32) -> bool {
        self.ast.kind(v) == Some(SyntaxKind::TryExpr)
            && (self.ast.nodes(v).next()).is_some_and(|e| self.is_err_call(self.ast.unparen(e)))
    }

    fn is_err_call(&self, v: u32) -> bool {
        self.err_argument(v).is_some()
    }

    /// What `v`, a call `Err(x)`, wraps: `x`.
    pub(super) fn err_argument(&self, v: u32) -> Option<u32> {
        self.result_ctor(v, "Err")
    }

    /// The argument of `v` when it is a call of the prelude's `ctor`.
    pub(super) fn result_ctor(&self, v: u32, ctor: &str) -> Option<u32> {
        if self.ast.kind(v) != Some(SyntaxKind::CallExpr) {
            return None;
        }
        let callee = self.ast.nodes(v).next()?;
        if !matches!(
            self.facts.ctors.get(&callee),
            Some(Ty::Named(Def::Prelude("Result"), _))
        ) || self.ast.upper(callee).map(|t| self.ast.text(t)) != Some(ctor)
        {
            return None;
        }
        self.ast.first_arg(v)
    }

    /// The values `n` may have, through parentheses, blocks, `if` and
    /// `match`. A part that never ends normally adds none.
    pub(super) fn ends(&self, n: u32) -> Vec<End> {
        let ast = self.ast;
        let mut out = Vec::new();
        let mut work = vec![n];
        while let Some(n) = work.pop() {
            let Some(kind) = ast.kind(n) else { continue };
            match kind {
                SyntaxKind::ParenExpr | SyntaxKind::ExprStmt => work.extend(ast.nodes(n).next()),
                SyntaxKind::MatchArm | SyntaxKind::GuardStmt => work.extend(ast.nodes(n).last()),
                SyntaxKind::ReturnStmt | SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt => {}
                _ if self.never_ends(n) => {}
                SyntaxKind::Block => match ast.nodes(n).last() {
                    Some(last)
                        if matches!(
                            ast.kind(last),
                            Some(SyntaxKind::ExprStmt | SyntaxKind::AssignStmt)
                        ) =>
                    {
                        work.push(last);
                    }
                    _ => out.push(End::Nothing),
                },
                SyntaxKind::IfExpr => {
                    let parts: Vec<u32> = ast.nodes(n).skip(1).collect();
                    if parts.len() < 2 {
                        out.push(End::Nothing);
                    }
                    work.extend(parts);
                }
                SyntaxKind::MatchExpr => {
                    work.extend(
                        ast.nodes(n)
                            .filter(|&a| ast.kind(a) == Some(SyntaxKind::MatchArm)),
                    );
                }
                SyntaxKind::AssignStmt => {
                    out.push(ast.nodes(n).nth(1).map_or(End::Nothing, End::Assigned));
                }
                SyntaxKind::AssertStmt if unread::assert_false(ast, n) => {}
                k if super::is_expr(k) => out.push(End::Value(n)),
                _ => out.push(End::Nothing),
            }
        }
        out
    }

    /// Whether expression `n` has type `Never`.
    fn never_ends(&self, n: u32) -> bool {
        self.type_at(n).is_some_and(|t| matches!(t, Ty::Never))
    }
}

/// One way for an expression to end.
pub(super) enum End {
    Value(u32),
    /// An assignment of this value.
    Assigned(u32),
    /// A block or an `if` with no value.
    Nothing,
}
