//! What a doc-comment example is (DOC-SPEC 2, the doc comment row; DOC-SPEC
//! 12, "Tests"; designs `037-doc-examples-and-forall.md` and
//! `428-doc-example-formatting.md`). The checker and the formatter both read
//! examples through this module, so they cannot disagree on one.
//!
//! A fence opened by a `///` line that is exactly ```` ``` ````, trailing
//! white space aside (F-30), holds an example. A fence with an info string
//! is prose, and its closing ```` ``` ```` pairs with it. A fence left open
//! runs to the comment's end.

use crate::syntax_kind::SyntaxKind;
use crate::token::TokenKind;
use crate::tree::{Child, WalkEvent};
use crate::{Parsed, Root, parse_root};

/// What a fence line opens or closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fence {
    Bare,
    Tagged,
}

/// The fence line `rest` (a doc line after `///` and one space) is, if any.
pub fn fence(rest: &str) -> Option<Fence> {
    let tail = rest.strip_prefix("```")?;
    Some(if tail.trim_end().is_empty() {
        Fence::Bare
    } else {
        Fence::Tagged
    })
}

/// A doc comment line: its line (from 0), the byte its code starts at in
/// that line, and that code.
#[derive(Clone, Copy, Debug)]
pub struct DocLine<'a> {
    pub line: usize,
    pub at: usize,
    pub rest: &'a str,
}

/// An example's opening line, closing line (`None` when left open) and
/// body lines, each with the byte its code starts at.
pub type Fenced = (usize, Option<usize>, Vec<(usize, usize)>);

/// The examples of one doc comment, in order. Prose and tagged fences give
/// none.
pub fn fences(lines: &[DocLine<'_>]) -> Vec<Fenced> {
    enum State {
        Prose,
        Example(usize, Vec<(usize, usize)>),
        Tagged,
    }
    let mut out = Vec::new();
    let mut state = State::Prose;
    for l in lines {
        let f = fence(l.rest);
        state = match (state, f) {
            (State::Prose, Some(Fence::Bare)) => State::Example(l.line, Vec::new()),
            (State::Prose, Some(Fence::Tagged)) => State::Tagged,
            (State::Prose, None) => State::Prose,
            (State::Example(open, body), Some(Fence::Bare)) => {
                out.push((open, Some(l.line), body));
                State::Prose
            }
            (State::Example(open, mut body), _) => {
                body.push((l.line, l.at));
                State::Example(open, body)
            }
            (State::Tagged, Some(Fence::Bare)) => State::Prose,
            (State::Tagged, _) => State::Tagged,
        };
    }
    if let State::Example(open, body) = state {
        out.push((open, None, body));
    }
    out
}

/// The body of the example of `lines` opened on line `open` and closed on
/// `close` (`None` when left open), whose doc body lines `fences` found
/// in `body`: its last line, and each line of its run between the fences
/// with the byte its text starts at. The checker and the formatter both
/// read a body through this rule (ruling #444):
/// - a `///` line: after `///` and one optional space (as `body` holds it);
/// - a plain `//` line between them: from its first character that is not
///   a space, so it is a code comment of the body;
/// - a line of white space, or a `///` line with only white space after
///   it: empty, at the line's end.
///
/// `None` when any other line (a block comment) is inside the run.
pub fn example_body(
    lines: &[&str],
    open: usize,
    close: Option<usize>,
    body: &[(usize, usize)],
) -> Option<(usize, Vec<(usize, usize)>)> {
    let last = close.or(body.last().map(|b| b.0)).unwrap_or(open);
    let end = close.unwrap_or(last + 1);
    let mut doc = body.iter().peekable();
    let mut out = Vec::with_capacity(body.len());
    for l in open + 1..end {
        let line = lines.get(l)?;
        let at = match doc.next_if(|b| b.0 == l) {
            Some(&(_, at)) => at,
            None => {
                let at = line.len() - line.trim_start().len();
                if !(line.trim().is_empty() || line.get(at..)?.starts_with("//")) {
                    return None;
                }
                at
            }
        };
        let blank = line.get(at..).is_none_or(|t| t.trim().is_empty());
        out.push((l, if blank { line.len() } else { at }));
    }
    Some((last, out))
}

/// The text of a body `example_body` gave, one line per body line.
pub fn body_text(lines: &[&str], body: &[(usize, usize)]) -> String {
    body.iter()
        .map(|&(l, at)| lines.get(l).and_then(|s| s.get(at..)).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The byte offset of each line's start.
pub fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

/// The `DocComment` tokens of each documented node of `parsed`, in
/// preorder. A doc comment's tokens are the node's own children, so a `//`
/// line between two of them does not split it.
pub fn doc_groups(parsed: &Parsed) -> Vec<(u32, Vec<u32>)> {
    let mut groups: Vec<(u32, Vec<u32>)> = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    for ev in parsed.tree.preorder() {
        match ev {
            WalkEvent::Enter(n) => stack.push(n),
            WalkEvent::Leave(_) => {
                stack.pop();
            }
            WalkEvent::Token(t) => {
                let is_doc = parsed
                    .tokens
                    .get(t as usize)
                    .is_some_and(|k| k.kind == TokenKind::DocComment);
                let Some(&n) = stack.last() else { continue };
                if !is_doc {
                    continue;
                }
                match groups.last_mut() {
                    Some((m, toks)) if *m == n => toks.push(t),
                    _ => groups.push((n, vec![t])),
                }
            }
        }
    }
    groups
}

/// The lines of doc tokens `toks` of `src`, parsed as `parsed`, with
/// `starts` its line starts.
pub fn doc_lines<'a>(
    src: &'a str,
    parsed: &Parsed,
    starts: &[usize],
    toks: &[u32],
) -> Vec<DocLine<'a>> {
    let line_of = |off: usize| starts.partition_point(|&s| s <= off).saturating_sub(1);
    toks.iter()
        .filter_map(|&t| {
            let span = parsed.tokens.get(t as usize)?.span;
            let text = src.get(span.range())?;
            let start = span.start as usize;
            let line = line_of(start);
            let after = text.strip_prefix("///")?;
            let rest = after.strip_prefix(' ').unwrap_or(after);
            let skipped = text.len() - rest.len();
            let at = start - starts.get(line).copied().unwrap_or(0) + skipped;
            Some(DocLine { line, at, rest })
        })
        .collect()
}

/// The header of the wrapper an example body is parsed and formatted in.
pub(crate) const WRAPPER: &str = "fn test_example(t: Test) {";
const WRAPPER_NAME: &str = "test_example";

/// `body` as the only item of a file: the body of a test function whose
/// header has a line of its own, as does its closing `}`.
pub(crate) fn wrapped(body: &str) -> String {
    format!("module m\n{WRAPPER}\n{body}\n}}\n")
}

/// Whether example body `body` stands alone: it parses as statements, and
/// inside its test function it parses to that one function, from its
/// header's line to its `}`'s. A body that closes its wrapper and opens
/// items of its own does not.
pub fn example_parses(body: &str) -> bool {
    if !parse_root(body, Root::Stmts).diagnostics.is_empty() {
        return false;
    }
    let text = wrapped(body);
    let parsed = parse_root(&text, Root::File);
    // `module m`, the header, each body line, then the `}`.
    let close = body.split('\n').count() + 2;
    parsed.diagnostics.is_empty() && shaped(&parsed, &text, &[(WRAPPER_NAME, 1, close)])
}

/// Whether `parsed`, the parse of `text`, holds exactly the test functions
/// `wrappers` past its `module` and `import` lines, each given as its name,
/// its header's line and its `}`'s line (from 0). An example that closed
/// its wrapper early, or opened items of its own, breaks this.
pub fn shaped(parsed: &Parsed, text: &str, wrappers: &[(&str, usize, usize)]) -> bool {
    let starts = line_starts(text);
    let line_of = |off: u32| {
        starts
            .partition_point(|&s| s <= off as usize)
            .saturating_sub(1)
    };
    let tree = &parsed.tree;
    let Some(root) = tree.root() else {
        return false;
    };
    let name = |n: u32| {
        tree.children_past_lead(n).iter().find_map(|c| match c {
            Child::Token(t) => parsed
                .tokens
                .get(*t as usize)
                .filter(|k| k.kind == TokenKind::Lower)
                .and_then(|k| text.get(k.span.range())),
            Child::Node(_) => None,
        })
    };
    let items: Vec<u32> = tree
        .children(root)
        .iter()
        .filter_map(|c| match c {
            Child::Node(n)
                if !matches!(
                    tree.kind(*n),
                    Some(SyntaxKind::ModuleDecl | SyntaxKind::ImportDecl)
                ) =>
            {
                Some(*n)
            }
            _ => None,
        })
        .collect();
    items.len() == wrappers.len()
        && items
            .iter()
            .zip(wrappers)
            .all(|(&n, &(wrapper, open, close))| {
                tree.node(n).is_some_and(|d| {
                    d.kind == SyntaxKind::FnDecl
                        && name(n) == Some(wrapper)
                        && line_of(d.span.start) == open
                        && line_of(d.span.end.saturating_sub(1).max(d.span.start)) == close
                })
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(lines: &[&str]) -> Vec<(usize, Option<usize>, Vec<usize>)> {
        let ls: Vec<DocLine<'_>> = lines
            .iter()
            .enumerate()
            .map(|(line, rest)| DocLine { line, at: 4, rest })
            .collect();
        fences(&ls)
            .into_iter()
            .map(|(o, c, b)| (o, c, b.into_iter().map(|(l, _)| l).collect()))
            .collect()
    }

    #[test]
    fn a_bare_fence_holds_an_example() {
        let got = doc(&["Doubles.", "```", "t.equal(1, want: 1)", "```", "After."]);
        assert_eq!(got, vec![(1, Some(3), vec![2])]);
    }

    #[test]
    fn a_tagged_fence_is_prose_and_pairs_with_its_close() {
        let got = doc(&[
            "```text", "not code", "```", "```agl", "x", "```", "```", "y", "```",
        ]);
        assert_eq!(got, vec![(6, Some(8), vec![7])]);
    }

    #[test]
    fn an_unclosed_fence_runs_to_the_end() {
        let got = doc(&["```", "a", "b"]);
        assert_eq!(got, vec![(0, None, vec![1, 2])]);
    }

    #[test]
    fn a_fence_with_trailing_text_is_tagged_and_trailing_space_is_not_text() {
        assert_eq!(fence("```"), Some(Fence::Bare));
        assert_eq!(fence("```   "), Some(Fence::Bare));
        assert_eq!(fence("``` x"), Some(Fence::Tagged));
        assert_eq!(fence("``"), None);
        assert_eq!(fence("text ```"), None);
    }

    #[test]
    fn a_plain_comment_does_not_split_a_doc_comment() {
        let src = "module m\n\n/// a\n// b\n/// c\nfn f() {}\n";
        let parsed = parse_root(src, Root::File);
        let groups = doc_groups(&parsed);
        assert_eq!(groups.len(), 1);
        let starts = line_starts(src);
        let lines = doc_lines(src, &parsed, &starts, &groups[0].1);
        let got: Vec<(usize, &str)> = lines.iter().map(|l| (l.line, l.rest)).collect();
        assert_eq!(got, vec![(2, "a"), (4, "c")]);
    }

    #[test]
    fn a_body_stands_alone_or_not() {
        assert!(example_parses("let x = 1\nt.equal(x, want: 1)"));
        assert!(example_parses(""));
        assert!(!example_parses("t.equal(1, want: )"));
        assert!(!example_parses("}\nfn test_x(t: Test) {"));
    }
}
