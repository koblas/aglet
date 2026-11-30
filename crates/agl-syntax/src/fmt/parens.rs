//! Redundant parentheses (design 003, F-9): a paren node is dropped exactly
//! when re-parsing without it gives the same tree.
//!
//! The decision mirrors the parser (`parser::exprs`): binding powers come
//! from its `binop` table, a binary right operand is parsed one level up
//! (left associativity), comparisons do not chain, a prefix operator takes
//! a postfix operand, and a postfix operator takes a primary receiver. An
//! `if`, `match` or lambda is a primary, so it loses its parens anywhere.
//! In types, a union or fn type inside a union needs its parens, and so
//! does a union that would start a refinement's type (`type T = (A | B) in
//! …` would re-parse as a sum, `| A | B`). A
//! paren directly inside another paren is always dropped, and a paren that
//! contains a comment is always kept.

use crate::parser::{COMPARISON, binop};
use crate::syntax_kind::SyntaxKind;
use crate::token::{Punct, Token, TokenKind};
use crate::tree::{Child, Tree, WalkEvent};

/// The level of a prefix operator's result.
const PREFIX: u8 = 6;
/// The level of a postfix or primary expression.
const PRIMARY: u8 = 7;

/// `out[n]` is true when node `n` is a `ParenExpr` or `ParenType` whose
/// parentheses are redundant. `has_comment(n)` says whether a plain comment
/// lies inside node `n`.
pub(super) fn redundant(
    tree: &Tree,
    tokens: &[Token],
    has_comment: impl Fn(u32) -> bool,
) -> Vec<bool> {
    let mut out = vec![false; tree.len()];
    let mut parents: Vec<u32> = Vec::new();
    for ev in tree.preorder() {
        match ev {
            WalkEvent::Enter(n) => {
                if is_paren(tree, n) && !has_comment(n) {
                    let drop = match parents.last() {
                        Some(&p) if is_paren(tree, p) => true,
                        Some(&p) => !needed(tree, tokens, &parents, p, n),
                        None => false,
                    };
                    if let Some(o) = out.get_mut(n as usize) {
                        *o = drop;
                    }
                }
                parents.push(n);
            }
            WalkEvent::Leave(_) => {
                parents.pop();
            }
            WalkEvent::Token(_) => {}
        }
    }
    out
}

fn is_paren(tree: &Tree, n: u32) -> bool {
    matches!(
        tree.kind(n),
        Some(SyntaxKind::ParenExpr | SyntaxKind::ParenType)
    )
}

fn first_node(tree: &Tree, n: u32) -> Option<u32> {
    tree.children(n).iter().find_map(|c| match c {
        Child::Node(m) => Some(*m),
        Child::Token(_) => None,
    })
}

/// The operator token of a `BinExpr`.
pub(super) fn operator(tree: &Tree, tokens: &[Token], n: u32) -> Option<TokenKind> {
    tree.children(n).iter().find_map(|c| match c {
        Child::Token(t) => tokens
            .get(*t as usize)
            .map(|t| t.kind)
            .filter(|k| binop(*k).is_some()),
        Child::Node(_) => None,
    })
}

/// The binding power of a `BinExpr`.
pub(super) fn level(tree: &Tree, tokens: &[Token], n: u32) -> Option<u8> {
    operator(tree, tokens, n).and_then(binop)
}

/// Whether the outermost paren `n` (a child of `parent`) must stay.
fn needed(tree: &Tree, tokens: &[Token], parents: &[u32], parent: u32, n: u32) -> bool {
    // The node inside every directly nested paren.
    let mut content = n;
    while is_paren(tree, content) {
        match first_node(tree, content) {
            Some(c) => content = c,
            None => return true,
        }
    }
    let Some(kind) = tree.kind(content) else {
        return true;
    };
    let Some(parent_kind) = tree.kind(parent) else {
        return true;
    };
    let first = first_node(tree, parent) == Some(n);
    if tree.kind(n) == Some(SyntaxKind::ParenType) {
        let grandparent = parents
            .len()
            .checked_sub(2)
            .and_then(|i| parents.get(i))
            .and_then(|&g| tree.kind(g));
        return match parent_kind {
            SyntaxKind::UnionType => {
                matches!(kind, SyntaxKind::UnionType | SyntaxKind::FnType)
                    || first && grandparent == Some(SyntaxKind::RefineDef)
            }
            SyntaxKind::RefineDef => kind == SyntaxKind::UnionType,
            _ => false,
        };
    }
    let inner = match kind {
        SyntaxKind::BinExpr => match level(tree, tokens, content) {
            Some(l) => l,
            None => return true,
        },
        SyntaxKind::PrefixExpr => PREFIX,
        SyntaxKind::ErrorExpr => return true,
        _ => PRIMARY,
    };
    match parent_kind {
        SyntaxKind::BinExpr => {
            let Some(outer) = level(tree, tokens, parent) else {
                return true;
            };
            if first {
                // `(f) < T > (x)` without parens would be a generic call.
                let lt = operator(tree, tokens, parent) == Some(TokenKind::Punct(Punct::Lt))
                    && matches!(kind, SyntaxKind::NameExpr | SyntaxKind::FieldExpr);
                lt || inner < outer || (outer == COMPARISON && inner == outer)
            } else {
                inner <= outer
            }
        }
        SyntaxKind::PrefixExpr => inner < PRIMARY,
        SyntaxKind::FieldExpr | SyntaxKind::CallExpr | SyntaxKind::TryExpr if first => {
            // `(1).f` without parens would lex as a float.
            inner < PRIMARY || kind == SyntaxKind::Literal && parent_kind == SyntaxKind::FieldExpr
        }
        SyntaxKind::ErrorExpr => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::fmt::format;

    fn body(src: &str) -> String {
        let out = format(&format!("module m\n\nfn f() {{\n  {src}\n}}\n"))
            .unwrap_or_else(|e| format!("{e:?}"));
        out.lines().nth(3).unwrap_or_default().trim().to_string()
    }

    #[test]
    fn removed_exactly_when_the_tree_is_the_same() {
        for (src, want) in [
            ("(a + b) - c", "a + b - c"),
            ("a - (b - c)", "a - (b - c)"),
            ("a * (b * c)", "a * (b * c)"),
            ("a || (b && c)", "a || b && c"),
            ("(a || b) && c", "(a || b) && c"),
            ("(a < b) == c", "(a < b) == c"),
            ("a == (b < c)", "a == (b < c)"),
            ("-(-a)", "-(-a)"),
            ("-(a.b)", "-a.b"),
            ("a - (-b)", "a - -b"),
            ("(a.b)()", "a.b()"),
            ("(1).f", "(1).f"),
            ("(a)?", "a?"),
            ("f((a))", "f(a)"),
            ("((a + b)) * c", "(a + b) * c"),
            ("(a) < b", "(a) < b"),
            ("((a, b))", "(a, b)"),
        ] {
            assert_eq!(body(src), want, "{src}");
        }
    }

    #[test]
    fn types() {
        for (src, want) in [
            ("let x: (A | B) = y", "let x: A | B = y"),
            ("let x: (A) | B = y", "let x: A | B = y"),
            ("let x: (A | B) | C = y", "let x: (A | B) | C = y"),
            ("let x: fn() -> (A | B) = y", "let x: fn() -> A | B = y"),
            ("let x: ((A, B)) = y", "let x: (A, B) = y"),
        ] {
            assert_eq!(body(src), want, "{src}");
        }
    }

    #[test]
    fn refinement_types() {
        for (src, want) in [
            ("type T = (Int) in 0..10", "type T = Int in 0..10"),
            ("type T = (A | B) in 0..10", "type T = (A | B) in 0..10"),
            ("type T = (A) | B in 0..10", "type T = (A) | B in 0..10"),
            ("type T = (A) | (B) in 0..10", "type T = (A) | B in 0..10"),
            ("type T = new (A | B)", "type T = new A | B"),
        ] {
            let out = format(&format!("module m\n\n{src}\n")).unwrap_or_else(|e| format!("{e:?}"));
            assert_eq!(out.lines().nth(2).unwrap_or_default(), want, "{src}");
        }
    }
}
