//! Attributes (DOC-SPEC 5 "Attributes"): `Attribute = "@" lower [ "("
//! AttrArg { "," AttrArg } [ "," ] ")" ]`, one per line above a
//! declaration. The parser reads an attribute wherever one is written, so
//! a misplaced one costs no parse error; `crate::attrs` judges each one
//! against its host afterwards.

use super::{Mode, Parser, comma_list, exprs};
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, TokenKind};

/// `{ ( DocLine | Attribute ) NL }` above a declaration: doc lines and
/// attributes may interleave, and the last attribute may share the
/// declaration's line (AT-14). With `docs` false the doc lines are left
/// alone (before `bench`, E0060). True when an attribute was read.
pub(super) fn lines(p: &mut Parser<'_>, docs: bool) -> bool {
    let mut any = false;
    loop {
        if docs {
            p.bump_docs();
        }
        if !p.at_p(Punct::At) {
            return any;
        }
        attribute(p);
        any = true;
        while p.at(TokenKind::Newline) {
            p.bump();
        }
    }
}

/// True when the declaration after the doc lines and attributes at the
/// cursor is a `bench`, whose doc lines document nothing (E0060). Reads raw
/// tokens without consuming them; an attribute's parenthesised arguments
/// are skipped by depth.
pub(super) fn bench_ahead(p: &Parser<'_>) -> bool {
    let mut i = p.cur.pos();
    let mut depth = 0usize;
    loop {
        match p.cur.raw_kind(i) {
            TokenKind::Eof => return false,
            TokenKind::Punct(Punct::LParen) => depth += 1,
            TokenKind::Punct(Punct::RParen) => depth = depth.saturating_sub(1),
            TokenKind::DocComment
            | TokenKind::Comment
            | TokenKind::Newline
            | TokenKind::Punct(Punct::At) => {}
            TokenKind::Lower | TokenKind::Upper if depth == 0 && after_at(p, i) => {}
            TokenKind::Keyword(Keyword::Bench) if depth == 0 => return true,
            _ if depth > 0 => {}
            _ => return false,
        }
        i += 1;
    }
}

/// True when raw token `i` directly follows an `@`: an attribute's name.
fn after_at(p: &Parser<'_>, i: usize) -> bool {
    i.checked_sub(1)
        .is_some_and(|j| p.cur.raw_kind(j) == TokenKind::Punct(Punct::At))
}

/// One `Attribute`. An upper-case name parses too, so `@Deprecated` is an
/// unknown attribute rather than a syntax error.
pub(super) fn attribute(p: &mut Parser<'_>) {
    let m = p.start();
    p.bump();
    if p.at(TokenKind::Lower) || p.at(TokenKind::Upper) {
        p.bump();
    } else {
        p.error("expected an attribute name after `@`");
        m.complete(p, SyntaxKind::Attribute);
        return;
    }
    if p.at_p(Punct::LParen) && open_at_end(p) {
        // `@x(` ending the file: the attribute declares nothing, whose
        // `syntax-attribute-forbidden` is the one report.
        p.bump();
    } else if p.at_p(Punct::LParen) {
        p.delimited(
            Punct::LParen,
            TokenKind::Punct(Punct::RParen),
            Mode::Insensitive,
            |p| {
                comma_list(p, arg);
            },
        );
    }
    m.complete(p, SyntaxKind::Attribute);
}

/// True when the `(` at the cursor is the file's last token but trivia.
fn open_at_end(p: &Parser<'_>) -> bool {
    let mut i = p.cur.pos() + 1;
    loop {
        match p.cur.raw_kind(i) {
            TokenKind::Eof => return true,
            TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment => i += 1,
            _ => return false,
        }
    }
}

/// `AttrArg = [ lower ":" ] Expr`.
fn arg(p: &mut Parser<'_>) {
    let m = p.start();
    if p.at(TokenKind::Lower) && p.nth_p(1, Punct::Colon) {
        p.bump();
        p.bump();
    }
    exprs::expr(p);
    m.complete(p, SyntaxKind::AttrArg);
}
