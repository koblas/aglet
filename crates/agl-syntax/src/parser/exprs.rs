//! Expressions (spec section 2 `Expr` to `Primary`, `If`, `Match`,
//! `Lambda`, and text literals).
//!
//! Binary operators use one precedence-climbing loop, so a chain such as
//! `a + b + c` is built by `precede` without recursion. An `else if` chain
//! is built in a loop too.

use super::{Completed, Mode, Parser, comma_list, patterns, stmts, types};
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, TokenKind};

pub(crate) fn expr(p: &mut Parser<'_>) -> Option<Completed> {
    expr_bp(p, 1)
}

/// Binding power of a binary operator, lowest first (section 7).
fn binop(k: TokenKind) -> Option<u8> {
    let TokenKind::Punct(op) = k else { return None };
    Some(match op {
        Punct::OrOr => 1,
        Punct::AndAnd => 2,
        Punct::EqEq | Punct::NotEq | Punct::Lt | Punct::Le | Punct::Gt | Punct::Ge => 3,
        Punct::Plus | Punct::Minus => 4,
        Punct::Star | Punct::Slash | Punct::Percent => 5,
        _ => return None,
    })
}

fn expr_bp(p: &mut Parser<'_>, min: u8) -> Option<Completed> {
    let mut lhs = unary(p)?;
    while let Some(prec) = binop(p.current()) {
        if prec < min {
            break;
        }
        // phase B: E0052 when `prec` is a comparison and `lhs` is one too.
        let m = lhs.precede(p);
        p.bump();
        expr_bp(p, prec + 1);
        lhs = m.complete(p, SyntaxKind::BinExpr);
    }
    Some(lhs)
}

/// `Unary = [ "-" | "!" ] Postfix`. A prefix does not continue a line.
fn unary(p: &mut Parser<'_>) -> Option<Completed> {
    if p.at_p(Punct::Minus) || p.at_p(Punct::Bang) {
        let m = p.start();
        p.bump_as(false);
        // phase B: a second prefix (`- -x`, `!!x`) is E0050; lexer error
        // tokens in operand position act as prefixes.
        postfix(p);
        return Some(m.complete(p, SyntaxKind::PrefixExpr));
    }
    postfix(p)
}

fn postfix(p: &mut Parser<'_>) -> Option<Completed> {
    let mut lhs = primary(p)?;
    loop {
        match p.current() {
            TokenKind::Punct(Punct::Dot) => {
                let m = lhs.precede(p);
                p.bump();
                if p.at(TokenKind::Lower) || p.at(TokenKind::Upper) {
                    p.bump();
                } else {
                    p.error("expected a field or method name");
                }
                lhs = m.complete(p, SyntaxKind::FieldExpr);
            }
            TokenKind::Punct(Punct::LParen) => {
                let m = lhs.precede(p);
                args(p);
                lhs = m.complete(p, SyntaxKind::CallExpr);
            }
            TokenKind::Punct(Punct::Lt)
                if matches!(
                    lhs.kind(p),
                    Some(SyntaxKind::NameExpr | SyntaxKind::FieldExpr)
                ) && generic_call_ahead(p) =>
            {
                let m = lhs.precede(p);
                types::type_args(p);
                args(p);
                lhs = m.complete(p, SyntaxKind::CallExpr);
            }
            TokenKind::Punct(Punct::Question) => {
                let m = lhs.precede(p);
                p.bump();
                lhs = m.complete(p, SyntaxKind::TryExpr);
            }
            // phase B: `[` here is E0032; a lexer error token acts as a
            // postfix or binary operator.
            _ => break,
        }
    }
    Some(lhs)
}

/// IMP-2: the `<` at the cursor opens type arguments only when they parse
/// as types and the next token, under the current region's newline rule,
/// is `(`.
fn generic_call_ahead(p: &mut Parser<'_>) -> bool {
    let at = p.cur.current_index();
    match p.recog.type_args_end(p.tokens, at) {
        Ok(end) => p.cur.kind_from(end, false) == TokenKind::Punct(Punct::LParen),
        Err(too_deep) => too_deep,
    }
}

/// `Args = "(" [ Arg { "," Arg } [ "," ] ] ")"`.
fn args(p: &mut Parser<'_>) {
    let m = p.start();
    p.delimited(
        Punct::LParen,
        TokenKind::Punct(Punct::RParen),
        Mode::Insensitive,
        |p| {
            comma_list(p, |p| {
                let m = p.start();
                if p.at(TokenKind::Lower) && p.nth_p(1, Punct::Colon) {
                    p.bump();
                    p.bump();
                }
                if p.at_kw(Keyword::Mut) || p.at_kw(Keyword::Take) {
                    p.bump();
                }
                if expr(p).is_none() {
                    m.abandon(p);
                    return;
                }
                m.complete(p, SyntaxKind::Arg);
            });
        },
    );
    m.complete(p, SyntaxKind::ArgList);
}

/// Whether the current token can start an expression.
pub(crate) fn at_expr_start(p: &Parser<'_>) -> bool {
    match p.current() {
        TokenKind::Int
        | TokenKind::Float
        | TokenKind::Duration(_)
        | TokenKind::TextStart
        | TokenKind::Lower
        | TokenKind::Upper => true,
        TokenKind::Keyword(k) => matches!(
            k,
            Keyword::True
                | Keyword::False
                | Keyword::SelfValue
                | Keyword::Todo
                | Keyword::If
                | Keyword::Match
                | Keyword::Fn
        ),
        TokenKind::Punct(op) => matches!(
            op,
            Punct::LParen | Punct::LBracket | Punct::Minus | Punct::Bang
        ),
        _ => false,
    }
}

fn primary(p: &mut Parser<'_>) -> Option<Completed> {
    let leaf = |p: &mut Parser<'_>, kind| {
        let m = p.start();
        p.bump();
        Some(m.complete(p, kind))
    };
    match p.current() {
        TokenKind::Int | TokenKind::Float | TokenKind::Duration(_) => leaf(p, SyntaxKind::Literal),
        TokenKind::Keyword(Keyword::True | Keyword::False) => leaf(p, SyntaxKind::Literal),
        TokenKind::Lower | TokenKind::Upper | TokenKind::Keyword(Keyword::SelfValue) => {
            leaf(p, SyntaxKind::NameExpr)
        }
        TokenKind::Keyword(Keyword::Todo) => leaf(p, SyntaxKind::TodoExpr),
        TokenKind::TextStart => Some(text_lit(p)),
        TokenKind::Punct(Punct::LParen) => Some(paren(p)),
        TokenKind::Punct(Punct::LBracket) => Some(list(p)),
        TokenKind::Keyword(Keyword::If) => Some(if_expr(p)),
        TokenKind::Keyword(Keyword::Match) => Some(match_expr(p)),
        TokenKind::Keyword(Keyword::Fn) => Some(lambda(p)),
        _ => {
            // phase B: idioms (`new Foo(`, `|x|`, `await`, ...) and lexer
            // error tokens in operand position.
            p.error("expected an expression");
            None
        }
    }
}

/// A text literal and its interpolations.
pub(crate) fn text_lit(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    p.bump();
    loop {
        match p.current() {
            TokenKind::TextPart => p.bump(),
            TokenKind::InterpOpen => {
                let i = p.start();
                let opener = p.cur.current_index();
                p.bump();
                p.with_region(
                    Mode::Insensitive,
                    TokenKind::InterpClose,
                    Some(opener),
                    |p| {
                        expr(p);
                        p.expect_closer(TokenKind::InterpClose);
                    },
                );
                i.complete(p, SyntaxKind::Interp);
            }
            TokenKind::TextEnd => {
                p.bump();
                break;
            }
            // The lexer reported the unterminated literal.
            _ => break,
        }
    }
    m.complete(p, SyntaxKind::TextLit)
}

/// A text literal where the grammar requires one.
pub(crate) fn expect_text(p: &mut Parser<'_>) {
    if p.at(TokenKind::TextStart) {
        text_lit(p);
    } else {
        p.error("expected a text literal");
    }
}

/// `()`, `( Expr )` or a tuple.
fn paren(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    let (n, trailing) = p.delimited(
        Punct::LParen,
        TokenKind::Punct(Punct::RParen),
        Mode::Insensitive,
        |p| {
            comma_list(p, |p| {
                expr(p);
            })
        },
    );
    // phase B: `(x,)` is E0050.
    let kind = match (n, trailing) {
        (0, _) => SyntaxKind::UnitExpr,
        (1, false) => SyntaxKind::ParenExpr,
        _ => SyntaxKind::TupleExpr,
    };
    m.complete(p, kind)
}

fn list(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    p.delimited(
        Punct::LBracket,
        TokenKind::Punct(Punct::RBracket),
        Mode::Insensitive,
        |p| {
            comma_list(p, |p| {
                expr(p);
            });
        },
    );
    m.complete(p, SyntaxKind::ListExpr)
}

/// `If = "if" Expr Block [ "else" ( If | Block ) ]`, an `else if` chain
/// built in a loop.
fn if_expr(p: &mut Parser<'_>) -> Completed {
    let mut opens = Vec::new();
    loop {
        opens.push(p.start());
        p.bump();
        expr(p);
        stmts::block(p);
        if !p.eat_kw(Keyword::Else) {
            break;
        }
        if !p.at_kw(Keyword::If) {
            stmts::block(p);
            break;
        }
    }
    let mut last = None;
    while let Some(m) = opens.pop() {
        last = Some(m.complete(p, SyntaxKind::IfExpr));
    }
    // `opens` held at least one marker.
    last.unwrap_or(Completed(0))
}

/// `Match = "match" Expr "{" { Pattern "=>" ( Expr | Block | Jump ) "," } "}"`.
fn match_expr(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    p.bump();
    expr(p);
    p.delimited(
        Punct::LBrace,
        TokenKind::Punct(Punct::RBrace),
        Mode::Sensitive,
        |p| {
            loop {
                let k = p.current();
                if k == TokenKind::Eof || k == TokenKind::Punct(Punct::RBrace) {
                    break;
                }
                let before = p.cur.pos();
                arm(p);
                if p.cur.pos() == before {
                    super::recover::error_bump(p);
                }
            }
        },
    );
    m.complete(p, SyntaxKind::MatchExpr)
}

fn arm(p: &mut Parser<'_>) {
    let m = p.start();
    if patterns::pattern(p).is_none() {
        m.abandon(p);
        return;
    }
    p.expect_p(Punct::FatArrow);
    if p.at_p(Punct::LBrace) {
        stmts::block(p);
    } else if !jump(p) {
        expr(p);
    }
    // phase B: a significant newline instead of `,` is E0053, with a safe fix.
    p.expect_p(Punct::Comma);
    m.complete(p, SyntaxKind::MatchArm);
}

/// `Jump = "return" [ Expr ] | "break" | "continue"`. False when the
/// current token starts none.
pub(crate) fn jump(p: &mut Parser<'_>) -> bool {
    let kind = match p.current() {
        TokenKind::Keyword(Keyword::Return) => SyntaxKind::ReturnStmt,
        TokenKind::Keyword(Keyword::Break) => SyntaxKind::BreakStmt,
        TokenKind::Keyword(Keyword::Continue) => SyntaxKind::ContinueStmt,
        _ => return false,
    };
    let m = p.start();
    p.bump();
    if kind == SyntaxKind::ReturnStmt && at_expr_start(p) {
        expr(p);
    }
    m.complete(p, kind);
    true
}

/// `Lambda = "fn" "(" [ LamParam { "," LamParam } ] ")" [ "->" Type ] Block`.
/// The header, from `fn` to the body's `{`, is an Insensitive region.
fn lambda(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    let opener = p.cur.current_index();
    let body = p.with_region(
        Mode::Insensitive,
        TokenKind::Punct(Punct::LBrace),
        Some(opener),
        |p| {
            p.bump();
            let params = p.start();
            p.delimited(
                Punct::LParen,
                TokenKind::Punct(Punct::RParen),
                Mode::Insensitive,
                |p| {
                    comma_list(p, lam_param);
                },
            );
            params.complete(p, SyntaxKind::LamParamList);
            if p.eat_p(Punct::Arrow) {
                types::type_(p);
            }
            let b = p.start();
            p.expect_p(Punct::LBrace);
            b
        },
    );
    stmts::block_rest(p, body);
    m.complete(p, SyntaxKind::Lambda)
}

/// `LamParam = [ Mode ] lower [ ":" Type ] | "(" Pattern "," Pattern { "," Pattern } ")"`.
fn lam_param(p: &mut Parser<'_>) {
    let m = p.start();
    if p.at_p(Punct::LParen) {
        patterns::pattern(p);
    } else {
        if p.at_kw(Keyword::Mut) || p.at_kw(Keyword::Take) {
            p.bump();
        }
        if !p.expect(TokenKind::Lower, "a parameter name") {
            m.abandon(p);
            return;
        }
        if p.eat_p(Punct::Colon) {
            types::type_(p);
        }
    }
    m.complete(p, SyntaxKind::LamParam);
}
