//! Redundant parentheses (design 003, F-9): a paren node is dropped exactly
//! when re-parsing without it gives the same tree.
//!
//! Not built yet: every paren is kept, which the self-check accepts.

use crate::syntax_kind::SyntaxKind;
use crate::tree::Tree;

/// Whether the `ParenExpr` or `ParenType` node `n` must keep its parens.
pub(super) fn keep(tree: &Tree, n: u32) -> bool {
    matches!(
        tree.kind(n),
        Some(SyntaxKind::ParenExpr | SyntaxKind::ParenType) | None
    )
}
