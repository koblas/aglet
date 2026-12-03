//! Attaches plain comments to significant tokens (design 003, pipeline
//! step 2). A comment with a newline before it (or at the start of the file)
//! is *leading*: it belongs to the next significant token. Otherwise it is
//! *trailing*: it belongs to the previous one. Leading comments after the
//! last significant token are kept for the end of the file. Doc comments are
//! significant: the parser attached them to their items. It also records
//! which comments and tokens have a blank line before them (F-1).

use crate::token::{Token, TokenKind};
use std::collections::HashMap;

#[derive(Debug, Default)]
pub(super) struct Trivia {
    leading: HashMap<u32, Vec<u32>>,
    trailing: HashMap<u32, Vec<u32>>,
    /// Comments after the last significant token.
    pub(super) end: Vec<u32>,
    /// Per token: a blank line separates it from the previous comment or
    /// significant token.
    blank: Vec<bool>,
}

impl Trivia {
    /// The leading comments of `t`, each returned once.
    pub(super) fn take_leading(&mut self, t: u32) -> Vec<u32> {
        self.leading.remove(&t).unwrap_or_default()
    }

    /// The trailing comments of `t`, each returned once.
    pub(super) fn take_trailing(&mut self, t: u32) -> Vec<u32> {
        self.trailing.remove(&t).unwrap_or_default()
    }

    /// Whether a blank line comes before comment or token `t`.
    pub(super) fn blank(&self, t: u32) -> bool {
        self.blank.get(t as usize).copied().unwrap_or(false)
    }

    /// The first leading comment of `t`, if any.
    pub(super) fn first_leading(&self, t: u32) -> Option<u32> {
        self.leading.get(&t).and_then(|v| v.first().copied())
    }

    /// Moves the comments of `from` (a token that is not printed) before
    /// token `to`, ahead of `to`'s own leading comments, in source order.
    pub(super) fn move_before(&mut self, from: &[u32], to: u32) {
        let mut moved = Vec::new();
        for &t in from {
            moved.extend(self.take_leading(t));
            moved.extend(self.take_trailing(t));
        }
        if moved.is_empty() {
            return;
        }
        moved.sort_unstable();
        moved.extend(self.take_leading(to));
        self.leading.insert(to, moved);
    }

    pub(super) fn has_leading(&self, t: u32) -> bool {
        self.leading.get(&t).is_some_and(|v| !v.is_empty())
    }
}

/// Whether a token takes part in layout: not a newline, plain comment or
/// end of input.
pub(super) fn significant(kind: TokenKind) -> bool {
    !matches!(
        kind,
        TokenKind::Newline | TokenKind::Comment | TokenKind::Eof
    )
}

pub(super) fn attach(tokens: &[Token]) -> Trivia {
    let mut out = Trivia::default();
    let mut prev: Option<u32> = None;
    let mut newline_since = true;
    let mut pending: Vec<u32> = Vec::new();
    let mut newlines = 0usize;
    let mut seen = false;
    out.blank = vec![false; tokens.len()];
    for (i, t) in tokens.iter().enumerate() {
        if !matches!(t.kind, TokenKind::Newline | TokenKind::Eof) {
            if let Some(b) = out.blank.get_mut(i) {
                *b = seen && newlines >= 2;
            }
            seen = true;
            newlines = 0;
        }
        let i = u32::try_from(i).unwrap_or(u32::MAX);
        match t.kind {
            TokenKind::Newline => {
                newline_since = true;
                newlines += 1;
            }
            TokenKind::Comment => match prev {
                Some(p) if !newline_since => out.trailing.entry(p).or_default().push(i),
                _ => pending.push(i),
            },
            TokenKind::Eof => {}
            _ => {
                if !pending.is_empty() {
                    out.leading.insert(i, std::mem::take(&mut pending));
                }
                prev = Some(i);
                newline_since = false;
            }
        }
    }
    out.end = pending;
    out
}
