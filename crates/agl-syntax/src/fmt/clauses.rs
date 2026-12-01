//! Clause order (P-28, user ruling 2026-12-01: order for comprehension).
//! A function's clauses are printed in the order a reader needs them:
//! `deprecated use` (whether to call it at all), `requires` (what it needs),
//! `ensures` (what it promises), then `noalloc` (what it costs). Clauses of
//! one kind keep their written order.
//!
//! The reorder is a pass over the source before layout: it rewrites a
//! function's clause region as the sorted clauses, one per line, and the
//! result is parsed again and formatted. Layout and
//! the self-check then see a source already in order, so neither needs to
//! know clauses can move. Comments move with their clause: own-line
//! comments directly above it, and a trailing comment on its last line.

use crate::Parsed;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, TokenKind};
use crate::tree::Child;

/// The source with every function's clauses in canonical order, or `None`
/// when they already are.
pub(super) fn reorder(src: &str, parsed: &Parsed) -> Option<String> {
    let tree = &parsed.tree;
    let len = u32::try_from(tree.len()).unwrap_or(u32::MAX);
    // (start, end, replacement), in source order.
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for n in 0..len {
        if tree.kind(n) != Some(SyntaxKind::FnDecl) {
            continue;
        }
        let clauses: Vec<(u8, usize, usize)> = tree
            .children(n)
            .iter()
            .filter_map(|c| match c {
                Child::Node(m) if tree.kind(*m) == Some(SyntaxKind::Clause) => {
                    let span = tree.node(*m)?.span;
                    let key = rank(parsed, span.start as usize)?;
                    let (start, end) = with_comments(parsed, span.start, span.end);
                    Some((key, start, end))
                }
                _ => None,
            })
            .collect();
        let mut sorted = clauses.clone();
        sorted.sort_by_key(|c| c.0);
        if sorted == clauses {
            continue;
        }
        let (Some(first), Some(last)) = (clauses.first(), clauses.last()) else {
            continue;
        };
        let (lo, hi) = (first.1, last.2);
        // Every comment in the region must travel with a clause; one in a
        // gap would have no clause to follow, so such a function is left be.
        let stray = parsed.tokens.iter().any(|t| {
            let (a, z) = (t.span.start as usize, t.span.end as usize);
            matches!(t.kind, TokenKind::Comment | TokenKind::DocComment)
                && a >= lo
                && z <= hi
                && !clauses.iter().any(|c| a >= c.1 && z <= c.2)
        });
        if stray {
            continue;
        }
        // Rebuild the region with each clause on its own line. A line break
        // is whitespace in a `fn` header (P-1), and it keeps a comment that
        // ends one clause from swallowing the next clause or the body's `{`,
        // and a comment above a clause from trailing the line before.
        let mut text = String::from("\n");
        for c in &sorted {
            text.push_str(src.get(c.1..c.2)?);
            text.push('\n');
        }
        edits.push((lo, hi, text));
    }
    edits.sort_by_key(|e| e.0);
    if edits.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(src.len());
    let mut at = 0;
    for (start, end, text) in edits {
        out.push_str(src.get(at..start)?);
        out.push_str(&text);
        at = end;
    }
    out.push_str(src.get(at..)?);
    Some(out)
}

/// The place of the clause starting at byte `at` in the canonical order.
fn rank(parsed: &Parsed, at: usize) -> Option<u8> {
    let tok = parsed.tokens.iter().find(|t| t.span.start as usize == at)?;
    Some(match tok.kind {
        TokenKind::Keyword(Keyword::Deprecated) => 0,
        TokenKind::Keyword(Keyword::Requires) => 1,
        TokenKind::Keyword(Keyword::Ensures) => 2,
        TokenKind::Keyword(Keyword::Noalloc) => 3,
        _ => return None,
    })
}

/// The clause at `start..end` widened to the comments that belong to it:
/// every own-line comment above it, up to the previous clause or the
/// header, and a comment after it on its line.
fn with_comments(parsed: &Parsed, start: u32, end: u32) -> (usize, usize) {
    let toks = &parsed.tokens;
    let first = toks.partition_point(|t| t.span.start < start);
    let last = toks.partition_point(|t| t.span.start < end);
    let mut lo = start;
    let mut i = first;
    // Walk up over line breaks and own-line comments. Blank lines do not
    // stop the walk: the formatter drops blank lines in a header, so
    // stopping there would attach a comment differently on a second run.
    while let Some(j) = i.checked_sub(1) {
        let Some(t) = toks.get(j) else { break };
        match t.kind {
            TokenKind::Newline => i = j,
            TokenKind::Comment
                if j == 0
                    || toks
                        .get(j - 1)
                        .is_some_and(|p| p.kind == TokenKind::Newline) =>
            {
                lo = t.span.start;
                i = j;
            }
            _ => break,
        }
    }
    let mut hi = end;
    if let Some(t) = toks.get(last)
        && t.kind == TokenKind::Comment
    {
        hi = t.span.end;
    }
    (lo as usize, hi as usize)
}
