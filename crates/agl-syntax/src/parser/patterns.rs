//! Patterns (spec section 2 `Pattern`; `Literal` per gap 9).
//!
//! Constructor sub-patterns are one generic list of `FieldPat`, `Pattern`
//! and `..`; the checker matches them against the constructor's arity. A bare
//! `lower` in that list is a `BindPat`.

use super::{Completed, Mode, Parser, comma_list, exprs, stmts, types};
use crate::diag::Diagnostic;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, TokenKind};

pub(crate) fn pattern(p: &mut Parser<'_>) -> Option<Completed> {
    match p.current() {
        TokenKind::Wildcard => Some(leaf(p, SyntaxKind::WildcardPat)),
        TokenKind::Punct(Punct::Minus) | TokenKind::Int | TokenKind::Char => Some(range_pat(p)),
        TokenKind::StrStart(_) => {
            let m = p.start();
            exprs::plain_string(p, "a literal pattern");
            Some(m.complete(p, SyntaxKind::LiteralPat))
        }
        TokenKind::Punct(Punct::DotDot | Punct::DotDotLt | Punct::DotDotEq) => {
            let m = p.start();
            stmts::missing_bound(p, p.cur.current_index(), "before");
            p.bump();
            bound(p);
            Some(m.complete(p, SyntaxKind::RangePat))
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
        TokenKind::Float => {
            p.error(
                "expected a pattern (literal patterns are Int, Char, String and Bool; compare \
                 other numbers with a guard in the arm body)",
            );
            None
        }
        _ => {
            p.error("expected a pattern");
            None
        }
    }
}

/// Whether a token of this kind can start a pattern.
pub(crate) fn starts_pattern(k: TokenKind) -> bool {
    matches!(
        k,
        TokenKind::Wildcard
            | TokenKind::Int
            | TokenKind::Char
            | TokenKind::StrStart(_)
            | TokenKind::Upper
            | TokenKind::Lower
            | TokenKind::Keyword(Keyword::True | Keyword::False)
            | TokenKind::Punct(Punct::Minus | Punct::LParen)
    )
}

fn leaf(p: &mut Parser<'_>, kind: SyntaxKind) -> Completed {
    let m = p.start();
    p.bump();
    m.complete(p, kind)
}

/// `[ "-" ] IntLit | CharLit`, or a range of two of them (`..<` or `..=`).
/// The checker holds the two bounds to one type.
fn range_pat(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    bound(p);
    if stmts::at_range_op(p) {
        let op = p.cur.current_index();
        p.bump();
        if p.at_p(Punct::Minus) || p.at(TokenKind::Int) || p.at(TokenKind::Char) {
            bound(p);
            stmts::end_ambiguous(p, op);
        } else {
            stmts::missing_bound(p, op, "after");
        }
        return m.complete(p, SyntaxKind::RangePat);
    }
    m.complete(p, SyntaxKind::LiteralPat)
}

/// `[ "-" ] IntLit | CharLit`, a bound of a range pattern.
fn bound(p: &mut Parser<'_>) {
    if p.at(TokenKind::Char) {
        p.bump();
        return;
    }
    if p.at_p(Punct::Minus) {
        p.bump_as(false);
    }
    p.expect(TokenKind::Int, "an Int literal");
}

/// `PatPath [ "(" SubPats ")" ]`.
fn ctor_pat(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    if p.at(TokenKind::Lower) {
        types::qualifier(p, false);
    }
    p.expect(TokenKind::Upper, "a variant or type name");
    if p.at_p(Punct::LParen) {
        let s = p.start();
        p.delimited(
            Punct::LParen,
            TokenKind::Punct(Punct::RParen),
            Mode::Insensitive,
            |p| {
                let mut rest = None;
                let mut alone = None;
                let mut n = 0;
                let (count, _) = comma_list(p, |p| {
                    if let Some(r) = rest {
                        let d = Diagnostic::error(
                            "syntax-rest-pattern-misplaced",
                            p.span_at(r),
                            "`..` stands for the remaining fields, so it comes last",
                        );
                        p.report(d);
                        rest = None;
                    }
                    if p.at_p(Punct::DotDot) {
                        if n == 0 {
                            alone = Some(p.cur.current_index());
                        }
                        rest = Some(p.cur.current_index());
                    }
                    sub_pat(p);
                    n += 1;
                });
                // `Foo(..)`: SubPats has a FieldPat before `..`.
                if let Some(r) = alone.filter(|_| count == 1) {
                    let d = Diagnostic::error(
                        "syntax-rest-pattern-misplaced",
                        p.span_at(r),
                        "`..` stands for the remaining fields, so at least one field pattern \
                         comes before it",
                    );
                    p.report(d);
                }
                p.empty_list(count, TokenKind::Punct(Punct::RParen), "a sub-pattern");
            },
        );
        s.complete(p, SyntaxKind::SubPatList);
    }
    m.complete(p, SyntaxKind::CtorPat)
}

fn sub_pat(p: &mut Parser<'_>) {
    if p.at_p(Punct::DotDot) {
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
    let opener = p.cur.current_index();
    let (n, trailing) = p.delimited(
        Punct::LParen,
        TokenKind::Punct(Punct::RParen),
        Mode::Insensitive,
        |p| {
            comma_list(p, |p| {
                pattern(p);
            })
        },
    );
    match n {
        // `()` matches the unit value (section 4).
        0 => return m.complete(p, SyntaxKind::UnitPat),
        1 if trailing.is_some() => exprs::one_tuple(p, trailing),
        1 => {
            let end = p.last_tok.unwrap_or(opener);
            let d = Diagnostic::error(
                "syntax-tuple-element-missing",
                p.span_between(opener, end),
                "a tuple pattern has two or more elements; write the pattern without parentheses",
            );
            p.report(d);
        }
        _ => {}
    }
    m.complete(p, SyntaxKind::TuplePat)
}
