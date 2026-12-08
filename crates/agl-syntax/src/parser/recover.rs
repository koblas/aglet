//! Error recovery (note 002, "Recovery").
//!
//! After a diagnostic, tokens go into an `Error` node up to a point where
//! parsing can resume: a significant newline, the closer of any open region
//! (recovery unwinds to the region that owns it), a keyword line in an
//! Insensitive region, an item keyword at column 1 in a block, or the end
//! of input. Brackets opened inside the
//! skipped text are matched, so `try { … }` is skipped whole. Skipping
//! never ends the holding back of diagnostics.

use super::Parser;
use crate::diag::{Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Punct, TokenKind};

/// The closer that matches an opening bracket.
pub(crate) fn matching(k: TokenKind) -> Option<TokenKind> {
    match k {
        TokenKind::Punct(Punct::LParen) => Some(TokenKind::Punct(Punct::RParen)),
        TokenKind::Punct(Punct::LBracket) => Some(TokenKind::Punct(Punct::RBracket)),
        TokenKind::Punct(Punct::LBrace) => Some(TokenKind::Punct(Punct::RBrace)),
        TokenKind::InterpOpen => Some(TokenKind::InterpClose),
        _ => None,
    }
}

/// Bumps the current token for a skip, keeping `nest` (the closers of the
/// brackets the skip opened, with the raw index of each opener) up to date.
fn skip_one(p: &mut Parser<'_>, nest: &mut Vec<(TokenKind, usize)>) {
    let k = p.current();
    if top(nest) == Some(k) {
        nest.pop();
    } else if let Some(c) = matching(k) {
        nest.push((c, p.cur.current_index()));
    }
    // Doc comments in skipped text belong to it, not to E0060.
    p.bump_docs();
    p.bump_quiet(super::continues(k));
}

/// At a `}` the indentation pass paired with a `{` the skip opened: the
/// `}` closes that `{`, and the brackets opened since are unclosed there
/// (note 347). True when it consumed the `}`; the skip's stop rules then
/// apply as before, so a `)` after it goes to whoever opened the `(`.
fn close_repaired(p: &mut Parser<'_>, nest: &mut Vec<(TokenKind, usize)>, start: usize) -> bool {
    let Some(o) = p.repaired_partner(p.cur.current_index()) else {
        return false;
    };
    let Some(pos) = nest.iter().rposition(|&(_, n)| n == o) else {
        return false;
    };
    let above = nest.split_off(pos + 1);
    p.report_swallowed(&above, start);
    skip_one(p, nest);
    true
}

/// The closer of the innermost bracket a skip opened.
fn top(nest: &[(TokenKind, usize)]) -> Option<TokenKind> {
    nest.last().map(|&(c, _)| c)
}

/// Whether a skip at statement or item level stops before the current
/// token.
fn line_stop(p: &Parser<'_>, nest: &[(TokenKind, usize)]) -> bool {
    let k = p.current();
    // A `}` the indentation pass gave to an enclosing `{` is that body's,
    // whatever the skip opened (note 067).
    if k == TokenKind::Eof || p.repaired_partner(p.cur.current_index()).is_some() {
        return true;
    }
    if top(nest) == Some(k) {
        return false;
    }
    if p.at_any_closer() {
        return true;
    }
    nest.is_empty() && (k == TokenKind::Newline || p.at_region_break())
}

/// Moves tokens into an `Error` node up to the end of the line (see the
/// module doc). The first token always moves unless it is a newline or a
/// closer, so a list loop that calls this always makes progress.
pub(crate) fn skip_line(p: &mut Parser<'_>) {
    skip(p, false);
}

/// [`skip_line`] for a match arm: it also stops after a `,` outside the
/// brackets it skips, which ends the arm.
pub(crate) fn skip_arm(p: &mut Parser<'_>) {
    skip(p, true);
}

fn skip(p: &mut Parser<'_>, arm: bool) {
    let start = p.cur.current_index();
    let m = p.start();
    let mut nest = Vec::new();
    let mut first = true;
    loop {
        if close_repaired(p, &mut nest, start) {
            continue;
        }
        let k = p.current();
        let stop = if first {
            k == TokenKind::Newline || p.at_any_closer()
        } else {
            line_stop(p, &nest)
        };
        if stop {
            break;
        }
        let before = p.cur.pos();
        skip_one(p, &mut nest);
        if p.cur.pos() == before {
            break;
        }
        first = false;
        if arm && nest.is_empty() && k == TokenKind::Punct(Punct::Comma) {
            break;
        }
    }
    p.swallowed_unclosed(&nest, start);
    if first {
        m.abandon(p);
    } else {
        m.complete(p, SyntaxKind::Error);
    }
}

/// Inside a region whose closer is missing: moves tokens into an `Error`
/// node up to the closer, matching nested brackets. True when it stopped
/// at the closer, which the caller consumes; false when it stopped at the
/// end of input, an enclosing closer or a keyword line.
pub(crate) fn skip_to_closer(p: &mut Parser<'_>) -> bool {
    let close = p.closer();
    let start = p.cur.current_index();
    let m = p.start();
    let mut nest = Vec::new();
    let mut moved = false;
    let found = loop {
        let k = p.current();
        if k == TokenKind::Eof {
            break false;
        }
        // `nest` is empty until a token moved, so `moved` is already set.
        if close_repaired(p, &mut nest, start) {
            continue;
        }
        // A `}` the indentation pass gave to an enclosing `{` the skip did
        // not open ends the skip whatever is nested: the bodies opened
        // since are unclosed (note 067).
        if let Some(o) = p.repaired_partner(p.cur.current_index()) {
            break p.cur.region().and_then(|r| r.opener) == Some(o);
        }
        if nest.is_empty() {
            if k == close {
                break true;
            }
            if p.at_enclosing_closer() || p.at_region_break() {
                break false;
            }
        } else if top(&nest) != Some(k) && p.at_any_closer() && k != close {
            break false;
        }
        let before = p.cur.pos();
        skip_one(p, &mut nest);
        if p.cur.pos() == before {
            break false;
        }
        moved = true;
    };
    p.swallowed_unclosed(&nest, start);
    if moved {
        m.complete(p, SyntaxKind::Error);
    } else {
        m.abandon(p);
    }
    found
}

/// Reports `what` at the current token, then skips the line.
pub(crate) fn stray(p: &mut Parser<'_>, what: &str) {
    p.error(what);
    skip_line(p);
}

/// Ends a statement or item: a significant newline is consumed, and the
/// closer or the end of input is left for the caller. A `;` is E0031 and
/// ends the statement too. Anything else is E0050, and the rest of the line
/// goes into an `Error` node.
pub(crate) fn end_of_line(p: &mut Parser<'_>, what: &str) {
    if p.at_p(Punct::Semi) {
        semicolon(p);
    }
    match p.current() {
        TokenKind::Newline => p.bump(),
        _ if p.at_any_closer() => {}
        // A region that a keyword line ended consumed the newline, or
        // skipped it after a trailing `,` and then unwound (note 053).
        _ if p.newline_consumed() || p.cur.at_line_start(p.cur.current_index()) => {}
        _ if p.cur.is_stopped() => {}
        _ if p.semi_ended() => {}
        _ => stray(p, &format!("expected {what}")),
    }
}

impl Parser<'_> {
    /// Whether the last token consumed was a significant newline.
    fn newline_consumed(&self) -> bool {
        self.cur
            .pos()
            .checked_sub(1)
            .is_some_and(|j| self.cur.raw_kind(j) == TokenKind::Newline)
    }

    /// Whether the last token consumed was a `;` that ended a statement, so
    /// another may start on the same line.
    fn semi_ended(&self) -> bool {
        self.last_tok
            .is_some_and(|t| self.cur.raw_kind(t) == TokenKind::Punct(Punct::Semi))
    }
}

/// E0031 for a `;` that ends a statement. Every such `;` in the input adds
/// an edit to one diagnostic, whose safe fix removes them all (a `;`
/// followed by more code on its line becomes a line break).
fn semicolon(p: &mut Parser<'_>) {
    let i = p.cur.current_index();
    let span = p.span_at(i);
    let rest_of_line = p.cur.next_on_line(i).is_some_and(|j| {
        let k = p.cur.raw_kind(j);
        !p.cur.regions().iter().any(|r| r.closer == k)
    });
    let edit = Edit {
        span,
        replace: if rest_of_line { "\n" } else { "" }.to_string(),
    };
    match p.semi_diag.and_then(|d| p.diags.get_mut(d)) {
        Some(d) => {
            if let Some(f) = d.fixes.first_mut() {
                f.edits.push(edit);
            }
        }
        None if !p.holding && !p.cur.is_stopped() => {
            p.semi_diag = Some(p.diags.len());
            let d = Diagnostic::error(
                "foreign-statement-semicolon",
                span,
                "a statement ends at the end of its line; there is no `;`",
            )
            .with_fix("remove the `;`", Applicability::Safe, vec![edit]);
            p.report(d);
        }
        None => {}
    }
    let m = p.start();
    p.bump_quiet(false);
    m.complete(p, SyntaxKind::Error);
}

/// E0060 for each run of `///` lines that no item consumed, with a safe fix
/// that turns each into `//`.
pub(crate) fn stray_docs(p: &mut Parser<'_>) {
    let n = p.cur.len();
    let mut i = 0;
    while i < n {
        if p.cur.raw_kind(i) != TokenKind::DocComment || p.docs_used.get(i) == Some(&true) {
            i += 1;
            continue;
        }
        let first = i;
        let mut last = i;
        let mut edits = Vec::new();
        let mut j = i;
        loop {
            match p.cur.raw_kind(j) {
                TokenKind::DocComment if p.docs_used.get(j) != Some(&true) => {
                    let s = p.span_at(j);
                    edits.push(Edit {
                        span: Span::new(s.start as usize, s.start as usize + 3),
                        replace: "//".to_string(),
                    });
                    last = j;
                }
                TokenKind::Newline => {}
                _ => break,
            }
            j += 1;
        }
        let span = p.span_between(first, last);
        let d = Diagnostic::error(
            "syntax-doc-comment-unused",
            span,
            "a doc comment documents the item or member that follows it, and none follows \
             here; a plain comment is `//`",
        )
        .with_fix("change `///` to `//`", Applicability::Safe, edits);
        p.diags.push(d);
        i = j.max(i + 1);
    }
}
