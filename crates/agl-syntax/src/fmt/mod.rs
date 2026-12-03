//! The formatter (spec section 14: `agl fmt` and E0010; design note
//! `docs/design/003-formatter.md`).
//!
//! The output depends only on the significant tokens and the comments, plus
//! one bit per comment: whether a newline precedes it. The pipeline is a gate
//! (no syntax errors), comment attachment ([`trivia`]), tree to doc IR
//! ([`build`]), group widths ([`measure`]), layout ([`print`]) and a
//! self-check that re-parses the output ([`normalize`]). Every pass is
//! iterative.

mod build;
mod check;
mod clauses;
mod imports;
mod measure;
mod normalize;
mod parens;
mod print;
mod trivia;

#[cfg(test)]
mod tests;

pub use check::check_file;
pub use imports::import_key;

use crate::diag::{Diagnostic, Severity};
use crate::syntax_kind::SyntaxKind;
use crate::token::{Punct, Token, TokenKind};
use crate::tree::{Child, Tree};
use crate::{Parsed, Root, parse_root};
use std::collections::HashSet;

/// The line width.
pub const WIDTH: usize = 100;

/// Why a source text was not formatted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FmtError {
    /// The source has syntax errors; these are its diagnostics.
    Syntax(Vec<Diagnostic>),
    /// The formatter produced output that fails its self-check. This is a
    /// formatter bug, never a property of the input, so it is not a
    /// `Diagnostic`.
    Internal(String),
}

/// A layout mode: a group prints flat (on one line) or broken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Flat,
    Broken,
}

/// The doc IR: a flat sequence in which nesting is given by matched
/// open and close markers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Doc {
    Text(String),
    Space,
    /// A space when flat, a newline when broken.
    Line,
    /// Nothing when flat, a newline when broken.
    SoftLine,
    HardLine,
    /// A newline and one empty line.
    BlankLine,
    /// The newline after a trailing comment, at continuation indent (+2)
    /// unless another line break follows and sets the indent.
    CommentBreak,
    /// Printed only when the innermost group is broken.
    IfBroken(&'static str),
    /// One empty line, only when the innermost group is broken (F-1).
    BlankIfBroken,
    /// A trailing comment, printed before the next newline.
    LineSuffix(String),
    GroupOpen,
    /// Ends the measured extent of the open group; its mode lasts until
    /// `GroupClose` (a trailing lambda's head, F-20).
    GroupHeadClose,
    GroupClose,
    /// Indents by two columns when the innermost group is broken.
    IndentOpen,
    IndentClose,
    /// Forces a mode for a region: `Broken` is the trailing-lambda `Reset`,
    /// `Flat` holds an interpolation on one line (E0003).
    ModeOpen(Mode),
    ModeClose,
    /// One run of a `"""` block's content (F-24). Its lines are printed at
    /// an absolute indent: four columns right of the line that holds the
    /// opening delimiter, plus each line's indent relative to the
    /// indentation the content lines share.
    Block(BlockPart),
}

/// A run of block content between the delimiters and placeholders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BlockPart {
    /// The first run of the literal: the printer fixes the block's base
    /// indent here.
    pub(crate) first: bool,
    /// Text that continues the current line (after a placeholder).
    pub(crate) head: String,
    pub(crate) lines: Vec<BlockLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BlockLine {
    Blank,
    /// `rel` columns right of the indentation the content lines share,
    /// then `text`. The last one is followed by the closing `"""`.
    Content {
        rel: usize,
        text: String,
    },
}

/// Formats a whole source file.
pub fn format(src: &str) -> Result<String, FmtError> {
    let parsed = parse_root(src, Root::File);
    format_parsed(src, &parsed, Root::File)
}

/// Formats `src`, already parsed as `root`. Returns `Syntax` when the parse
/// has errors (a broken tree is never printed), and `Internal` when the
/// output fails the self-check.
pub fn format_parsed(src: &str, parsed: &Parsed, root: Root) -> Result<String, FmtError> {
    if has_errors(parsed) {
        return Err(FmtError::Syntax(parsed.diagnostics.clone()));
    }
    if let Some(ordered) = clauses::reorder(src, parsed) {
        // The reordered source has its clauses in order, so this recursion
        // is one level deep.
        let again = parse_root(&ordered, root);
        if has_errors(&again) {
            return Err(FmtError::Internal(
                "reordering clauses broke the parse".to_string(),
            ));
        }
        return format_parsed(&ordered, &again, root);
    }
    let trivia = trivia::attach(&parsed.tokens);
    let docs = build::build(src, parsed, trivia);
    let sizes = measure::measure(&docs);
    let out = print::print(&docs, &sizes);
    normalize::self_check(src, parsed, &out, root)?;
    Ok(out)
}

pub(crate) fn has_errors(parsed: &Parsed) -> bool {
    parsed
        .diagnostics
        .iter()
        .any(|d| d.severity == Severity::Error)
}

/// What the formatter drops, so that the builder and the self-check agree.
/// For a declaration written `-> ()` (F-25): the `->` and the `()` tokens,
/// and the `()` node. A declaration with no `->` already returns `()`; a
/// function type keeps it, and so does a lambda, whose result is otherwise
/// inferred. A comment inside keeps it too. For a field pattern that binds
/// the field's own name, `total: total`: the label, the `:` and the
/// `FieldPat` node, leaving the bare `total` (spec section 7). For a
/// function or closure body that is only `return x`: the `return` token,
/// and the `ReturnStmt` in `returns`, which prints and compares as the
/// `ExprStmt` `x` (spec section 7, "Function results").
pub(crate) struct UnitResults {
    pub(crate) tokens: HashSet<u32>,
    pub(crate) nodes: HashSet<u32>,
    pub(crate) returns: HashSet<u32>,
}

pub(crate) fn unit_results(src: &str, tree: &Tree, tokens: &[Token]) -> UnitResults {
    let mut out = UnitResults {
        tokens: HashSet::new(),
        nodes: HashSet::new(),
        returns: HashSet::new(),
    };
    let len = u32::try_from(tree.len()).unwrap_or(u32::MAX);
    for n in 0..len {
        if tree.kind(n) == Some(SyntaxKind::FieldPat) {
            field_shorthand(src, tree, tokens, n, &mut out);
            continue;
        }
        if matches!(tree.kind(n), Some(SyntaxKind::FnDecl | SyntaxKind::Lambda)) {
            lone_return(tree, tokens, n, &mut out);
        }
        if !matches!(
            tree.kind(n),
            Some(SyntaxKind::FnDecl | SyntaxKind::FnSig | SyntaxKind::ForeignDecl)
        ) {
            continue;
        }
        let kids = tree.children(n);
        let arrow = kids.iter().position(|c| {
            matches!(c, Child::Token(t) if tokens.get(*t as usize)
                .is_some_and(|k| k.kind == TokenKind::Punct(Punct::Arrow)))
        });
        let Some(a) = arrow else { continue };
        let Some(&Child::Token(at)) = kids.get(a) else {
            continue;
        };
        // The result type is the next node; line breaks and comments may sit
        // before it (a comment there is caught by `quiet` below).
        let Some(result) = kids.iter().skip(a + 1).find_map(|c| match c {
            Child::Node(m) => Some(*m),
            Child::Token(_) => None,
        }) else {
            continue;
        };
        // `-> (())` is `-> ()` once its redundant parentheses go (F-9), so
        // look through them: the builder and the self-check must agree.
        let mut nodes = Vec::new();
        let mut inner = Vec::new();
        let mut at_node = result;
        let unit = loop {
            nodes.push(at_node);
            let mut next = None;
            for c in tree.children(at_node) {
                match c {
                    Child::Token(t) => inner.push(*t),
                    Child::Node(m) => next = Some(*m),
                }
            }
            match (tree.kind(at_node), next) {
                (Some(SyntaxKind::UnitType), _) => break true,
                (Some(SyntaxKind::ParenType), Some(m)) => at_node = m,
                _ => break false,
            }
        };
        if !unit {
            continue;
        }
        let last = inner.iter().copied().max().unwrap_or(at);
        let quiet = (at..=last).all(|t| {
            tokens
                .get(t as usize)
                .is_some_and(|k| !matches!(k.kind, TokenKind::Comment | TokenKind::DocComment))
        });
        if quiet {
            out.tokens.insert(at);
            out.tokens.extend(inner);
            out.nodes.extend(nodes);
        }
    }
    out
}

/// `total: total` with nothing else between: drop the label, the `:` and
/// the `FieldPat` node, keeping the `BindPat`.
fn field_shorthand(src: &str, tree: &Tree, tokens: &[Token], n: u32, out: &mut UnitResults) {
    let text = |t: u32| {
        tokens
            .get(t as usize)
            .and_then(|k| src.get(k.span.range()))
            .unwrap_or_default()
    };
    let kind = |t: u32| tokens.get(t as usize).map(|k| k.kind);
    // Line breaks between the parts are layout, as the self-check reads it.
    let kids: Vec<&Child> = tree
        .children(n)
        .iter()
        .filter(|c| !matches!(c, Child::Token(t) if kind(*t) == Some(TokenKind::Newline)))
        .collect();
    let [Child::Token(label), Child::Token(colon), Child::Node(bind)] = kids.as_slice() else {
        return;
    };
    let [Child::Token(name)] = tree.children(*bind) else {
        return;
    };
    if tree.kind(*bind) == Some(SyntaxKind::BindPat)
        && kind(*label) == Some(TokenKind::Lower)
        && kind(*colon) == Some(TokenKind::Punct(Punct::Colon))
        && kind(*name) == Some(TokenKind::Lower)
        && text(*label) == text(*name)
    {
        out.tokens.insert(*label);
        out.tokens.insert(*colon);
        out.nodes.insert(n);
    }
}

/// The body of `FnDecl` or `Lambda` `n` is `{ return x }`: drop the
/// `return`. Only a body: in an `if` branch or a `match` arm, `return`
/// leaves the enclosing function, and the bare value would not.
fn lone_return(tree: &Tree, tokens: &[Token], n: u32, out: &mut UnitResults) {
    let node_kids = |m: u32| {
        tree.children(m).iter().filter_map(|c| match c {
            Child::Node(k) => Some(*k),
            Child::Token(_) => None,
        })
    };
    let Some(body) = tree.children(n).iter().rev().find_map(|c| match c {
        Child::Node(k) if tree.kind(*k) == Some(SyntaxKind::Block) => Some(*k),
        _ => None,
    }) else {
        return;
    };
    let mut entries = node_kids(body);
    let (Some(stmt), None) = (entries.next(), entries.next()) else {
        return;
    };
    if tree.kind(stmt) != Some(SyntaxKind::ReturnStmt) {
        return;
    }
    let Some(&Child::Token(kw)) = tree.children(stmt).first() else {
        return;
    };
    let is_return = tokens
        .get(kw as usize)
        .is_some_and(|t| t.kind == TokenKind::Keyword(crate::token::Keyword::Return));
    if !is_return {
        return;
    }
    if node_kids(stmt).next().is_some() {
        out.tokens.insert(kw);
        out.returns.insert(stmt);
    } else if !has_comment(tree, tokens, body) {
        // `{ return }` is `{}`. A comment in the body keeps it: nothing
        // would be left to hold the comment.
        out.tokens.insert(kw);
        out.nodes.insert(stmt);
    }
}

/// Whether a plain comment starts inside node `n`, as the builder's
/// `has_comment` reads it.
fn has_comment(tree: &Tree, tokens: &[Token], n: u32) -> bool {
    let Some(span) = tree.node(n).map(|d| d.span) else {
        return false;
    };
    tokens.iter().any(|t| {
        t.kind == TokenKind::Comment && t.span.start >= span.start && t.span.start < span.end
    })
}
