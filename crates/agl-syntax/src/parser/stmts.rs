//! Blocks and statements (spec section 2 `Block`, `Stmt`).
//!
//! The final expression of a block is an `ExprStmt` like any other (gap 10);
//! the checker decides whether it is the block's value.

use super::{LineEnd, Marker, Mode, Parser, RegionKind, exprs, line_seq, patterns, types};
use crate::diag::{Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, Token, TokenKind};
use crate::tree::{Child, Tree, WalkEvent};

/// The root of `parse_stmts`.
pub(crate) fn stmt_list(p: &mut Parser<'_>) {
    let m = p.start();
    stmt_seq(p);
    m.complete(p, SyntaxKind::StmtList);
}

/// `Block = "{" { Stmt NL } [ Expr ] "}"`.
/// Without its `{`, the block is reported and left empty, so the tokens
/// after it are not read as its statements.
pub(crate) fn block(p: &mut Parser<'_>) {
    let m = p.start();
    if p.expect_p(Punct::LBrace) {
        block_rest(p, m);
    } else {
        m.complete(p, SyntaxKind::Block);
    }
}

/// A block whose `{` the caller has bumped, inside the started node `m`.
pub(crate) fn block_rest(p: &mut Parser<'_>, m: Marker) {
    let opener = p.cur.pos().checked_sub(1);
    p.with_region(
        Mode::Sensitive,
        TokenKind::Punct(Punct::RBrace),
        opener,
        |p| {
            p.cur.mark_kind(RegionKind::Block);
            stmt_seq(p);
            p.expect_closer(TokenKind::Punct(Punct::RBrace));
        },
    );
    m.complete(p, SyntaxKind::Block);
}

/// Statements separated by significant newlines, up to the region's closer.
fn stmt_seq(p: &mut Parser<'_>) {
    line_seq(p, LineEnd::Line("the end of the statement"), stmt);
}

fn stmt(p: &mut Parser<'_>) {
    // No attribute sits on a statement: it is read, for `crate::attrs` to
    // report, and the statement after it parses as usual.
    if super::attrs::lines(p, false) && p.at_any_closer() {
        return;
    }
    match p.current() {
        TokenKind::Keyword(Keyword::Let) => let_stmt(p),
        TokenKind::Keyword(Keyword::Var) => var_stmt(p),
        TokenKind::Keyword(Keyword::For) => {
            let m = p.start();
            for_stmt(p, m);
        }
        TokenKind::Keyword(Keyword::While) => {
            let m = p.start();
            while_stmt(p, m);
        }
        TokenKind::Lower if at_label(p) => labelled_loop(p),
        TokenKind::Keyword(Keyword::Return | Keyword::Break | Keyword::Continue) => {
            exprs::jump(p);
        }
        TokenKind::Keyword(Keyword::Assert) => assert_stmt(p),
        TokenKind::Keyword(Keyword::Guard) => guard_stmt(p),
        TokenKind::Keyword(Keyword::Defer) => defer_stmt(p),
        _ => expr_stmt(p),
    }
}

/// `"defer" Expr` (section 10). Whether the expression is one call is
/// checked on the finished tree, by [`defer_not_call`].
fn defer_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    exprs::expr(p);
    m.complete(p, SyntaxKind::DeferStmt);
}

/// E0505 for each `defer` whose expression is not one call (section 10):
/// after parentheses, a `CallExpr`, or a `?` on one, whose callee does not
/// end in an `Upper` name (that is a constructor, not a call). Which
/// function it calls is the checker's. A `defer` that already has a
/// diagnostic in its span, or holds a lexer error token, gets none: that
/// is the root cause.
pub(crate) fn defer_not_call(tree: &Tree, tokens: &[Token], diags: &mut Vec<Diagnostic>) {
    // Diagnostic spans sorted by start, with the furthest end so far, so
    // each `defer` asks "does any diagnostic overlap me" in log time.
    let mut spans: Vec<(u32, u32)> = diags.iter().map(|d| (d.span.start, d.span.end)).collect();
    spans.sort_unstable();
    let mut reach = Vec::with_capacity(spans.len());
    let mut furthest = 0;
    for &(_, end) in &spans {
        furthest = furthest.max(end);
        reach.push(furthest);
    }
    // Strict overlap: a diagnostic that only touches the expression, such
    // as E0031 at a `;` after it, has another cause.
    let overlaps = |s: Span| {
        let before = spans.partition_point(|&(start, _)| start < s.end);
        before
            .checked_sub(1)
            .and_then(|i| reach.get(i))
            .is_some_and(|&end| end > s.start)
    };
    let mut found = Vec::new();
    for n in 0..tree.len() as u32 {
        if tree.kind(n) != Some(SyntaxKind::DeferStmt) {
            continue;
        }
        let Some(e) = first_node(tree, n) else {
            continue;
        };
        let Some(span) = tree.node(e).map(|d| d.span) else {
            continue;
        };
        if overlaps(span) || has_error(tree, tokens, e) || is_one_call(tree, tokens, e) {
            continue;
        }
        found.push(Diagnostic::error(
            "resource-defer-target-invalid",
            span,
            "`defer` takes one call, such as `defer out.finish()?`: the call that finishes \
             a resource, run when the block exits normally",
        ));
    }
    diags.extend(found);
}

fn first_node(tree: &Tree, n: u32) -> Option<u32> {
    tree.children(n).iter().find_map(|c| match c {
        Child::Node(c) => Some(*c),
        Child::Token(_) => None,
    })
}

fn unparen(tree: &Tree, mut n: u32) -> Option<u32> {
    while tree.kind(n) == Some(SyntaxKind::ParenExpr) {
        n = first_node(tree, n)?;
    }
    Some(n)
}

/// One call (RS-3): `f(…)` or `f(…)?`, parentheses aside, whose callee
/// does not end in an `Upper` name and holds no other call, `?` or
/// function literal, and whose arguments hold no `?` outside a function
/// literal's body. So the call is the
/// last thing the statement does, and nothing before it can fail.
fn is_one_call(tree: &Tree, tokens: &[Token], e: u32) -> bool {
    let Some(mut e) = unparen(tree, e) else {
        return false;
    };
    if tree.kind(e) == Some(SyntaxKind::TryExpr) {
        match first_node(tree, e).and_then(|o| unparen(tree, o)) {
            Some(o) => e = o,
            None => return false,
        }
    }
    if tree.kind(e) != Some(SyntaxKind::CallExpr) {
        return false;
    }
    let Some(callee) = first_node(tree, e) else {
        return false;
    };
    let last = tree
        .preorder_from(callee)
        .filter_map(|w| match w {
            WalkEvent::Token(t) => tokens.get(t as usize).map(|t| t.kind),
            _ => None,
        })
        .filter(|k| {
            !matches!(
                k,
                TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
            )
        })
        .last();
    if matches!(last, Some(TokenKind::Upper) | None) {
        return false;
    }
    let holds = |n: u32, kinds: &[SyntaxKind]| {
        tree.preorder_from(n).any(|w| match w {
            WalkEvent::Enter(c) => tree.kind(c).is_some_and(|k| kinds.contains(&k)),
            _ => false,
        })
    };
    let args = tree.children(e).iter().find_map(|c| match c {
        Child::Node(a) if tree.kind(*a) == Some(SyntaxKind::ArgList) => Some(*a),
        _ => None,
    });
    !holds(
        callee,
        &[
            SyntaxKind::CallExpr,
            SyntaxKind::TryExpr,
            SyntaxKind::Lambda,
        ],
    ) && !args.is_some_and(|a| try_outside_lambda(tree, a))
}

/// Whether a `?` in `n` runs before the call: one inside a function
/// literal's body runs only when the literal is called.
fn try_outside_lambda(tree: &Tree, n: u32) -> bool {
    let mut lambdas = 0u32;
    tree.preorder_from(n).any(|w| match w {
        WalkEvent::Enter(c) => match tree.kind(c) {
            Some(SyntaxKind::Lambda) => {
                lambdas += 1;
                false
            }
            Some(SyntaxKind::TryExpr) => lambdas == 0,
            _ => false,
        },
        WalkEvent::Leave(c) => {
            if tree.kind(c) == Some(SyntaxKind::Lambda) {
                lambdas = lambdas.saturating_sub(1);
            }
            false
        }
        WalkEvent::Token(_) => false,
    })
}

fn has_error(tree: &Tree, tokens: &[Token], e: u32) -> bool {
    tree.preorder_from(e).any(|w| match w {
        WalkEvent::Enter(n) => matches!(
            tree.kind(n),
            Some(SyntaxKind::Error | SyntaxKind::ErrorExpr)
        ),
        WalkEvent::Token(t) => tokens
            .get(t as usize)
            .is_some_and(|t| t.kind == TokenKind::Error),
        WalkEvent::Leave(_) => false,
    })
}

/// `"guard" "let" Pattern "=" Expr "else" [ lower | "_" ] Block` (section
/// 7). The parser checks what it can see: the pattern's head is `Some(p)`
/// or `Ok(p)` (E0111), and the `else` names the error exactly when the head
/// is `Ok` (P-25). Whether `p` itself can fail needs the checker.
fn guard_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    if !p.at_kw(Keyword::Let) {
        // Swift's `guard condition else { … }`.
        p.error("expected `let` (`guard let Some(x) = e else { … }`; test a condition with `if`)");
    }
    p.expect_kw(Keyword::Let);
    let start = p.cur.current_index();
    let head = match patterns::pattern(p) {
        Some(_) => {
            let end = p.last_tok.unwrap_or(start).max(start);
            let head = guard_head(p, start, end);
            if head.is_none() {
                p.report(Diagnostic::error(
                    "match-guard-pattern-invalid",
                    p.span_between(start, end),
                    "`guard let` binds `Some(p)` or `Ok(p)`; a value with other cases uses \
                     `match`",
                ));
            }
            head
        }
        None => None,
    };
    p.expect_p(Punct::Eq);
    exprs::expr(p);
    let e = p.start();
    let else_at = p.cur.current_index();
    p.expect_kw(Keyword::Else);
    let name = match p.current() {
        TokenKind::Lower => Some(SyntaxKind::BindPat),
        TokenKind::Wildcard => Some(SyntaxKind::WildcardPat),
        _ => None,
    };
    let name_at = p.cur.current_index();
    if let Some(kind) = name {
        let n = p.start();
        p.bump();
        n.complete(p, kind);
    }
    e.complete(p, SyntaxKind::GuardElse);
    match (head, name.is_some()) {
        // No fix: discarding the error is a decision the writer makes.
        (Some(GuardHead::Ok), false) => {
            p.report(Diagnostic::error(
                "syntax-guard-error-missing",
                p.span_at(else_at),
                "a `guard let Ok(…)` names the error after `else`: `else problem { … }`, or \
                 `else _ { … }` to discard it",
            ));
        }
        (Some(GuardHead::Some), true) => {
            let from = p.span_at(else_at).end as usize;
            let to = p.span_at(name_at).end as usize;
            let d = Diagnostic::error(
                "syntax-guard-error-forbidden",
                p.span_at(name_at),
                "a `guard let Some(…)` has no error to name; write `else { … }`",
            )
            // Review: the block may use the name, which removing it breaks.
            .with_fix(
                "remove the name",
                Applicability::Review,
                vec![Edit {
                    span: Span::new(from, to),
                    replace: String::new(),
                }],
            );
            p.report(d);
        }
        _ => {}
    }
    block(p);
    m.complete(p, SyntaxKind::GuardStmt);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GuardHead {
    Some,
    Ok,
}

/// The head of a guard pattern at raw tokens `start..=end`, when it is
/// `Some(…)` or `Ok(…)`: an unqualified constructor with a sub-pattern. The
/// sub-pattern's shape is the checker's, as for any constructor (P-9).
fn guard_head(p: &Parser<'_>, start: usize, end: usize) -> Option<GuardHead> {
    let sig: Vec<usize> = (start..=end)
        .filter(|&i| {
            !matches!(
                p.cur.raw_kind(i),
                TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
            )
        })
        .collect();
    let (&first, rest) = sig.split_first()?;
    let head = match (p.cur.raw_kind(first), p.text_at(first)) {
        (TokenKind::Upper, "Some") => GuardHead::Some,
        (TokenKind::Upper, "Ok") => GuardHead::Ok,
        _ => return None,
    };
    let (&close, inner) = rest.split_last()?;
    let (&open, inner) = inner.split_first()?;
    if p.cur.raw_kind(open) != TokenKind::Punct(Punct::LParen)
        || p.cur.raw_kind(close) != TokenKind::Punct(Punct::RParen)
        || inner.is_empty()
    {
        return None;
    }
    Some(head)
}

/// `Expr`, or `Place "=" Expr` when `=` follows.
fn expr_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    let start = p.cur.current_index();
    if exprs::expr(p).is_none() {
        m.abandon(p);
        return;
    }
    if p.at_p(Punct::Eq) {
        let end = p.last_tok.unwrap_or(start);
        if !is_place(p, start, end) {
            let d = Diagnostic::error(
                "syntax-assignment-target-invalid",
                p.span_between(start, end),
                "only a variable or a field of one can be assigned to (`x = …`, `x.f = …`)",
            );
            p.report(d);
        }
        p.bump();
        exprs::expr(p);
        m.complete(p, SyntaxKind::AssignStmt);
    } else {
        m.complete(p, SyntaxKind::ExprStmt);
    }
}

/// Whether raw tokens `start..=end` spell a Place, `(lower | self)
/// { "." lower }` (gap 5). Comments and newlines between them are skipped.
fn is_place(p: &Parser<'_>, start: usize, end: usize) -> bool {
    let mut want_name = true;
    for i in start..=end {
        let k = p.cur.raw_kind(i);
        match k {
            TokenKind::Comment | TokenKind::DocComment | TokenKind::Newline => continue,
            // The lexer reported it.
            TokenKind::Error => return true,
            TokenKind::Lower | TokenKind::Keyword(Keyword::SelfValue) if want_name => {
                if k == TokenKind::Keyword(Keyword::SelfValue) && i != start {
                    return false;
                }
                want_name = false;
            }
            TokenKind::Punct(Punct::Dot) if !want_name => want_name = true,
            _ => return false,
        }
    }
    !want_name
}

fn let_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    patterns::pattern(p);
    if p.eat_p(Punct::Colon) {
        types::type_(p);
    }
    p.expect_p(Punct::Eq);
    exprs::expr(p);
    m.complete(p, SyntaxKind::LetStmt);
}

fn var_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    p.expect(TokenKind::Lower, "a variable name");
    if p.eat_p(Punct::Colon) {
        types::type_(p);
    }
    p.expect_p(Punct::Eq);
    exprs::expr(p);
    m.complete(p, SyntaxKind::VarStmt);
}

/// Whether the statement starts with a `Label`: `lower ":"`, then `for` or
/// `while`, all on one line.
fn at_label(p: &Parser<'_>) -> bool {
    let name = p.cur.current_index();
    let Some(colon) = p.cur.next_on_line(name) else {
        return false;
    };
    let Some(kw) = p.cur.next_on_line(colon) else {
        return false;
    };
    crate::loops::is_label(p.cur.raw_kind(name), p.cur.raw_kind(colon))
        && matches!(
            p.cur.raw_kind(kw),
            TokenKind::Keyword(Keyword::For | Keyword::While)
        )
}

/// `Label` then a loop. The label's two tokens open the loop's node.
fn labelled_loop(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    p.bump();
    if p.at_kw(Keyword::For) {
        for_stmt(p, m);
    } else {
        while_stmt(p, m);
    }
}

/// `"for" Pattern "in" Expr [ ( "..<" | "..=" ) Expr ] Block`, or `"for"
/// Block`, inside the started node `m`.
fn for_stmt(p: &mut Parser<'_>, m: Marker) {
    p.bump();
    if p.at_p(Punct::LBrace) {
        loop_body(p);
        m.complete(p, SyntaxKind::LoopStmt);
        return;
    }
    patterns::pattern(p);
    p.expect_kw(Keyword::In);
    let start = !at_range_op(p);
    if start {
        exprs::expr(p);
    } else {
        missing_bound(p, p.cur.current_index(), "before");
    }
    if at_range_op(p) {
        let op = p.cur.current_index();
        p.bump();
        if exprs::at_expr_start(p) {
            exprs::expr(p);
            if start {
                end_ambiguous(p, op);
            }
        } else {
            missing_bound(p, op, "after");
        }
    }
    loop_body(p);
    m.complete(p, SyntaxKind::ForStmt);
}

/// At `..`, `..<` or `..=`.
pub(crate) fn at_range_op(p: &Parser<'_>) -> bool {
    matches!(p.current(), TokenKind::Punct(op) if op.is_range_op())
}

/// `syntax-range-end-ambiguous` when the range operator at raw index `op`,
/// which has an upper bound, is a bare `..`. The safe fix writes `..<`;
/// everything downstream already reads a bare `..` as `..<` (D-47).
pub(crate) fn end_ambiguous(p: &mut Parser<'_>, op: usize) {
    if p.cur.raw_kind(op) != TokenKind::Punct(Punct::DotDot) {
        return;
    }
    let span = p.span_at(op);
    let d = Diagnostic::error(
        "syntax-range-end-ambiguous",
        span,
        "a range between two bounds says whether it includes its end: write `..<` to stop \
         before the end, or `..=` to include it",
    )
    .with_fix(
        "write `..<`",
        Applicability::Safe,
        vec![Edit {
            span,
            replace: "..<".to_string(),
        }],
    );
    p.report(d);
}

/// E0058 at the range operator at raw index `op`: a range in a `for`
/// header or a pattern has both bounds.
pub(crate) fn missing_bound(p: &mut Parser<'_>, op: usize, side: &str) {
    let d = Diagnostic::error(
        "syntax-range-bound-missing",
        p.span_at(op),
        format!(
            "this range needs a bound {side} `{}`: ranges in `for` headers and patterns have \
             both bounds",
            p.text_at(op)
        ),
    );
    p.report(d);
}

/// E0058 at the `..<` or `..=` at raw index `op` in a refinement: both name
/// an end, so they need an upper bound (R-5).
pub(crate) fn refinement_bound_missing(p: &mut Parser<'_>, op: usize) {
    let msg = format!(
        "this range needs an upper bound after `{}`: a range with no upper bound is written \
         `a..`, as in `Int in 0..`",
        p.text_at(op)
    );
    let d = Diagnostic::error("syntax-range-bound-missing", p.span_at(op), msg);
    p.report(d);
}

/// `"while" Expr Block` or `"while" "let" Pattern "=" Expr Block`, inside
/// the started node `m`.
fn while_stmt(p: &mut Parser<'_>, m: Marker) {
    let kw = p.cur.current_index();
    p.bump();
    if p.eat_kw(Keyword::Let) {
        patterns::pattern(p);
        p.expect_p(Punct::Eq);
        exprs::expr(p);
        loop_body(p);
        m.complete(p, SyntaxKind::WhileLetStmt);
    } else {
        let start = p.cur.current_index();
        exprs::expr(p);
        let end = p.last_tok.unwrap_or(start).max(start);
        paren_true(p, kw, start, end);
        loop_body(p);
        m.complete(p, SyntaxKind::WhileStmt);
    }
}

/// E0044 for `while (true)`, C's endless loop: the condition at raw tokens
/// `start..=end` is `true` inside parentheses. Bare `while true` parses, and
/// the checker reports it (`format-loop-condition-redundant`).
fn paren_true(p: &mut Parser<'_>, kw: usize, start: usize, end: usize) {
    if p.cur.raw_kind(start) != TokenKind::Punct(Punct::LParen) {
        return;
    }
    let sig: Vec<TokenKind> = (start..=end)
        .map(|i| p.cur.raw_kind(i))
        .filter(|k| {
            !matches!(
                k,
                TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
            )
        })
        .collect();
    let opens = sig
        .iter()
        .take_while(|k| **k == TokenKind::Punct(Punct::LParen))
        .count();
    let paren_true = opens > 0
        && sig.len() == 2 * opens + 1
        && sig.get(opens) == Some(&TokenKind::Keyword(Keyword::True))
        && sig
            .get(opens + 1..)
            .is_some_and(|rest| rest.iter().all(|k| *k == TokenKind::Punct(Punct::RParen)));
    if !paren_true {
        return;
    }
    let from = p.span_at(kw).start as usize;
    let to = p.span_at(end).end as usize;
    let d = Diagnostic::error(
        "foreign-endless-loop",
        p.span_between(kw, end),
        "the loop with no condition is `for { … }`, not `while (true)`",
    )
    .with_fix(
        "write `for`",
        Applicability::Safe,
        vec![Edit {
            span: Span::new(from, to),
            replace: "for".to_string(),
        }],
    );
    p.report(d);
}

/// A loop's body block, the only place a `break` or `continue` acts on
/// that loop: its header runs before the body is entered.
fn loop_body(p: &mut Parser<'_>) {
    p.loops += 1;
    block(p);
    p.loops -= 1;
}

/// `"assert" Expr "," StringLit` (IMP-5).
fn assert_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    exprs::expr(p);
    p.expect_p(Punct::Comma);
    exprs::expect_string(p);
    m.complete(p, SyntaxKind::AssertStmt);
}
