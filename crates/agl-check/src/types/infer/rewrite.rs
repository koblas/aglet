//! The rewrites of canonical form that change what the code says, beside
//! the conversions (`convert.rs`): `while true`, a body that is only
//! `return e`, and a negated std test (spec section 14, "Layout and
//! rewrites"; design note 635). Each is a `format` diagnostic with one safe
//! fix that `agl fix` applies, and only `agl check` judges them. A fix
//! never deletes a comment: none parses inside `while true`, and one after
//! `return` ends the statement (check/1511).

use super::Walk;
use agl_syntax::diag::Edit;
use agl_syntax::tree::Child;
use agl_syntax::{Diagnostic, Keyword, Punct, Span, SyntaxKind, TokenKind};

/// The std tests on `Option` and `Result` and the test that negates each.
const TESTS: &[(&str, &str)] = &[
    ("is_some", "is_none"),
    ("is_none", "is_some"),
    ("is_ok", "is_err"),
    ("is_err", "is_ok"),
];

impl Walk<'_, '_> {
    /// Judges node `n`, of kind `kind`, once it is typed.
    pub(super) fn judge_rewrite(&mut self, n: u32, kind: SyntaxKind) {
        if !self.env.format {
            return;
        }
        match kind {
            SyntaxKind::WhileStmt => self.loop_condition(n),
            SyntaxKind::ReturnStmt => self.lone_return(n),
            SyntaxKind::PrefixExpr => self.negated_test(n),
            _ => {}
        }
    }

    /// The `true` token of `while` loop `n` whose condition is that literal,
    /// unparenthesised.
    pub(super) fn bare_true(&self, n: u32) -> Option<u32> {
        let cond = self.ast.nodes(n).next()?;
        let lit = match self.ast.children(cond) {
            [Child::Token(t)] if self.ast.kind(cond) == Some(SyntaxKind::Literal) => *t,
            _ => return None,
        };
        self.token_is(lit, TokenKind::Keyword(Keyword::True))
            .then_some(lit)
    }

    /// `while true { … }`, the literal unparenthesised: `for { … }`. The
    /// span and the edit cover `while true`, so a label stays.
    fn loop_condition(&mut self, n: u32) {
        let Some(kw) = self
            .ast
            .tokens(n)
            .find(|&t| self.token_is(t, TokenKind::Keyword(Keyword::While)))
        else {
            return;
        };
        let Some(lit) = self.bare_true(n) else {
            return;
        };
        let span = Span::new(
            self.ast.token_span(kw).start as usize,
            self.ast.token_span(lit).end as usize,
        );
        let d = Diagnostic::error(
            "format-loop-condition-redundant",
            span,
            "a loop with no condition is written `for { … }`",
        );
        // A comment between `while` and `true` does not parse.
        let edits = vec![Edit {
            span,
            replace: "for".to_string(),
        }];
        self.push_rewrite(d, "write `for`".to_string(), Some(edits));
    }

    /// `return e` as the only statement of a function's or a closure's
    /// body: `{ e }`. A bare `return` or `return ()` is the formatter's.
    fn lone_return(&mut self, n: u32) {
        let Some(block) = self.frames.last().map(|f| f.node) else {
            return;
        };
        // `nth(1)` stops at the second statement, so a body of many
        // `return`s is not walked once for each.
        if self.ast.nodes(block).nth(1).is_some() {
            return;
        }
        let Some(owner) = self
            .frames
            .len()
            .checked_sub(2)
            .and_then(|i| self.frames.get(i))
            .map(|f| f.node)
        else {
            return;
        };
        let is_body = matches!(
            self.ast.kind(owner),
            Some(SyntaxKind::FnDecl | SyntaxKind::Lambda)
        ) && self
            .ast
            .nodes(owner)
            .filter(|&k| self.ast.kind(k) == Some(SyntaxKind::Block))
            .last()
            == Some(block);
        if !is_body {
            return;
        }
        let Some(kw) = self.ast.tokens(n).next() else {
            return;
        };
        let Some(value) = self.ast.nodes(n).next() else {
            return;
        };
        let mut inner = value;
        while self.ast.kind(inner) == Some(SyntaxKind::ParenExpr) {
            match self.ast.nodes(inner).next() {
                Some(k) => inner = k,
                None => return,
            }
        }
        if self.ast.kind(inner) == Some(SyntaxKind::UnitExpr) {
            return;
        }
        let kw_span = self.ast.token_span(kw);
        let gap = Span::new(kw_span.start as usize, self.ast.span(value).start as usize);
        let d = Diagnostic::error(
            "format-return-redundant",
            kw_span,
            "a body that is only `return e` is written `{ e }`",
        );
        let edit = self
            .flat_body(owner, block, kw_span, inner)
            .unwrap_or(Edit {
                span: gap,
                replace: String::new(),
            });
        self.push_rewrite(d, "remove `return`".to_string(), Some(vec![edit]));
    }

    /// The edit that writes `fn` body `block`, only `return` and the atom
    /// `inner` through parentheses, as `{ inner }` on one line: the layout
    /// the formatter gives an atom body (`agl_syntax::fmt::is_atom`), so
    /// the fix leaves the file canonical. `None` when the body would not
    /// print flat, or when anything but spaces and parentheses (a comment)
    /// stands around `inner`, which the edit would delete.
    fn flat_body(&self, owner: u32, block: u32, kw: Span, inner: u32) -> Option<Edit> {
        if self.ast.kind(owner) != Some(SyntaxKind::FnDecl)
            || !agl_syntax::fmt::is_atom(self.ast.kind(inner))
        {
            return None;
        }
        let (body, value) = (self.ast.span(block), self.ast.span(inner));
        let text = self.ast.src.get(value.start as usize..value.end as usize)?;
        let src = |from: u32, to: u32| self.ast.src.get(from as usize..to as usize);
        let bare = |from: u32, to: u32| {
            src(from, to).is_some_and(|t| t.chars().all(|c| c.is_whitespace() || "()".contains(c)))
        };
        let open = body.start.checked_add(1)?;
        let close = body.end.checked_sub(1)?;
        // A multi-line string keeps its lines where they are.
        let fits = src(body.start, open) == Some("{")
            && src(close, body.end) == Some("}")
            && !text.contains('\n')
            && bare(open, kw.start)
            && bare(kw.end, value.start)
            && bare(value.end, close);
        fits.then(|| Edit {
            span: Span::new(open as usize, close as usize),
            replace: format!(" {text} "),
        })
    }

    /// `!x.is_some()`, through parentheses, where the call is the std test
    /// of an `Option` or a `Result`: `x.is_none()`. The fix leaves the
    /// parentheses to the layout fix.
    fn negated_test(&mut self, n: u32) {
        let Some(bang) = self
            .ast
            .tokens(n)
            .find(|&t| self.token_is(t, TokenKind::Punct(Punct::Bang)))
        else {
            return;
        };
        let mut call = match self.ast.nodes(n).next() {
            Some(c) => c,
            None => return,
        };
        while self.ast.kind(call) == Some(SyntaxKind::ParenExpr) {
            match self.ast.nodes(call).next() {
                Some(k) => call = k,
                None => return,
            }
        }
        if self.ast.kind(call) != Some(SyntaxKind::CallExpr) {
            return;
        }
        let mut kids = self.ast.nodes(call);
        let (Some(callee), Some(args)) = (kids.next(), kids.next()) else {
            return;
        };
        if self.ast.nodes(args).next().is_some() {
            return;
        }
        let Some(fact) = self.facts.std.get(&callee) else {
            return;
        };
        if !fact.method || !matches!(fact.owner, "Option" | "Result") {
            return;
        }
        let Some(&(test, negated)) = TESTS.iter().find(|(t, _)| *t == fact.name) else {
            return;
        };
        let Some(name) = self.ast.tokens(callee).last() else {
            return;
        };
        let delete = |t: u32| Edit {
            span: self.ast.token_span(t),
            replace: String::new(),
        };
        // Under a second `!`, renaming would leave that one to report: both
        // go instead, and the diagnostic covers both. The two cancel, so
        // what is left reads `{test}()`; a third `!` above them is judged
        // on the next pass, over what this fix leaves.
        let (span, message, title, edits) = match self.outer_bang() {
            Some((outer, outer_bang)) => (
                self.ast.span(outer),
                format!("two `!` over `{test}()` cancel: it is written `{test}()`"),
                "remove both `!`".to_string(),
                vec![delete(outer_bang), delete(bang)],
            ),
            None => (
                Span::new(
                    self.ast.token_span(bang).start as usize,
                    self.ast.span(call).end as usize,
                ),
                format!("`!` over `{test}()` is written `{negated}()`"),
                format!("write `{negated}()`"),
                vec![
                    delete(bang),
                    Edit {
                        span: self.ast.token_span(name),
                        replace: negated.to_string(),
                    },
                ],
            ),
        };
        let d = Diagnostic::error("format-negated-test-redundant", span, message);
        self.push_rewrite(d, title, Some(edits));
    }

    /// The prefix expression that holds the one just left, through
    /// parentheses, and its `!`: `!(!x.is_some())`.
    fn outer_bang(&self) -> Option<(u32, u32)> {
        let outer = self
            .frames
            .iter()
            .rev()
            .find(|f| f.kind != Some(SyntaxKind::ParenExpr))?;
        if outer.kind != Some(SyntaxKind::PrefixExpr) {
            return None;
        }
        let bang = self
            .ast
            .tokens(outer.node)
            .find(|&t| self.token_is(t, TokenKind::Punct(Punct::Bang)))?;
        Some((outer.node, bang))
    }

    fn token_is(&self, t: u32, kind: TokenKind) -> bool {
        self.ast.token(t).is_some_and(|k| k.kind == kind)
    }
}
