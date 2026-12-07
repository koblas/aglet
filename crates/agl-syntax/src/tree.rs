//! The lossless concrete syntax tree: a flat arena built after parsing.
//!
//! The parser emits only significant tokens. [`build`] adds every other token
//! (comments, newlines the parser did not consume, doc comments it did not
//! attach, lexer error tokens) as trivia. A trivia token goes into the
//! deepest node that contains both its nearest significant neighbours, and
//! into the root when it lies before the first or after the last of them.
//!
//! No code walks the tree recursively: [`Tree::preorder`] and the JSON
//! dumper use an explicit stack, so a deep tree cannot overflow the stack.

use crate::span::{SourceFile, Span};
use crate::syntax_kind::SyntaxKind;
use crate::token::{Token, TokenKind};
use std::fmt::Write as _;

/// A child of a node: an index into the token list, or into the node list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Child {
    Token(u32),
    Node(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeData {
    pub kind: SyntaxKind,
    /// From the node's first significant token to its last. Trivia never
    /// widens it. An empty node has an empty span where it would start.
    pub span: Span,
    first_child: u32,
    len: u32,
    /// How many of the first children are trivia tokens (newlines,
    /// comments, doc comments): a documented item's doc lines.
    lead: u32,
}

/// Nodes are numbered in preorder; node 0 is the root.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    nodes: Vec<NodeData>,
    children: Vec<Child>,
}

/// One step of a preorder walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkEvent {
    Enter(u32),
    Token(u32),
    Leave(u32),
}

impl Tree {
    /// The root, or `None` for a tree with no nodes.
    pub fn root(&self) -> Option<u32> {
        if self.nodes.is_empty() { None } else { Some(0) }
    }

    pub fn node(&self, n: u32) -> Option<&NodeData> {
        self.nodes.get(n as usize)
    }

    pub fn kind(&self, n: u32) -> Option<SyntaxKind> {
        self.node(n).map(|d| d.kind)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The children of `n`, or none when `n` is not a node.
    pub fn children(&self, n: u32) -> &[Child] {
        self.node(n)
            .and_then(|d| {
                let start = d.first_child as usize;
                self.children.get(start..start + d.len as usize)
            })
            .unwrap_or_default()
    }

    /// The children of `n` after its leading trivia tokens: what a reader
    /// that skips trivia wants, in time independent of a doc comment's
    /// length.
    pub fn children_past_lead(&self, n: u32) -> &[Child] {
        let all = self.children(n);
        let lead = self.node(n).map_or(0, |d| d.lead as usize);
        all.get(lead..).unwrap_or_default()
    }

    /// Every node and token, in source order, with an explicit stack.
    pub fn preorder(&self) -> Preorder<'_> {
        Preorder {
            tree: self,
            stack: Vec::new(),
            started: false,
            first: None,
        }
    }

    /// Every node and token of the subtree at `n`, `n` included, in
    /// source order, with an explicit stack. Empty when `n` does not exist.
    pub fn preorder_from(&self, n: u32) -> Preorder<'_> {
        let exists = self.node(n).is_some();
        Preorder {
            tree: self,
            stack: Vec::new(),
            started: !exists,
            first: exists.then_some(n),
        }
    }

    /// Token indices in tree order.
    pub fn token_indices(&self) -> Vec<u32> {
        self.preorder()
            .filter_map(|e| match e {
                WalkEvent::Token(t) => Some(t),
                _ => None,
            })
            .collect()
    }

    /// An indented dump for people: one line per node and token, two
    /// spaces per level, walked with an explicit stack.
    pub fn to_text(&self, file: &SourceFile, tokens: &[Token]) -> String {
        let mut out = String::new();
        let mut depth = 0usize;
        for ev in self.preorder() {
            match ev {
                WalkEvent::Enter(n) => {
                    indent(&mut out, depth);
                    let name = self.kind(n).map_or("?", SyntaxKind::name);
                    let at = self
                        .node(n)
                        .map(|d| file.line_col(d.span.start))
                        .map_or_else(String::new, |p| format!(" @{}:{}", p.line, p.col));
                    let _ = writeln!(out, "{name}{at}");
                    depth += 1;
                }
                WalkEvent::Token(t) => {
                    indent(&mut out, depth);
                    match tokens.get(t as usize) {
                        Some(tok) => {
                            let text = format!("{:?}", file.slice(tok.span));
                            let _ = writeln!(out, "{} {text}", tok.kind.name());
                        }
                        None => out.push_str("?\n"),
                    }
                }
                WalkEvent::Leave(_) => depth = depth.saturating_sub(1),
            }
        }
        out
    }

    /// The `tree.json` form: a node is `["Kind", ...children]` and a token
    /// is `"kind text"`. A node with no child nodes fits on one line.
    pub fn to_json(&self, file: &SourceFile, tokens: &[Token]) -> String {
        let mut out = String::new();
        // Per open node: whether it is written over several lines, and how
        // many children it has written so far.
        let mut open: Vec<(bool, usize)> = Vec::new();
        for ev in self.preorder() {
            match ev {
                WalkEvent::Enter(n) => {
                    separator(&mut out, &mut open);
                    let multi = self.children(n).iter().any(|c| matches!(c, Child::Node(_)));
                    let name = self.kind(n).map_or("?", SyntaxKind::name);
                    let _ = write!(out, "[\"{name}\"");
                    open.push((multi, 0));
                }
                WalkEvent::Token(t) => {
                    separator(&mut out, &mut open);
                    let text = match tokens.get(t as usize) {
                        Some(tok) => format!("{} {}", tok.kind.name(), file.slice(tok.span)),
                        None => "?".to_string(),
                    };
                    out.push_str(&serde_json::to_string(&text).unwrap_or_default());
                }
                WalkEvent::Leave(_) => {
                    if let Some((multi, _)) = open.pop()
                        && multi
                    {
                        out.push('\n');
                        indent(&mut out, open.len());
                    }
                    out.push(']');
                }
            }
        }
        out.push('\n');
        out
    }
}

/// The deepest indent a dump writes. Deeper levels share it, so a long
/// chain such as `a+a+a…` dumps in linear space.
const MAX_INDENT: usize = 64;

fn indent(out: &mut String, depth: usize) {
    for _ in 0..depth.min(MAX_INDENT) {
        out.push_str("  ");
    }
}

/// Writes what goes before the next child of the innermost open node.
fn separator(out: &mut String, open: &mut [(bool, usize)]) {
    let depth = open.len();
    if let Some((multi, count)) = open.last_mut() {
        *count += 1;
        out.push(',');
        if *multi {
            out.push('\n');
            indent(out, depth);
        } else {
            out.push(' ');
        }
    }
}

pub struct Preorder<'a> {
    tree: &'a Tree,
    /// Open nodes, each with the position of its next child.
    stack: Vec<(u32, usize)>,
    started: bool,
    /// The subtree root, when not the tree's.
    first: Option<u32>,
}

impl Iterator for Preorder<'_> {
    type Item = WalkEvent;

    fn next(&mut self) -> Option<WalkEvent> {
        if !self.started {
            self.started = true;
            let root = match self.first {
                Some(n) => n,
                None => self.tree.root()?,
            };
            self.stack.push((root, 0));
            return Some(WalkEvent::Enter(root));
        }
        let (node, pos) = self.stack.last_mut()?;
        let node = *node;
        match self.tree.children(node).get(*pos).copied() {
            Some(child) => {
                *pos += 1;
                match child {
                    Child::Token(t) => Some(WalkEvent::Token(t)),
                    Child::Node(n) => {
                        self.stack.push((n, 0));
                        Some(WalkEvent::Enter(n))
                    }
                }
            }
            None => {
                self.stack.pop();
                Some(WalkEvent::Leave(node))
            }
        }
    }
}

/// The parser's output after forward parents are resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuildEvent {
    Open(SyntaxKind),
    Tok(u32),
    Close,
}

struct OpenNode {
    idx: u32,
    child_start: usize,
    first: Option<u32>,
    last: Option<u32>,
}

struct Builder<'a> {
    tokens: &'a [Token],
    tree: Tree,
    stack: Vec<OpenNode>,
    pending: Vec<Child>,
    /// The next raw token not yet in the tree.
    next_raw: usize,
    /// Where an empty node starts: the end of the last token placed.
    last_end: u32,
}

/// Builds the tree from the parser's events and the full token list.
///
/// Total: it never panics, it opens an `Error` root when the events have
/// none, it keeps the root open until the end, and it closes every node left
/// open. Event tokens must be in increasing order; one that is not is added
/// as trivia would be, never twice.
pub(crate) fn build(events: &[BuildEvent], tokens: &[Token]) -> Tree {
    let mut b = Builder {
        tokens,
        tree: Tree::default(),
        stack: Vec::new(),
        pending: Vec::new(),
        next_raw: 0,
        last_end: 0,
    };
    if !matches!(events.first(), Some(BuildEvent::Open(_))) {
        b.open(SyntaxKind::Error);
    }
    let mut i = 0;
    while i < events.len() {
        // The run of opens and closes up to the next token, and that token.
        let mut j = i;
        while matches!(events.get(j), Some(BuildEvent::Open(_) | BuildEvent::Close)) {
            j += 1;
        }
        let run = events.get(i..j).unwrap_or_default();
        let tok = match events.get(j) {
            Some(BuildEvent::Tok(t)) => Some(*t as usize),
            _ => None,
        };
        b.run(run, tok);
        if let Some(t) = tok {
            b.token(t);
        }
        i = j + 1;
    }
    if events.is_empty() {
        b.run(&[], None);
    }
    while !b.stack.is_empty() {
        b.close();
    }
    b.tree
}

impl Builder<'_> {
    /// Replays `run`, placing the trivia before `tok` (or before the end of
    /// input) where the depth first reaches its minimum over the run.
    fn run(&mut self, run: &[BuildEvent], tok: Option<usize>) {
        let end = tok.unwrap_or(self.tokens.len());
        let has_trivia = (self.next_raw..end).any(|k| self.is_trivia(k));
        let d0 = self.stack.len();
        let mut d = d0;
        let mut min = d0;
        for ev in run {
            match ev {
                BuildEvent::Open(_) => d += 1,
                // The root stays open until the end.
                BuildEvent::Close => d = d.saturating_sub(1).max(1),
                BuildEvent::Tok(_) => {}
            }
            min = min.min(d);
        }
        let target = min.max(1);
        let mut placed = !has_trivia;
        if !placed && self.stack.len() == target {
            self.trivia(end);
            placed = true;
        }
        for ev in run {
            match ev {
                BuildEvent::Open(k) => self.open(*k),
                BuildEvent::Close => {
                    if self.stack.len() > 1 {
                        self.close();
                    }
                }
                BuildEvent::Tok(_) => {}
            }
            if !placed && self.stack.len() == target {
                self.trivia(end);
                placed = true;
            }
        }
        if !placed {
            self.trivia(end);
        }
    }

    fn is_trivia(&self, k: usize) -> bool {
        self.tokens.get(k).is_some_and(|t| t.kind != TokenKind::Eof)
    }

    /// Places every raw token before `end` as trivia in the innermost node.
    fn trivia(&mut self, end: usize) {
        while self.next_raw < end {
            let k = self.next_raw;
            self.next_raw += 1;
            if self.is_trivia(k) {
                self.pending.push(Child::Token(k as u32));
            }
        }
    }

    fn token(&mut self, t: usize) {
        if t < self.next_raw || t >= self.tokens.len() {
            return;
        }
        self.trivia(t);
        self.next_raw = t + 1;
        if let Some(tok) = self.tokens.get(t) {
            self.last_end = tok.span.end;
        }
        self.pending.push(Child::Token(t as u32));
        if let Some(top) = self.stack.last_mut() {
            top.first.get_or_insert(t as u32);
            top.last = Some(t as u32);
        }
    }

    fn open(&mut self, kind: SyntaxKind) {
        let idx = u32::try_from(self.tree.nodes.len()).unwrap_or(u32::MAX);
        if !self.stack.is_empty() {
            self.pending.push(Child::Node(idx));
        }
        self.tree.nodes.push(NodeData {
            kind,
            span: Span::default(),
            first_child: 0,
            len: 0,
            lead: 0,
        });
        self.stack.push(OpenNode {
            idx,
            child_start: self.pending.len(),
            first: None,
            last: None,
        });
    }

    fn close(&mut self) {
        let Some(n) = self.stack.pop() else { return };
        let start = n.child_start.min(self.pending.len());
        let first_child = u32::try_from(self.tree.children.len()).unwrap_or(u32::MAX);
        let before = self.tree.children.len();
        self.tree.children.extend(self.pending.drain(start..));
        let len = u32::try_from(self.tree.children.len() - before).unwrap_or(u32::MAX);
        let lead = self
            .tree
            .children
            .get(before..)
            .unwrap_or_default()
            .iter()
            .take_while(|c| match c {
                Child::Token(t) => self.tokens.get(*t as usize).is_some_and(|k| {
                    matches!(
                        k.kind,
                        TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
                    )
                }),
                Child::Node(_) => false,
            })
            .count();
        let lead = u32::try_from(lead).unwrap_or(0);
        let span_of = |t: Option<u32>| t.and_then(|t| self.tokens.get(t as usize)).map(|t| t.span);
        let span = match (span_of(n.first), span_of(n.last)) {
            (Some(a), Some(b)) => Span {
                start: a.start,
                end: b.end,
            },
            _ => Span {
                start: self.last_end,
                end: self.last_end,
            },
        };
        if let Some(d) = self.tree.nodes.get_mut(n.idx as usize) {
            d.first_child = first_child;
            d.len = len;
            d.lead = lead;
            d.span = span;
        }
        if let Some(parent) = self.stack.last_mut() {
            if parent.first.is_none() {
                parent.first = n.first;
            }
            if n.last.is_some() {
                parent.last = n.last;
            }
        }
    }
}
