//! Blocks and statements (spec section 2 `Block`, `Stmt`).
//!
//! The final expression of a block is an `ExprStmt` like any other (gap 10);
//! the checker decides whether it is the block's value.

use super::{Marker, Mode, Parser, comma_list, exprs, patterns, recover, types};
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, TokenKind};

/// The root of `parse_stmts`.
pub(crate) fn stmt_list(p: &mut Parser<'_>) {
    let m = p.start();
    stmt_seq(p);
    m.complete(p, SyntaxKind::StmtList);
}

/// `Block = "{" { Stmt NL } [ Expr ] "}"`.
pub(crate) fn block(p: &mut Parser<'_>) {
    let m = p.start();
    p.expect_p(Punct::LBrace);
    block_rest(p, m);
}

/// A block whose `{` the caller has bumped, inside the started node `m`.
pub(crate) fn block_rest(p: &mut Parser<'_>, m: Marker) {
    let opener = p.cur.pos().checked_sub(1);
    p.with_region(
        Mode::Sensitive,
        TokenKind::Punct(Punct::RBrace),
        opener,
        |p| {
            stmt_seq(p);
            p.expect_closer(TokenKind::Punct(Punct::RBrace));
        },
    );
    m.complete(p, SyntaxKind::Block);
}

/// Statements separated by significant newlines, up to the region's closer.
fn stmt_seq(p: &mut Parser<'_>) {
    loop {
        let k = p.current();
        if k == TokenKind::Eof || k == p.closer() {
            break;
        }
        if k == TokenKind::Newline {
            p.bump();
            continue;
        }
        p.release();
        let before = p.cur.pos();
        stmt(p);
        if p.cur.pos() == before {
            recover::error_bump(p);
            continue;
        }
        recover::end_of_line(p, "the end of the statement");
    }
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
        // phase B: E0055 for `expect` and `forall` outside `test` and `law`.
        TokenKind::Keyword(Keyword::Expect) => {
            let m = p.start();
            p.bump();
            exprs::expr(p);
            m.complete(p, SyntaxKind::ExpectStmt);
        }
        TokenKind::Keyword(Keyword::Forall) => forall_stmt(p),
        _ => expr_stmt(p),
    }
}

/// `Expr`, or `Place "=" Expr` when `=` follows.
fn expr_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    if exprs::expr(p).is_none() {
        m.abandon(p);
        return;
    }
    if p.eat_p(Punct::Eq) {
        // phase B: E0057 when the target is not a Place (gap 5).
        exprs::expr(p);
        m.complete(p, SyntaxKind::AssignStmt);
    } else {
        m.complete(p, SyntaxKind::ExprStmt);
    }
}

fn let_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    // phase B: `let mut` is E0024.
    patterns::pattern(p);
    if p.eat_p(Punct::Colon) {
        types::type_(p);
    }
    p.expect_p(Punct::Eq);
    // phase B: a range here is E0050 ("ranges are not values").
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
    // phase B: `for (` whose tuple pattern fails is E0023.
    patterns::pattern(p);
    p.expect_kw(Keyword::In);
    exprs::expr(p);
    if p.at_p(Punct::DotDot) || p.at_p(Punct::DotDotEq) {
        p.bump();
        // phase B: a missing bound here is E0058.
        exprs::expr(p);
    }
    block(p);
    m.complete(p, SyntaxKind::ForStmt);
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

/// `"assert" Expr "," TextLit` (IMP-5).
fn assert_stmt(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    exprs::expr(p);
    p.expect_p(Punct::Comma);
    exprs::expect_text(p);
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
            comma_list(p, |p| {
                let m = p.start();
                if !p.expect(TokenKind::Lower, "a name") {
                    m.abandon(p);
                    return;
                }
                p.expect_p(Punct::Colon);
                types::type_(p);
                m.complete(p, SyntaxKind::Binder);
            });
        },
    );
    block(p);
    m.complete(p, SyntaxKind::ForallStmt);
}
