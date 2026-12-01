//! Blocks and statements (spec section 2 `Block`, `Stmt`).
//!
//! The final expression of a block is an `ExprStmt` like any other (gap 10);
//! the checker decides whether it is the block's value.

use super::{LineEnd, Marker, Mode, Parser, comma_list, exprs, line_seq, patterns, types};
use crate::diag::{Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, TokenKind};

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
            p.cur.mark_block();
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
    match p.current() {
        TokenKind::Keyword(Keyword::Let) => let_stmt(p),
        TokenKind::Keyword(Keyword::Var) => var_stmt(p),
        TokenKind::Keyword(Keyword::For) => for_stmt(p),
        TokenKind::Keyword(Keyword::While) => while_stmt(p),
        TokenKind::Keyword(Keyword::Return | Keyword::Break | Keyword::Continue) => {
            exprs::jump(p);
        }
        TokenKind::Keyword(Keyword::Assert) => assert_stmt(p),
        TokenKind::Keyword(Keyword::Guard) => guard_stmt(p),
        TokenKind::Keyword(Keyword::Expect) => {
            outside_test(p);
            let m = p.start();
            p.bump();
            exprs::expr(p);
            m.complete(p, SyntaxKind::ExpectStmt);
        }
        TokenKind::Keyword(Keyword::Forall) => {
            outside_test(p);
            forall_stmt(p);
        }
        _ => expr_stmt(p),
    }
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
                    "E0111",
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
                "E0050",
                p.span_at(else_at),
                "a `guard let Ok(…)` names the error after `else`: `else problem { … }`, or \
                 `else _ { … }` to discard it",
            ));
        }
        (Some(GuardHead::Some), true) => {
            let from = p.span_at(else_at).end as usize;
            let to = p.span_at(name_at).end as usize;
            let d = Diagnostic::error(
                "E0050",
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

/// E0055 for an `expect` or `forall` at the current token outside the body
/// of a `test` or `law`.
fn outside_test(p: &mut Parser<'_>) {
    if p.in_test > 0 {
        return;
    }
    let i = p.cur.current_index();
    let word = p.text_at(i);
    let d = Diagnostic::error(
        "E0055",
        p.span_at(i),
        format!("`{word}` is allowed only in the body of a `test` or a `law`"),
    );
    p.report(d);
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
                "E0057",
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

/// `"for" Pattern "in" Expr [ ( ".." | "..=" ) Expr ] Block`.
fn for_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    patterns::pattern(p);
    p.expect_kw(Keyword::In);
    if at_range_op(p) {
        missing_bound(p, p.cur.current_index(), "before");
    } else {
        exprs::expr(p);
    }
    if at_range_op(p) {
        let op = p.cur.current_index();
        p.bump();
        if exprs::at_expr_start(p) {
            exprs::expr(p);
        } else {
            missing_bound(p, op, "after");
        }
    }
    block(p);
    m.complete(p, SyntaxKind::ForStmt);
}

fn at_range_op(p: &Parser<'_>) -> bool {
    p.at_p(Punct::DotDot) || p.at_p(Punct::DotDotEq)
}

/// E0058 at the range operator at raw index `op`: a range in a `for`
/// header or a pattern has both bounds.
pub(crate) fn missing_bound(p: &mut Parser<'_>, op: usize, side: &str) {
    let d = Diagnostic::error(
        "E0058",
        p.span_at(op),
        format!(
            "this range needs a bound {side} `{}`: ranges in `for` headers and patterns have \
             both bounds",
            p.text_at(op)
        ),
    );
    p.report(d);
}

fn while_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    if p.eat_kw(Keyword::Let) {
        patterns::pattern(p);
        p.expect_p(Punct::Eq);
        exprs::expr(p);
        block(p);
        m.complete(p, SyntaxKind::WhileLetStmt);
    } else {
        exprs::expr(p);
        block(p);
        m.complete(p, SyntaxKind::WhileStmt);
    }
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

/// `"forall" "(" Binder { "," Binder } ")" Block`.
fn forall_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    p.delimited(
        Punct::LParen,
        TokenKind::Punct(Punct::RParen),
        Mode::Insensitive,
        |p| {
            let (n, _) = comma_list(p, |p| {
                let m = p.start();
                if !p.expect(TokenKind::Lower, "a name") {
                    m.abandon(p);
                    return;
                }
                p.expect_p(Punct::Colon);
                types::type_(p);
                m.complete(p, SyntaxKind::Binder);
            });
            p.empty_list(n, TokenKind::Punct(Punct::RParen), "a binder `name: Type`");
        },
    );
    // Its body counts as a test body: outside one, the `forall` is the
    // cause, reported once.
    p.in_test = p.in_test.saturating_add(1);
    block(p);
    p.in_test = p.in_test.saturating_sub(1);
    m.complete(p, SyntaxKind::ForallStmt);
}
