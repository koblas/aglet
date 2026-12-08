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
//!
//! One form depends on the tokens that follow: `(a) < B, C > (x)` in an
//! argument list. Without its parens the parser would read `a<B, C>(x)` as
//! a generic call (IMP-2), so a name or field in parens before `<` keeps
//! them exactly when the parser's own type recogniser, run over the output
//! tokens from that `<`, finds type arguments followed by `(`.

use crate::parser::{COMPARISON, Recogniser, binop};
use crate::syntax_kind::SyntaxKind;
use crate::token::{Punct, Token, TokenKind};
use crate::tree::{Child, Tree, WalkEvent};
use std::collections::HashMap;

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
    // Comparisons `<`: the `BinExpr` and the index of its operator.
    let mut lts: Vec<(u32, usize)> = Vec::new();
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
                if let Some(lt) = comparison_lt(tree, tokens, n) {
                    lts.push((n, lt));
                }
                parents.push(n);
            }
            WalkEvent::Leave(_) => {
                parents.pop();
            }
            WalkEvent::Token(_) => {}
        }
    }
    keep_before_generic_lt(tree, tokens, &mut out, &lts);
    out
}

/// The `(` and `)` that are direct children of paren node `n`.
fn delimiters(tree: &Tree, tokens: &[Token], n: u32) -> Vec<usize> {
    tree.children(n)
        .iter()
        .filter_map(|c| match c {
            Child::Token(t) => Some(*t as usize),
            Child::Node(_) => None,
        })
        .filter(|&t| {
            matches!(
                tokens.get(t).map(|t| t.kind),
                Some(TokenKind::Punct(Punct::LParen | Punct::RParen))
            )
        })
        .collect()
}

/// The index of the operator when `n` is a `<` comparison.
fn comparison_lt(tree: &Tree, tokens: &[Token], n: u32) -> Option<usize> {
    if tree.kind(n) != Some(SyntaxKind::BinExpr) {
        return None;
    }
    tree.children(n).iter().find_map(|c| match c {
        Child::Token(t) if tokens.get(*t as usize)?.kind == TokenKind::Punct(Punct::Lt) => {
            Some(*t as usize)
        }
        _ => None,
    })
}

/// Walks the right spine of the left operand of comparison `bin`, as the
/// output prints it: a binary goes to its right operand, a prefix to its
/// operand, a dropped paren to its content. Returns `None` when the walk
/// stops at something the parser never reads as a generic callee (a kept
/// paren, a call, a literal); otherwise `Some` of the outermost dropped
/// paren on the way, whose `)` sits just before the `<`.
fn callee_before(tree: &Tree, out: &[bool], bin: u32) -> Option<Option<u32>> {
    let mut at = first_node(tree, bin)?;
    let mut outermost = None;
    loop {
        match tree.kind(at)? {
            SyntaxKind::ParenExpr if out.get(at as usize).copied().unwrap_or(false) => {
                outermost = outermost.or(Some(at));
                at = first_node(tree, at)?;
            }
            SyntaxKind::BinExpr | SyntaxKind::PrefixExpr => at = last_node(tree, at)?,
            SyntaxKind::NameExpr | SyntaxKind::FieldExpr => return Some(outermost),
            _ => return None,
        }
    }
}

/// Keeps the parens whose removal would make a comparison `<` open a
/// generic call (IMP-2): the left operand would end in a name or field, and
/// the parser's recogniser, over the output's tokens, would find type
/// arguments there followed by `(`. The output's tokens are the input's
/// less the delimiters of dropped parens; those, newlines and doc comments
/// become comments, which the recogniser skips.
///
/// For each such `<`, the paren restored is the outermost dropped one whose
/// `)` sits just before it, or else the first dropped one with a delimiter
/// in the recognised span whose restoring breaks the reading. Restoring only
/// turns a drop into a keep, and the input with every paren kept parses as
/// it does, so repeating until nothing changes ends, and the result depends
/// only on the tree.
fn keep_before_generic_lt(tree: &Tree, tokens: &[Token], out: &mut [bool], lts: &[(u32, usize)]) {
    if lts.is_empty() {
        return;
    }
    let mut view: Vec<Token> = tokens.to_vec();
    for t in &mut view {
        if matches!(t.kind, TokenKind::Newline | TokenKind::DocComment) {
            t.kind = TokenKind::Comment;
        }
    }
    // The paren node each delimiter token belongs to.
    let mut owner: HashMap<usize, u32> = HashMap::new();
    for (n, dropped) in out.iter().enumerate() {
        if *dropped {
            let n = u32::try_from(n).unwrap_or(u32::MAX);
            for d in delimiters(tree, tokens, n) {
                owner.insert(d, n);
                if let Some(v) = view.get_mut(d) {
                    v.kind = TokenKind::Comment;
                }
            }
        }
    }
    // Shows or hides the delimiters of paren `n` in the view.
    let show = |view: &mut Vec<Token>, n: u32, visible: bool| {
        for d in delimiters(tree, tokens, n) {
            if let (Some(v), Some(orig)) = (view.get_mut(d), tokens.get(d)) {
                v.kind = if visible {
                    orig.kind
                } else {
                    TokenKind::Comment
                };
            }
        }
    };
    loop {
        let mut changed = false;
        let mut recog = Recogniser::default();
        for &(bin, lt) in lts.iter().rev() {
            let Some(adjacent) = callee_before(tree, out, bin) else {
                continue;
            };
            let Some(end) = generic_end(&mut recog, &view, lt) else {
                continue;
            };
            let pick = match adjacent {
                Some(n) => Some(n),
                None => {
                    let inside: Vec<u32> = (lt + 1..=end)
                        .filter_map(|t| owner.get(&t).copied())
                        .filter(|&n| out.get(n as usize).copied().unwrap_or(false))
                        .collect();
                    inside.into_iter().find(|&n| {
                        show(&mut view, n, true);
                        let still = generic_end(&mut Recogniser::default(), &view, lt).is_some();
                        show(&mut view, n, false);
                        !still
                    })
                }
            };
            if let Some(n) = pick {
                if let Some(o) = out.get_mut(n as usize) {
                    *o = false;
                }
                show(&mut view, n, true);
                recog = Recogniser::default();
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// When the recogniser reads type arguments at `lt` followed by `(`, the
/// index of that `(`. Arguments nested too deep count as type arguments,
/// as in the parser.
fn generic_end(recog: &mut Recogniser, view: &[Token], lt: usize) -> Option<usize> {
    let end = match recog.type_args_end(view, lt) {
        Ok(end) => end,
        Err(true) => return Some(lt),
        Err(false) => return None,
    };
    let (i, t) = view
        .iter()
        .enumerate()
        .skip(end)
        .find(|(_, t)| t.kind != TokenKind::Comment)?;
    (t.kind == TokenKind::Punct(Punct::LParen)).then_some(i)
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

fn last_node(tree: &Tree, n: u32) -> Option<u32> {
    tree.children(n).iter().rev().find_map(|c| match c {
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
                inner < outer || (outer == COMPARISON && inner == outer)
            } else {
                inner <= outer
            }
        }
        SyntaxKind::PrefixExpr => inner < PRIMARY,
        SyntaxKind::FieldExpr | SyntaxKind::CallExpr | SyntaxKind::TryExpr if first => {
            // `(r.f)(x)` calls a function-valued field; `r.f(x)` is a method
            // call, which the checker may resolve differently.
            inner < PRIMARY || kind == SyntaxKind::FieldExpr && parent_kind == SyntaxKind::CallExpr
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
            ("(a.b)()", "(a.b)()"),
            ("(a.b)?", "a.b?"),
            ("(a.b).c()", "a.b.c()"),
            ("(1).f", "1.f"),
            ("(1.5).floor()", "1.5.floor()"),
            ("(8).times(2)", "8.times(2)"),
            ("(0x1F).f", "0x1F.f"),
            ("(-1).f", "(-1).f"),
            ("(a)?", "a?"),
            ("f((a))", "f(a)"),
            ("((a + b)) * c", "(a + b) * c"),
            ("(a) < b", "a < b"),
            ("(a.b) < C", "a.b < C"),
            ("f((a) < b, c)", "f(a < b, c)"),
            ("f((a) < B,)", "f(a < B)"),
            ("f((a) < B, C > (d, e))", "f((a) < B, C > (d, e))"),
            ("f((a) < B, C > d)", "f(a < B, C > d)"),
            ("f((a) < B, C > ((d)))", "f(a < B, C > d)"),
            (
                "[(a) < B, (c) < D, E > (f, g)]",
                "[a < B, (c) < D, E > (f, g)]",
            ),
            ("((a, b))", "(a, b)"),
        ] {
            assert_eq!(body(src), want, "{src}");
        }
    }

    /// A paren is kept exactly when, without it, a comparison `<` would
    /// re-parse as the start of a generic call.
    #[test]
    fn kept_before_a_generic_reading() {
        for (src, want) in [
            ("check((-a) < B, C > (d, e))", "check((-a) < B, C > (d, e))"),
            ("check((!a) < B, C > (d, e))", "check((!a) < B, C > (d, e))"),
            (
                "check((x + a) < B, C > (d, e))",
                "check((x + a) < B, C > (d, e))",
            ),
            (
                "check(x + (a) < B, C > (d, e))",
                "check(x + (a) < B, C > (d, e))",
            ),
            ("f(-(a) < B, C > (d, e))", "f(-(a) < B, C > (d, e))"),
            ("check(a < B, (C > (d, e)))", "check(a < B, (C > (d, e)))"),
            ("check((a < B), C > (d, e))", "check((a < B), C > (d, e))"),
            ("check(((a)) < B, C > (d, e))", "check((a) < B, C > (d, e))"),
            ("check((a) < B, (C > (d, e)))", "check((a) < B, C > (d, e))"),
            ("check((-a) < B, C > d)", "check(-a < B, C > d)"),
            ("check((x + a) < B, c)", "check(x + a < B, c)"),
            (
                "check((a.b) < B, C > (d, e))",
                "check((a.b) < B, C > (d, e))",
            ),
            (
                "check((f(a)) < B, C > (d, e))",
                "check(f(a) < B, C > (d, e))",
            ),
            ("check((a.b) < B, C > (d))", "check(a.b < B, C > d)"),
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
            ("type T = (Int) in 0..<10", "type T = Int in 0..<10"),
            ("type T = (A | B) in 0..<10", "type T = (A | B) in 0..<10"),
            ("type T = (A) | B in 0..<10", "type T = (A) | B in 0..<10"),
            ("type T = (A) | (B) in 0..<10", "type T = (A) | B in 0..<10"),
            ("type T = new (A | B)", "type T = new A | B"),
        ] {
            let out = format(&format!("module m\n\n{src}\n")).unwrap_or_else(|e| format!("{e:?}"));
            assert_eq!(out.lines().nth(2).unwrap_or_default(), want, "{src}");
        }
    }
}
