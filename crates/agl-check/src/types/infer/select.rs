//! `select` (spec section 11, "Select"): what each arm is, what its name
//! binds, and the type of the whole. E0620, E0622 and E0623.
//! Design note 042.
//!
//! An arm is `name = channel-expression [if guard] => body`. The channel
//! expression and the guard are typed first, then the arm is classified
//! as its body opens, so the name has its type before the body reads it.

use super::{Expect, Frame, Walk};
use crate::syntax::Ast;
use crate::types::ty::{Def, Ty};
use agl_syntax::{Keyword, Span, SyntaxKind, TokenKind};

/// The parts of a `SelectArm` or `SelectElse`, decoded in one place: the
/// binder, the channel expression, the guard and the body. An `else` has
/// only a body.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ArmParts {
    pub(super) pattern: Option<u32>,
    pub(super) op: Option<u32>,
    pub(super) guard: Option<u32>,
    pub(super) body: Option<u32>,
}

pub(super) fn arm_parts(ast: &Ast<'_>, arm: u32) -> ArmParts {
    let mut p = ArmParts::default();
    let is_else = ast.kind(arm) == Some(SyntaxKind::SelectElse);
    for k in ast.nodes(arm) {
        match ast.kind(k) {
            Some(SyntaxKind::BindPat | SyntaxKind::WildcardPat)
                if !is_else && p.pattern.is_none() && p.op.is_none() =>
            {
                p.pattern = Some(k);
            }
            Some(SyntaxKind::SelectGuard) => p.guard = Some(k),
            _ if !is_else && p.op.is_none() => p.op = Some(k),
            _ => p.body = Some(k),
        }
    }
    p
}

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
                // scope pass reports unknown names (an unknown member of a
                // std handle is not reported yet, #193).
                let reported = self
                    .out
                    .get(errs_at..)
                    .unwrap_or_default()
                    .iter()
                    .any(|d| d.span.start >= span.start && d.span.end <= span.end);
                let unknown = matches!(self.tab.resolve(&op_ty), Ty::Unknown);
                if !reported && !unknown {
                    self.error(
                        "E0620",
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
                "E0623",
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
                    "E0622",
                    at,
                    "every arm of this `select` has a guard, so it needs an `else` arm for when \
                     every guard is false"
                        .into(),
                ),
                (false, Some(e)) => {
                    let span = self.keyword_span(e, Keyword::Else);
                    self.error(
                        "E0622",
                        span,
                        "this `else` arm can never run: an arm without a guard is always on".into(),
                    );
                }
                _ => {}
            }
        }
        // Every body leaves: `T` is `Never`, so `select { … }?` can end a
        // block (decision SEL-6).
        let leaves = !f.kids.is_empty() && f.first.is_none();
        let t = match self.select_arm_expect(expect.clone(), f.first.clone()) {
            _ if leaves => Ty::Never,
            Expect::Ty(t) => t,
            // An expected type that is not a `Result` (E0200 above).
            _ => f.first.clone().unwrap_or(Ty::Unknown),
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
