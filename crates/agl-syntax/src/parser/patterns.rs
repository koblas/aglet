//! Patterns (spec section 2 `Pattern`; `Literal` per gap 9).
//!
//! Constructor sub-patterns are one generic list of `FieldPat`, `Pattern`
//! and `..`; slice 004 checks them against the constructor's arity. A bare
//! `lower` in that list is a `BindPat`.

use super::{Completed, Mode, Parser, comma_list, exprs, types};
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, TokenKind};

pub(crate) fn pattern(p: &mut Parser<'_>) -> Option<Completed> {
    match p.current() {
        TokenKind::Wildcard => Some(leaf(p, SyntaxKind::WildcardPat)),
        TokenKind::Punct(Punct::Minus) | TokenKind::Int => Some(int_pat(p)),
        TokenKind::TextStart => {
            let m = p.start();
            // phase B: an interpolation in a pattern is E0050.
            exprs::text_lit(p);
            Some(m.complete(p, SyntaxKind::LiteralPat))
        }
        TokenKind::Keyword(Keyword::True | Keyword::False) => Some(leaf(p, SyntaxKind::LiteralPat)),
        TokenKind::Punct(Punct::LParen) => Some(tuple_pat(p)),
        TokenKind::Upper => Some(ctor_pat(p)),
        TokenKind::Lower => {
            if p.nth_p(1, Punct::Dot) {
                Some(ctor_pat(p))
            } else if p.nth(1) == TokenKind::Keyword(Keyword::Is) {
                let m = p.start();
                p.bump();
                p.bump();
                types::type_(p);
                Some(m.complete(p, SyntaxKind::IsPat))
            } else {
                Some(leaf(p, SyntaxKind::BindPat))
            }
        }
        _ => {
            // phase B: Float, Duration and `()` patterns get their own message.
            p.error("expected a pattern");
            None
        }
    }
}

fn leaf(p: &mut Parser<'_>, kind: SyntaxKind) -> Completed {
    let m = p.start();
    p.bump();
    m.complete(p, kind)
}

/// `[ "-" ] IntLit`, or a range of two of them.
fn int_pat(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    if p.at_p(Punct::Minus) {
        p.bump_as(false);
    }
    p.expect(TokenKind::Int, "an Int literal");
    if p.at_p(Punct::DotDot) || p.at_p(Punct::DotDotEq) {
        p.bump();
        // phase B: a missing bound is E0058.
        if p.at_p(Punct::Minus) {
            p.bump_as(false);
        }
        p.expect(TokenKind::Int, "an Int literal");
        return m.complete(p, SyntaxKind::RangePat);
    }
    m.complete(p, SyntaxKind::LiteralPat)
}

/// `PatPath [ "(" SubPats ")" ]`.
fn ctor_pat(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    if p.at(TokenKind::Lower) {
        p.bump();
        p.bump();
    }
    p.expect(TokenKind::Upper, "a variant or type name");
    if p.at_p(Punct::LParen) {
        let s = p.start();
        p.delimited(
            Punct::LParen,
            TokenKind::Punct(Punct::RParen),
            Mode::Insensitive,
            |p| {
                comma_list(p, sub_pat);
            },
        );
        s.complete(p, SyntaxKind::SubPatList);
    }
    m.complete(p, SyntaxKind::CtorPat)
}

fn sub_pat(p: &mut Parser<'_>) {
    if p.at_p(Punct::DotDot) {
        // phase B: `..` before another sub-pattern is E0050.
        leaf(p, SyntaxKind::RestPat);
    } else if p.at(TokenKind::Lower) && p.nth_p(1, Punct::Colon) {
        let m = p.start();
        p.bump();
        p.bump();
        pattern(p);
        m.complete(p, SyntaxKind::FieldPat);
    } else {
        pattern(p);
    }
}

/// `"(" Pattern "," Pattern { "," Pattern } [ "," ] ")"`.
fn tuple_pat(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    p.delimited(
        Punct::LParen,
        TokenKind::Punct(Punct::RParen),
        Mode::Insensitive,
        |p| {
            comma_list(p, |p| {
                pattern(p);
            });
        },
    );
    // phase B: fewer than two elements is E0050.
    m.complete(p, SyntaxKind::TuplePat)
}
