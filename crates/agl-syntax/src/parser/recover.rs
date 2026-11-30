//! Error recovery.
//!
//! Phase A keeps it minimal: one E0050, then a skip to the end of the line
//! or the region's closer. Phase B adds the note's recovery sets, unwinding
//! to enclosing regions, E0051 for unclosed brackets, and lexer error tokens
//! filling a slot.

use super::Parser;
use crate::syntax_kind::SyntaxKind;
use crate::token::TokenKind;

/// Moves one token into an `Error` node, so a list loop always progresses.
pub(crate) fn error_bump(p: &mut Parser<'_>) {
    p.error("unexpected token");
    let m = p.start();
    p.bump();
    m.complete(p, SyntaxKind::Error);
}

/// Ends a statement or item: a significant newline is consumed, and the
/// closer or the end of input is left for the caller. Anything else is
/// E0050, and the rest of the line goes into an `Error` node.
pub(crate) fn end_of_line(p: &mut Parser<'_>, what: &str) {
    match p.current() {
        TokenKind::Newline => p.bump(),
        k if k == TokenKind::Eof || k == p.closer() => {}
        _ => {
            // phase B: E0031 for `;`, and the recovery sets.
            p.error(&format!("expected {what}"));
            skip_line(p);
        }
    }
}

/// Moves tokens into an `Error` node up to a significant newline, the
/// region's closer or the end of input.
pub(crate) fn skip_line(p: &mut Parser<'_>) {
    let m = p.start();
    while !p.at_line_end() {
        let before = p.cur.pos();
        p.bump();
        if p.cur.pos() == before {
            break;
        }
    }
    m.complete(p, SyntaxKind::Error);
}
