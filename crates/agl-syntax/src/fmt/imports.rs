//! Import order (design 003, F-10): `std` paths first, then segment by
//! segment in byte order. The sort is stable, so duplicates keep their order.

use crate::syntax_kind::SyntaxKind;
use crate::token::{Token, TokenKind};
use crate::tree::{Child, Tree};

/// One import: its node and its tokens, each with its parent's kind.
pub(super) struct Import {
    pub(super) tokens: Vec<(u32, SyntaxKind)>,
    key: (bool, Vec<String>),
}

/// The `ImportDecl` children of `root`, sorted.
pub(super) fn sorted(src: &str, tokens: &[Token], tree: &Tree, root: u32) -> Vec<Import> {
    let mut out: Vec<Import> = tree
        .children(root)
        .iter()
        .filter_map(|c| match c {
            Child::Node(n) if tree.kind(*n) == Some(SyntaxKind::ImportDecl) => Some(*n),
            _ => None,
        })
        .map(|n| {
            let toks = subtree_tokens(tree, n);
            let segments: Vec<String> = toks
                .iter()
                // The path alone: an alias does not take part in the order.
                .filter(|&&(_, parent)| parent == SyntaxKind::ModPath)
                .filter_map(|&(t, _)| tokens.get(t as usize))
                .filter(|t| t.kind == TokenKind::Lower)
                .map(|t| {
                    src.get(t.span.start as usize..t.span.end as usize)
                        .unwrap_or("")
                        .to_string()
                })
                .collect();
            Import {
                tokens: toks,
                key: key_of(segments),
            }
        })
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// The sort key of an import path such as `std.string` or `app.quotes`:
/// `std` first, then segment by segment. The checker uses it to insert an
/// import where `agl fmt` would put it.
pub fn import_key(path: &str) -> (bool, Vec<String>) {
    key_of(path.split('.').map(str::to_string).collect())
}

fn key_of(segments: Vec<String>) -> (bool, Vec<String>) {
    let not_std = segments.first().is_none_or(|s| s != "std");
    (not_std, segments)
}

/// The tokens under `n` in order, with the kind of each token's parent,
/// walked with an explicit stack.
fn subtree_tokens(tree: &Tree, n: u32) -> Vec<(u32, SyntaxKind)> {
    let mut out = Vec::new();
    let mut stack: Vec<(u32, usize)> = vec![(n, 0)];
    while let Some((node, pos)) = stack.pop() {
        let Some(child) = tree.children(node).get(pos).copied() else {
            continue;
        };
        stack.push((node, pos + 1));
        match child {
            Child::Token(t) => {
                if let Some(k) = tree.kind(node) {
                    out.push((t, k));
                }
            }
            Child::Node(m) => stack.push((m, 0)),
        }
    }
    out
}
