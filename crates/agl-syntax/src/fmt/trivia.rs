//! Attaches plain comments to significant tokens (design 003, pipeline
//! step 2). A comment with a newline before it (or at the start of the file)
//! is *leading*: it belongs to the next significant token. Otherwise it is
//! *trailing*: it belongs to the previous one. Leading comments after the
//! last significant token are kept for the end of the file. Doc comments are
//! significant: the parser attached them to their items.

use crate::token::{Token, TokenKind};
use std::collections::HashMap;

#[derive(Debug, Default)]
pub(super) struct Trivia {
    leading: HashMap<u32, Vec<u32>>,
    trailing: HashMap<u32, Vec<u32>>,
    /// Comments after the last significant token.
    pub(super) end: Vec<u32>,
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
    for (i, t) in tokens.iter().enumerate() {
        let i = u32::try_from(i).unwrap_or(u32::MAX);
        match t.kind {
            TokenKind::Newline => newline_since = true,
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
