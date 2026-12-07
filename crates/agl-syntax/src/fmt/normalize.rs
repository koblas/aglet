//! The self-check (design 003, pipeline step 7). The output is re-parsed with
//! the same root; it must have no errors, and its normalised preorder
//! sequence must equal the input's. Normalising drops paren nodes with their
//! own `(` `)`, newlines, plain comments (compared separately as a sorted
//! multiset), a `,` before a closer or `;`, and a sum's `|` separators;
//! compares literals by value; and sorts the imports.

use super::FmtError;
use super::trivia::significant;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Punct, Token, TokenKind};
use crate::tree::WalkEvent;
use crate::{Parsed, Root, parse_root};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Item {
    Enter(u16),
    Tok(&'static str, String),
    Leave,
    Imports(Vec<Vec<Item>>),
}

#[derive(Debug, PartialEq, Eq)]
struct Normal {
    items: Vec<Item>,
    comments: Vec<String>,
}

/// Checks `out`, the formatting of `src` (parsed as `parsed`), and returns
/// its parse.
pub(super) fn self_check(
    src: &str,
    parsed: &Parsed,
    out: &str,
    root: Root,
) -> Result<Parsed, FmtError> {
    let again = parse_root(out, root);
    if let Some(d) = again
        .diagnostics
        .iter()
        .find(|d| d.severity == crate::diag::Severity::Error)
    {
        return Err(FmtError::Internal(format!(
            "formatted output does not parse: {} at byte {}",
            d.message, d.span.start
        )));
    }
    let a = normalise(src, parsed);
    let b = normalise(out, &again);
    if a.comments != b.comments {
        return Err(FmtError::Internal(
            "formatted output changes the comments".to_string(),
        ));
    }
    if a.items != b.items {
        let at = a
            .items
            .iter()
            .zip(&b.items)
            .position(|(x, y)| x != y)
            .unwrap_or(a.items.len().min(b.items.len()));
        return Err(FmtError::Internal(format!(
            "formatted output changes the syntax tree at element {at}: {:?} became {:?}",
            a.items.get(at),
            b.items.get(at)
        )));
    }
    Ok(again)
}

fn text<'a>(src: &'a str, t: &Token) -> &'a str {
    src.get(t.span.start as usize..t.span.end as usize)
        .unwrap_or("")
}

/// A literal's value, written independently of the printer's spelling:
/// without `_`, hex digits in one case, and the exponent as a number.
fn literal_key(kind: TokenKind, raw: &str) -> String {
    let v: String = raw.chars().filter(|&c| c != '_').collect();
    match kind {
        TokenKind::Int => v.to_ascii_lowercase(),
        TokenKind::Float => {
            let v = v.to_ascii_lowercase();
            match v.split_once('e') {
                Some((m, e)) => match e.parse::<i64>() {
                    Ok(n) => format!("{m}e{n}"),
                    Err(_) => v,
                },
                None => v,
            }
        }
        _ => v,
    }
}

fn is_closer(t: &Token) -> bool {
    matches!(
        t.kind,
        TokenKind::Punct(Punct::RParen | Punct::RBracket | Punct::RBrace | Punct::Gt | Punct::Semi)
    )
}

fn normalise(src: &str, p: &Parsed) -> Normal {
    let tokens = &p.tokens;
    // For each token, whether the next significant token closes a list.
    let mut before_closer = vec![false; tokens.len()];
    let mut next_closes = false;
    for (i, t) in tokens.iter().enumerate().rev() {
        if let Some(b) = before_closer.get_mut(i) {
            *b = next_closes;
        }
        if significant(t.kind) {
            next_closes = is_closer(t);
        }
    }
    let mut items = Vec::new();
    let mut comments = Vec::new();
    let mut imports: Vec<Vec<Item>> = Vec::new();
    let mut import_at: Option<usize> = None;
    let mut in_import = false;
    // Open nodes: kind, and whether the node is dropped.
    let mut stack: Vec<(SyntaxKind, bool)> = Vec::new();
    let unit = super::unit_results(src, &p.tree, tokens);
    for ev in p.tree.preorder() {
        let mut item = None;
        match ev {
            WalkEvent::Enter(n) => {
                let kind = p.tree.kind(n).unwrap_or(SyntaxKind::Error);
                let dropped = matches!(kind, SyntaxKind::ParenExpr | SyntaxKind::ParenType)
                    || unit.nodes.contains(&n);
                stack.push((kind, dropped));
                if kind == SyntaxKind::ImportDecl && stack.len() == 2 {
                    in_import = true;
                    imports.push(Vec::new());
                    import_at.get_or_insert(items.len());
                }
                if !dropped {
                    // `{ return x }` prints as `{ x }`.
                    let as_kind = if unit.returns.contains(&n) {
                        SyntaxKind::ExprStmt
                    } else if unit.loops.contains(&n) {
                        // `while true` prints as `for`.
                        SyntaxKind::LoopStmt
                    } else {
                        kind
                    };
                    item = Some(Item::Enter(as_kind as u16));
                }
            }
            WalkEvent::Leave(_) => {
                if let Some((kind, dropped)) = stack.pop() {
                    if !dropped {
                        item = Some(Item::Leave);
                    }
                    if kind == SyntaxKind::ImportDecl && stack.len() == 1 {
                        if let (Some(last), Some(Item::Leave)) = (imports.last_mut(), item.take()) {
                            last.push(Item::Leave);
                        }
                        in_import = false;
                    }
                }
            }
            WalkEvent::Token(t) => {
                let Some(tok) = tokens.get(t as usize) else {
                    continue;
                };
                if unit.tokens.contains(&t) {
                    continue;
                }
                let (parent, dropped) = stack.last().copied().unwrap_or((SyntaxKind::Error, false));
                let raw = unit.renames.get(&t).copied().unwrap_or(text(src, tok));
                item = match tok.kind {
                    TokenKind::Newline | TokenKind::Eof => None,
                    TokenKind::Comment => {
                        comments.push(raw.trim_end().to_string());
                        None
                    }
                    TokenKind::Punct(Punct::LParen | Punct::RParen) if dropped => None,
                    TokenKind::Punct(Punct::Comma)
                        if before_closer.get(t as usize).copied().unwrap_or(false) =>
                    {
                        None
                    }
                    TokenKind::Punct(Punct::Pipe)
                        if matches!(parent, SyntaxKind::SumDef | SyntaxKind::Variant) =>
                    {
                        None
                    }
                    TokenKind::Int | TokenKind::Float => {
                        Some(Item::Tok(tok.kind.name(), literal_key(tok.kind, raw)))
                    }
                    // The lexer's cooked value: escapes resolved.
                    TokenKind::StrPart => Some(Item::Tok(
                        tok.kind.name(),
                        tok.value.clone().unwrap_or_else(|| raw.to_string()),
                    )),
                    TokenKind::DocComment => {
                        Some(Item::Tok(tok.kind.name(), raw.trim_end().to_string()))
                    }
                    _ => Some(Item::Tok(tok.kind.name(), raw.to_string())),
                };
            }
        }
        if let Some(i) = item {
            match (in_import, imports.last_mut()) {
                (true, Some(last)) => last.push(i),
                _ => items.push(i),
            }
        }
    }
    if let Some(at) = import_at {
        imports.sort();
        items.insert(at.min(items.len()), Item::Imports(imports));
    }
    comments.sort();
    Normal { items, comments }
}

#[cfg(test)]
mod tests {
    use super::self_check;
    use crate::fmt::FmtError;
    use crate::{Root, parse_root};

    fn check(src: &str, out: &str) -> Result<(), FmtError> {
        let src = format!("module m\n\n{src}\n");
        let out = format!("module m\n\n{out}\n");
        self_check(&src, &parse_root(&src, Root::File), &out, Root::File).map(|_| ())
    }

    fn rejected(src: &str, out: &str) {
        let src_ok = format!("module m\n\n{src}\n");
        assert!(
            !crate::fmt::has_errors(&parse_root(&src_ok, Root::File)),
            "{src:?} must parse"
        );
        assert!(
            matches!(check(src, out), Err(FmtError::Internal(_))),
            "{src:?} -> {out:?} should fail the self-check"
        );
    }

    #[test]
    fn a_changed_output_is_rejected() {
        // A comment dropped or changed.
        rejected("let a: T = 1 // c", "let a: T = 1");
        rejected("let a: T = 1 // c", "let a: T = 1 // d");
        // A token changed, added or removed.
        rejected("let a: T = 1", "let a: T = 2");
        rejected("let a: T = b + c", "let a: T = b - c");
        rejected("let a: T = f(b, c)", "let a: T = f(b)");
        // Output that does not parse.
        rejected("let a: T = 1", "let a =");
        // A literal with a different value.
        rejected("let a: T = 1.5e3", "let a: T = 1.5e4");
        rejected("let a: T = 0xff", "let a: T = 0xfe");
        rejected("let a: T = \"\\u{41}\"", "let a: T = \"\\u{42}\"");
        // A paren that changes the tree.
        rejected("let a: T = (b + c) * d", "let a: T = b + c * d");
        // A statement split by a newline where P-3 does not continue it.
        rejected("fn f() {\n  a\n    .b()\n}", "fn f() {\n  a\n  b()\n}");
    }

    #[test]
    fn each_normalisation_is_accepted() {
        let same = [
            // Redundant parens.
            ("let a: T = ((b))", "let a: T = b"),
            // Import order.
            ("import b.c\nimport a.d", "import a.d\nimport b.c"),
            // A trailing comma before a closer.
            ("let a: T = f(b, c,)", "let a: T = f(b, c)"),
            // The leading `|` of a sum.
            ("type S = A | B", "type S = | A | B"),
            // Literal spellings with the same value.
            ("let a: T = 0xff", "let a: T = 0xFF"),
            ("let a: T = 1.5E+03", "let a: T = 1.5e3"),
            ("let a: T = \"\\u{0041}\"", "let a: T = \"\\u{41}\""),
            // Layout: newlines and spacing.
            ("let a: T = f(b,\n  c)", "let a: T = f(b, c)"),
        ];
        for (src, out) in same {
            assert_eq!(check(src, out), Ok(()), "{src:?} -> {out:?}");
        }
    }
}
