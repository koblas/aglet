//! The formatter (spec section 14: `agl fmt` and E0010; design note
//! `docs/design/003-formatter.md`).
//!
//! The output depends only on the significant tokens and the comments, plus
//! one bit per comment: whether a newline precedes it. The pipeline is a gate
//! (no syntax errors), comment attachment ([`trivia`]), tree to doc IR
//! ([`build`]), group widths ([`measure`]), layout ([`print`]) and a
//! self-check that re-parses the output ([`normalize`]), then the bodies of
//! doc-comment examples ([`examples`]). Every pass is iterative.

mod build;
mod check;
mod clauses;
mod examples;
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
use crate::token::{Keyword, Punct, Token, TokenKind};
use crate::tree::{Child, Tree};
use crate::{Parsed, Root, parse_root};
use std::collections::{HashMap, HashSet};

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
/// output fails the self-check. At roots `File` and `Items`, the bodies of
/// doc-comment examples are formatted too ([`examples`]).
pub fn format_parsed(src: &str, parsed: &Parsed, root: Root) -> Result<String, FmtError> {
    let examples = matches!(root, Root::File | Root::Items);
    format_at(src, parsed, root, WIDTH, examples)
}

/// [`format_parsed`] at line width `width`, with the example pass when
/// `examples`. An example body is formatted without it, so the pass never
/// nests.
pub(crate) fn format_at(
    src: &str,
    parsed: &Parsed,
    root: Root,
    width: usize,
    examples: bool,
) -> Result<String, FmtError> {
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
        return format_at(&ordered, &again, root, width, examples);
    }
    let trivia = trivia::attach(&parsed.tokens);
    let docs = build::build(src, parsed, trivia);
    let sizes = measure::measure(&docs);
    let out = print::print(&docs, &sizes, width);
    let again = normalize::self_check(src, parsed, &out, root)?;
    if examples {
        return examples::format_examples(src, parsed, &out, &again);
    }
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
/// `ExprStmt` `x` (spec section 7, "Function results"). For `while true`:
/// the `while` token in `renames`, printed as `for`, the `true` literal
/// dropped, and the loop in `loops`, which compares as a `LoopStmt` (spec
/// section 7, "A loop with no condition").
pub(crate) struct UnitResults {
    pub(crate) tokens: HashSet<u32>,
    pub(crate) nodes: HashSet<u32>,
    pub(crate) returns: HashSet<u32>,
    pub(crate) loops: HashSet<u32>,
    pub(crate) renames: HashMap<u32, &'static str>,
    /// For each dropped final `return`: its tokens, and the `}` that takes
    /// their comments. For each dropped `-> ()` before a clause or a body:
    /// its `->`, and the clause's or body's first token.
    pub(crate) ends: Vec<(Vec<u32>, u32)>,
}

pub(crate) fn unit_results(src: &str, tree: &Tree, tokens: &[Token]) -> UnitResults {
    let mut out = UnitResults {
        tokens: HashSet::new(),
        nodes: HashSet::new(),
        returns: HashSet::new(),
        loops: HashSet::new(),
        renames: HashMap::new(),
        ends: Vec::new(),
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
        if tree.kind(n) == Some(SyntaxKind::WhileStmt) {
            while_true(tree, tokens, n, &mut out);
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
            // Comments before a dropped `->` go to the first clause or the
            // body's `{`, which print them at the header's continuation
            // indent (FMT-1).
            if let Some(brace) = next_start(tree, tokens, kids, result) {
                out.ends.push((vec![at], brace));
            }
            out.tokens.insert(at);
            out.tokens.extend(inner);
            out.nodes.extend(nodes);
        }
    }
    out
}

/// The first token of the clause or body that follows a declaration's
/// result node `result`: a clause keyword or the body's `{`.
fn next_start(tree: &Tree, tokens: &[Token], kids: &[Child], result: u32) -> Option<u32> {
    let mut after = kids
        .iter()
        .skip_while(|c| **c != Child::Node(result))
        .skip(1)
        .filter_map(|c| match c {
            Child::Node(m) => Some(*m),
            Child::Token(_) => None,
        });
    let next = after.next()?;
    if !matches!(
        tree.kind(next),
        Some(SyntaxKind::Block | SyntaxKind::Clause)
    ) {
        return None;
    }
    tree.children(next).iter().find_map(|c| match c {
        Child::Token(t)
            if tokens
                .get(*t as usize)
                .is_some_and(|k| !matches!(k.kind, TokenKind::Newline | TokenKind::Comment)) =>
        {
            Some(*t)
        }
        _ => None,
    })
}

/// `while true { … }` prints as `for { … }`: the condition is the literal
/// `true` itself. A parenthesised `true` is E0044, and a comment cannot sit
/// between `while` and `true`, so neither reaches here.
fn while_true(tree: &Tree, tokens: &[Token], n: u32, out: &mut UnitResults) {
    let kind = |t: u32| tokens.get(t as usize).map(|k| k.kind);
    // A label's two tokens come first.
    let mut kids = tree.children(n).iter().filter(|c| {
        !matches!(c, Child::Token(t) if matches!(
            kind(*t),
            Some(TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment)
        ))
    });
    if crate::loops::label_of(tree, tokens, n).is_some() {
        kids.nth(1);
    }
    let (Some(Child::Token(kw)), Some(Child::Node(cond))) = (kids.next(), kids.next()) else {
        return;
    };
    if kind(*kw) == Some(TokenKind::Keyword(Keyword::While))
        && let [Child::Token(lit)] = tree.children(*cond)
        && kind(*lit) == Some(TokenKind::Keyword(Keyword::True))
    {
        out.renames.insert(*kw, "for");
        out.tokens.insert(*lit);
        out.nodes.insert(*cond);
        out.loops.insert(n);
    }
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

/// Drops a redundant `return` at the end of the body of `FnDecl` or
/// `Lambda` `n` (spec section 7, "Function results"):
/// - the body is only `return x`: the `return`, so it prints `{ x }`;
/// - the body ends in `return` or `return ()`: the whole statement, as a
///   `()` result needs no `return`. Its comments move to the body's `}`.
///
/// Only a body: in an `if` branch or a `match` arm, `return` leaves the
/// enclosing function, and the bare value would not.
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
    let Some(close) = tree.children(body).iter().rev().find_map(|c| match c {
        Child::Token(t)
            if tokens
                .get(*t as usize)
                .is_some_and(|k| k.kind == TokenKind::Punct(Punct::RBrace)) =>
        {
            Some(*t)
        }
        _ => None,
    }) else {
        return;
    };
    let entries: Vec<u32> = node_kids(body).collect();
    // The trailing run of `return` and `return ()`, so a re-parse finds
    // none left to drop. A comment inside a value keeps its statement.
    let mut kept = entries.len();
    while let Some(&stmt) = kept.checked_sub(1).and_then(|k| entries.get(k)) {
        let Some((kw, chain, unit)) = return_parts(tree, tokens, stmt) else {
            break;
        };
        if !unit || chain.iter().any(|&v| comment_in(tree, tokens, v)) {
            break;
        }
        let mut dropped = vec![kw];
        for &v in &chain {
            for c in tree.children(v) {
                if let Child::Token(t) = c {
                    dropped.push(*t);
                }
            }
        }
        out.tokens.extend(dropped.iter().copied());
        out.nodes.insert(stmt);
        out.nodes.extend(chain);
        out.ends.push((dropped, close));
        kept -= 1;
    }
    // What is left is only `return x`: print `{ x }`.
    if kept == 1
        && let Some(&stmt) = entries.first()
        && let Some((kw, _, false)) = return_parts(tree, tokens, stmt)
    {
        out.tokens.insert(kw);
        out.returns.insert(stmt);
    }
}

/// For a `return` statement: its keyword, its value through redundant
/// parentheses (`return (())` is `return ()`), and whether it returns `()`.
fn return_parts(tree: &Tree, tokens: &[Token], stmt: u32) -> Option<(u32, Vec<u32>, bool)> {
    if tree.kind(stmt) != Some(SyntaxKind::ReturnStmt) {
        return None;
    }
    let Some(&Child::Token(kw)) = tree.children(stmt).first() else {
        return None;
    };
    let is_return = tokens
        .get(kw as usize)
        .is_some_and(|t| t.kind == TokenKind::Keyword(crate::token::Keyword::Return));
    if !is_return {
        return None;
    }
    let first_node = |m: u32| {
        tree.children(m).iter().find_map(|c| match c {
            Child::Node(k) => Some(*k),
            Child::Token(_) => None,
        })
    };
    let mut chain = Vec::new();
    let mut at = first_node(stmt);
    while let Some(v) = at {
        chain.push(v);
        at = match tree.kind(v) {
            Some(SyntaxKind::ParenExpr) => first_node(v),
            _ => None,
        };
    }
    let unit = match chain.last() {
        None => true,
        Some(&v) => tree.kind(v) == Some(SyntaxKind::UnitExpr),
    };
    Some((kw, chain, unit))
}

/// Whether a plain comment starts inside node `n`.
fn comment_in(tree: &Tree, tokens: &[Token], n: u32) -> bool {
    let Some(span) = tree.node(n).map(|d| d.span) else {
        return false;
    };
    tokens.iter().any(|t| {
        t.kind == TokenKind::Comment && t.span.start >= span.start && t.span.start < span.end
    })
}
