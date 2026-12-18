//! `select` (spec section 11, "Select"): what each arm is, what its name
//! binds, its guard, and the type of the whole. E0620, E0622, E0623 and
//! E0624. Design notes 042 and 055.
//!
//! An arm is `name = channel-expression [if guard] => body`. The channel
//! expression and the guard are typed first, then the arm is classified
//! as its body opens, so the name has its type before the body reads it.

use super::capture::second_class;
use super::{Expect, Frame, Walk};
use crate::types::ty::{Def, Tri, Ty};
use agl_syntax::{Keyword, Span, SyntaxKind, TokenKind, WalkEvent};

pub(super) use crate::syntax::{ArmParts, arm_parts};

/// The channel operation an arm's expression ends in.
enum Op {
    /// `receiver.recv(io)`.
    Recv,
    /// `sender.send(io, message)`.
    Send,
}

impl Walk<'_, '_> {
    /// What a `select` expecting `pexpect` expects of each arm's body:
    /// `X` of an expected `Result<X, _>`, or else the first body's type
    /// that is not `Never`, as for a `match`. A dropped `select` is one
    /// E0330 at the `select`, so its bodies are not statements.
    pub(super) fn select_arm_expect(&self, pexpect: Expect, first: Option<Ty>) -> Expect {
        match pexpect {
            Expect::Ty(e) => match self.tab.shallow(&e) {
                Ty::Named(Def::Prelude("Result"), args) => match args.first() {
                    Some(t) => Expect::Ty(t.clone()),
                    None => Expect::None,
                },
                // Not a `Result`: one E0200 at the `select`, none inside.
                _ => Expect::None,
            },
            Expect::None | Expect::Discard => match first {
                Some(t) => Expect::Ty(t),
                None => Expect::None,
            },
        }
    }

    /// Classifies the open arm as its body opens, and binds its name: a
    /// `recv` arm's to `Option<T>`, a `send` arm's to `Result<(), Closed>`
    /// (rule 5). Any
    /// other expression is E0620, and the name is left unknown so that the
    /// body reports nothing about it.
    pub(super) fn select_arm_body(&mut self, parts: ArmParts) {
        if let Some(g) = parts.guard {
            self.guard_purity(g);
        }
        let Some(arm) = self.frames.last() else {
            return;
        };
        let errs_at = arm.errs_at;
        let Some((op, op_ty)) = parts
            .op
            .and_then(|op| arm.kids.iter().find(|(k, _)| *k == op).cloned())
        else {
            return;
        };
        let bound = match self.channel_op(op) {
            Some(Op::Recv) => match self.tab.resolve(&op_ty) {
                Ty::Named(Def::Prelude("Result"), args) => {
                    args.first().cloned().unwrap_or(Ty::Unknown)
                }
                _ => Ty::Unknown,
            },
            // `Result<(), Closed>`: the call's own result less `Cancelled`,
            // which the select reports for itself (rule 5, ruling #190).
            Some(Op::Send) => match self.tab.resolve(&op_ty) {
                Ty::Named(Def::Prelude("Result"), args) => {
                    let cancelled = Ty::prelude("Cancelled", Vec::new());
                    let errs: Vec<Ty> = args
                        .get(1)
                        .map(Ty::members)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|m| *m != cancelled)
                        .collect();
                    match (args.first(), errs.is_empty()) {
                        (Some(ok), false) => {
                            Ty::prelude("Result", vec![ok.clone(), Ty::union(errs)])
                        }
                        _ => Ty::Unknown,
                    }
                }
                _ => Ty::Unknown,
            },
            None => {
                let span = self.ast.span(op);
                // An unknown name or a bad call in the expression is its
                // own root cause. An unknown type is taken to be one: the
                // scope pass reports unknown names, and member lookup an
                // unknown member of a handle (E0199).
                let reported = self
                    .out
                    .get(errs_at..)
                    .unwrap_or_default()
                    .iter()
                    .any(|d| d.span.start >= span.start && d.span.end <= span.end);
                let unknown = matches!(self.tab.resolve(&op_ty), Ty::Unknown);
                if !reported && !unknown {
                    self.error(
                        "select-arm-invalid",
                        span,
                        "a `select` arm must be a direct call to `recv` on a `Receiver` or `send` \
                         on a `Sender`"
                            .into(),
                    );
                }
                Ty::Unknown
            }
        };
        if let Some(p) = parts.pattern {
            self.bind_pattern(p, bound);
        }
    }

    /// E0624 at the first name in guard `g` that is not pure (rule 4): one
    /// report per guard. A function literal in the guard is skipped: a
    /// capability or resource it uses is a capture, E0441's or E0421's
    /// (decision SEL-10).
    fn guard_purity(&mut self, g: u32) {
        let Some((n, t, what)) = self.first_impure_name(g, false) else {
            return;
        };
        let shown = self.shown_name(n);
        let tn = self.name_of(&t);
        self.error(
            "select-guard-not-pure",
            self.ast.span(n),
            format!(
                "this guard names `{shown}`, {what} (`{tn}`): a guard must be pure, so compute the condition into a `Bool` before the `select`"
            ),
        );
    }

    /// The first name under `root`, in source order, that is not pure
    /// (DOC-SPEC 8, decisions SEL-3 and CP-1), with its type and what it
    /// is. Function literals are skipped: what one uses is a capture.
    /// `result` counts only where the walk took it for the function's
    /// result (`clause_results`). With `outer_only`, a name bound under
    /// `root` itself (a match binding, a block `let`) is not judged: it
    /// holds only what `root` made (decision CP-6, contract clauses).
    pub(super) fn first_impure_name(
        &self,
        root: u32,
        outer_only: bool,
    ) -> Option<(u32, Ty, &'static str)> {
        let mut names: Vec<u32> = Vec::new();
        let mut inner: Vec<usize> = Vec::new();
        let mut in_lambda = 0usize;
        for ev in self.ast.tree().preorder_from(root) {
            if let (true, WalkEvent::Enter(n)) = (outer_only, &ev)
                && let Some(&id) = self.res.binds.get(n)
            {
                inner.push(id);
            }
            match ev {
                WalkEvent::Enter(n) if self.ast.kind(n) == Some(SyntaxKind::Lambda) => {
                    in_lambda += 1;
                }
                WalkEvent::Leave(n) if self.ast.kind(n) == Some(SyntaxKind::Lambda) => {
                    in_lambda = in_lambda.saturating_sub(1);
                }
                WalkEvent::Enter(n)
                    if in_lambda == 0 && self.ast.kind(n) == Some(SyntaxKind::NameExpr) =>
                {
                    names.push(n);
                }
                _ => {}
            }
        }
        names.into_iter().find_map(|n| {
            if self.res.locals.get(&n).is_some_and(|id| inner.contains(id)) {
                return None;
            }
            let t = if self.facts.clause_results.contains(&n) {
                self.tab.resolve(&self.clause_result()?)
            } else {
                self.name_type(n)?
            };
            let what = self.impure_name(&t)?;
            Some((n, t, what))
        })
    }

    /// How name expression `n` is written: its name, or `self`.
    pub(super) fn shown_name(&self, n: u32) -> String {
        self.ast
            .lower(n)
            .map_or_else(|| "self".to_string(), |k| self.ast.text(k).to_string())
    }

    /// The type of name expression `n` when it is a local or `self`,
    /// resolved as far as the walk has decided it.
    fn name_type(&self, n: u32) -> Option<Ty> {
        let t = if self.ast.has_keyword(n, Keyword::SelfValue) {
            self.scope.self_ty.clone()?
        } else {
            let id = self.res.locals.get(&n)?;
            self.bindings.get(id)?.clone()
        };
        Some(self.tab.resolve(&t))
    }

    /// What makes a value of type `t` impure to name, for DOC-SPEC 11's
    /// purity of a guard and DOC-SPEC 12's of a contract: a second-class
    /// value (a capability or a task) or a resource.
    pub(super) fn impure_name(&self, t: &Ty) -> Option<&'static str> {
        if second_class(t) {
            return Some(match t {
                Ty::Named(Def::Prelude("Task"), _) => "a task",
                _ => "a capability",
            });
        }
        (self.env.holds_linear(t) == Tri::Yes).then_some("a resource")
    }

    /// The channel operation expression `e` is, looking through
    /// parentheses (decision SEL-1). It is one only when its callee names
    /// the prelude handle's own method, which the std fact records.
    fn channel_op(&self, e: u32) -> Option<Op> {
        // Each step descends the tree, whose depth the parser bounds.
        let mut e = e;
        while self.ast.kind(e) == Some(SyntaxKind::ParenExpr) {
            e = self.ast.nodes(e).next()?;
        }
        if self.ast.kind(e) != Some(SyntaxKind::CallExpr) {
            return None;
        }
        let callee = self.ast.nodes(e).next()?;
        let fact = self.facts.std.get(&callee)?;
        if !fact.method {
            return None;
        }
        match (fact.owner, fact.name.as_str()) {
            ("Receiver", "recv") => Some(Op::Recv),
            ("Sender", "send") => Some(Op::Send),
            _ => None,
        }
    }

    /// The type of a `select`, `Result<T, Cancelled>` (rule 8), and the
    /// rules on its arms: E0623 with no channel arm, E0622 for a missing
    /// or unreachable `else` (rule 7). An arm with an E0620 still counts
    /// as an arm (decision SEL-2).
    pub(super) fn select_type(&mut self, f: &Frame, expect: &Expect) -> Ty {
        let n = f.node;
        let arms: Vec<u32> = self
            .ast
            .nodes(n)
            .filter(|&a| self.ast.kind(a) == Some(SyntaxKind::SelectArm))
            .collect();
        let else_arm = self
            .ast
            .nodes(n)
            .find(|&a| self.ast.kind(a) == Some(SyntaxKind::SelectElse));
        let at = self.keyword_span(n, Keyword::Select);
        if arms.is_empty() {
            self.error(
                "select-channel-arm-missing",
                at,
                "this `select` has no channel arm: it needs at least one `recv` or `send` to wait on"
                    .into(),
            );
        } else {
            let guarded = arms
                .iter()
                .all(|&a| arm_parts(&self.ast, a).guard.is_some());
            match (guarded, else_arm) {
                (true, None) => self.error(
                    "select-else-missing",
                    at,
                    "every arm of this `select` has a guard, so it needs an `else` arm for when \
                     every guard is false"
                        .into(),
                ),
                (false, Some(e)) => {
                    let span = self.keyword_span(e, Keyword::Else);
                    self.error(
                        "select-else-unreachable",
                        span,
                        "this `else` arm can never run: an arm without a guard is always on".into(),
                    );
                }
                _ => {}
            }
        }
        // Every body leaves: `T` is `Never`, so `select { … }?` can end a
        // block (decision SEL-6).
        // With no expected type, a held lambda body is a value too (design
        // 540).
        let first = match expect {
            Expect::None => self.site_join(n, SyntaxKind::SelectExpr, &f.kids, f.first.clone()),
            _ => f.first.clone(),
        };
        let leaves = !f.kids.is_empty() && first.is_none();
        let t = match self.select_arm_expect(expect.clone(), first.clone()) {
            _ if leaves => Ty::Never,
            Expect::Ty(t) => t,
            // An expected type that is not a `Result` (E0200 above).
            _ => first.unwrap_or(Ty::Unknown),
        };
        // Where no arm runs (`Err(Cancelled)`), `?` abandons what is held
        // (decision SEL-7); parentheses between them change nothing (SEL-1).
        let outer = self
            .frames
            .iter()
            .rev()
            .map(|p| p.kind)
            .find(|k| *k != Some(SyntaxKind::ParenExpr));
        if outer == Some(Some(SyntaxKind::TryExpr)) {
            self.lin.tried_selects.insert(n);
        }
        Ty::prelude("Result", vec![t, Ty::prelude("Cancelled", Vec::new())])
    }

    /// The span of node `n`'s keyword `k`, or the node's own.
    fn keyword_span(&self, n: u32, k: Keyword) -> Span {
        self.ast
            .tokens(n)
            .find(|&t| {
                self.ast
                    .token(t)
                    .is_some_and(|tok| tok.kind == TokenKind::Keyword(k))
            })
            .map_or_else(|| self.ast.span(n), |t| self.ast.token_span(t))
    }
}
