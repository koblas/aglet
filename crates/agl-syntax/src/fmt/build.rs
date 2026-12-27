//! Tree to doc IR (design 003, pipeline step 3).
//!
//! One preorder walk with an explicit stack of frames. Each node gets a
//! [`Layout`] when it is entered ([`Builder::layout_for`]); its tokens go
//! through [`Builder::token`] and its child nodes through
//! [`Builder::before_child`], both of which dispatch on the layout. A node
//! with no rule of its own is [`Layout::Generic`]: its tokens are printed
//! with the spacing of [`space_between`] and no line breaks, so a break can
//! never land where P-3 does not continue a line.
//!
//! Comments come from [`Trivia`]: a token's leading comments print on their
//! own lines before it, and its trailing comments wait in `suffix`: a `,`,
//! `;` or closing marker that follows the token is printed before them
//! (`b, // y`), and anything else first gets a line break after them.

use super::imports;
use super::parens;
use super::trivia::{Trivia, significant};
use super::{BlockLine, BlockPart, Doc, Mode};
use crate::Parsed;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, Token, TokenKind};
use crate::tree::{Child, Tree, WalkEvent};
use std::collections::HashMap;

pub(super) fn build(src: &str, parsed: &Parsed, trivia: Trivia) -> Vec<Doc> {
    let mut b = Builder::new(src, &parsed.tokens, &parsed.tree, trivia);
    b.run();
    b.docs
}

/// How a node lays out its tokens and children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    /// `File`, `ItemList`, `StmtList`.
    Root,
    /// Tokens joined by [`space_between`].
    Generic,
    /// A comma list between `open` and `close`, after any prefix tokens.
    List {
        open: Punct,
        close: Punct,
        /// `Line` for record braces (`{ a: T }`), else `SoftLine`.
        spaced: bool,
    },
    /// `{ … }` around items: impl and interface members, or match arms.
    Braced { blank: bool },
    /// A block. `flat` when it may print on one line; `group` when it is
    /// its own group (an `if` chain's blocks share the chain's group).
    /// `head` for the body of a call's last-argument lambda (F-20): the
    /// argument list's group is measured only up to its `{`.
    Block { flat: bool, group: bool, head: bool },
    /// A `FnDecl` header: `fn` to the return type, then clauses (F-17).
    FnDecl,
    /// `= | A | B`, one variant per line when broken (F-6).
    SumDef,
    /// A union type, `A | B`: a break before each `|` when it does not fit.
    Union,
    /// An `if`, `else if` chain: one group when `root` (F-3).
    If { root: bool, small: bool },
    /// A `BinExpr`. The `root` of a chain of one level holds its group and
    /// indent; the others are transparent (F-7).
    Binary { root: bool },
    /// A postfix node (`FieldExpr`, `CallExpr`, `TryExpr`). `root` when it
    /// holds the group and indent of a method chain (F-5).
    Postfix { root: bool },
    /// A lambda: its header, `fn` to `{`, is one group (F-17).
    Lambda,
    /// A redundant paren node: its `(` and `)` are not printed (F-9).
    Dropped,
    /// A paren node kept because it holds a comment: broken, with its
    /// content indented and `)` on its own line.
    Paren,
}

/// Where a list or braced frame is: before its opener, inside, or after
/// its closer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Before,
    Inside,
    After,
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    node: u32,
    kind: SyntaxKind,
    layout: Layout,
    /// Index of the next child of `node` in the walk.
    pos: usize,
    phase: Phase,
    /// Children counted by the layout: statements, members, list elements.
    count: u32,
    /// FnDecl or lambda: the header group is open.
    header: bool,
    /// FnDecl or lambda: the `->` indent is open.
    arrow: bool,
    /// FnDecl: inside the clauses.
    clauses: bool,
    /// Variant: its `|` is printed.
    pipe: bool,
    /// SumDef: some variant has fields, so it always breaks (F-6).
    fields: bool,
}

/// The last significant token printed, for spacing.
#[derive(Clone, Copy, Debug)]
struct Prev {
    kind: TokenKind,
    parent: SyntaxKind,
    /// A prefix `-` or `!`.
    prefix: bool,
}

/// Facts about the tree that layout rules query in O(1).
struct TreeInfo {
    /// One past the last node of each node's subtree (nodes are numbered
    /// in preorder).
    subtree_end: Vec<u32>,
    /// `blocks[k]`: how many `Block` nodes precede node `k`.
    blocks: Vec<u32>,
    /// `lambdas[k]`: how many `Lambda` nodes precede node `k`.
    lambdas: Vec<u32>,
    /// Byte offsets of plain comments, sorted.
    comments: Vec<u32>,
}

impl TreeInfo {
    fn new(tree: &Tree, tokens: &[Token]) -> TreeInfo {
        let n = tree.len();
        let mut subtree_end = vec![0u32; n];
        let mut blocks = vec![0u32; n + 1];
        let mut lambdas = vec![0u32; n + 1];
        let mut count = 0u32;
        let mut lams = 0u32;
        let mut seen = 0u32;
        for ev in tree.preorder() {
            match ev {
                WalkEvent::Enter(k) => {
                    seen += 1;
                    if tree.kind(k) == Some(SyntaxKind::Block) {
                        count += 1;
                    }
                    if tree.kind(k) == Some(SyntaxKind::Lambda) {
                        lams += 1;
                    }
                    if let Some(b) = blocks.get_mut(k as usize + 1) {
                        *b = count;
                    }
                    if let Some(l) = lambdas.get_mut(k as usize + 1) {
                        *l = lams;
                    }
                }
                WalkEvent::Leave(k) => {
                    if let Some(e) = subtree_end.get_mut(k as usize) {
                        *e = seen;
                    }
                }
                WalkEvent::Token(_) => {}
            }
        }
        let comments = tokens
            .iter()
            .filter(|t| t.kind == TokenKind::Comment)
            .map(|t| t.span.start)
            .collect();
        TreeInfo {
            subtree_end,
            blocks,
            lambdas,
            comments,
        }
    }

    /// How many nodes counted by `prefix` lie in the subtree of `n`, `n`
    /// included.
    fn count_in(&self, prefix: &[u32], n: u32) -> u32 {
        let end = self.subtree_end.get(n as usize).copied().unwrap_or(n);
        let hi = prefix.get(end as usize).copied().unwrap_or(0);
        let lo = prefix.get(n as usize).copied().unwrap_or(0);
        hi.saturating_sub(lo)
    }

    /// How many `Block` nodes lie in the subtree of `n`, `n` included.
    fn blocks_in(&self, n: u32) -> u32 {
        self.count_in(&self.blocks, n)
    }

    /// How many `Lambda` nodes lie in the subtree of `n`, `n` included.
    fn lambdas_in(&self, n: u32) -> u32 {
        self.count_in(&self.lambdas, n)
    }

    /// Whether a plain comment starts in `start..end`.
    fn comment_in(&self, start: u32, end: u32) -> bool {
        let i = self.comments.partition_point(|&c| c < start);
        self.comments.get(i).is_some_and(|&c| c < end)
    }
}

struct Builder<'a> {
    src: &'a str,
    tokens: &'a [Token],
    tree: &'a Tree,
    trivia: Trivia,
    info: TreeInfo,
    docs: Vec<Doc>,
    /// Trailing comments waiting for the next line break.
    suffix: Vec<String>,
    prev: Option<Prev>,
    /// A space or line break was emitted since the last text.
    gap: bool,
    frames: Vec<Frame>,
    /// A node whose subtree the walk skips (an import already printed).
    skip: Option<u32>,
    /// `dropped[n]`: node `n` is a redundant paren (F-9).
    dropped: Vec<bool>,
    /// The method segments (`FieldExpr`s) of broken-able chains that start
    /// a new line, mapped to whether the break is forced (F-5).
    breaks: HashMap<u32, bool>,
    /// Each `StrPart` of a `"""` block (F-24): whether it is the block's
    /// first run, and the indentation the block's content lines share.
    /// Found in one pass over the tokens.
    blocks: HashMap<u32, (bool, usize)>,
    /// `-> ()` on a declaration, which is not printed (F-25). Its tokens
    /// are dropped one by one, so their comments are kept.
    unit: super::UnitResults,
    imports_done: bool,
    /// How many interpolations the walk is inside. There every line break
    /// prints flat (E0003): a hard line becomes a `Line`, and a chain break
    /// nothing.
    interp: u32,
    /// The token whose leading comments keep single blank lines (F-1), and
    /// how. Only that token's `leading` call reads it; a value never read is
    /// overwritten by the next statement, so it cannot match a later token.
    blanks: Option<(u32, Blanks)>,
}

/// Where a single source blank line survives around a token's leading
/// comments (F-1).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Blanks {
    /// The token starts a statement or item: between its comments, and
    /// between the last comment and the token.
    Stmt,
    /// The token is a block's `}` after a statement: before and between its
    /// comments, never before the `}` itself.
    Close,
    /// Only between the comments: a `}` in a block with no statement, or
    /// the first import.
    Between,
}

impl<'a> Builder<'a> {
    fn new(src: &'a str, tokens: &'a [Token], tree: &'a Tree, trivia: Trivia) -> Self {
        let info = TreeInfo::new(tree, tokens);
        let dropped = parens::redundant(tree, tokens, |n| {
            tree.node(n)
                .is_some_and(|d| info.comment_in(d.span.start, d.span.end))
        });
        let unit = super::unit_results(src, tree, tokens);
        let mut trivia = trivia;
        for (from, to) in &unit.ends {
            trivia.move_before(from, *to);
        }
        Builder {
            src,
            tokens,
            tree,
            trivia,
            info,
            dropped,
            breaks: HashMap::new(),
            blocks: block_runs(src, tokens),
            unit,
            docs: Vec::new(),
            suffix: Vec::new(),
            prev: None,
            gap: true,
            frames: Vec::new(),
            skip: None,
            imports_done: false,
            interp: 0,
            blanks: None,
        }
    }

    fn run(&mut self) {
        let tree = self.tree;
        for ev in tree.preorder() {
            if let Some(s) = self.skip {
                if ev == WalkEvent::Leave(s) {
                    self.skip = None;
                }
                continue;
            }
            match ev {
                WalkEvent::Enter(n) => self.enter(n),
                WalkEvent::Token(t) => self.token(t),
                WalkEvent::Leave(_) => self.leave(),
            }
        }
        self.finish();
    }

    // ---- emitting -------------------------------------------------------

    /// Pushes a doc. Closing markers and `IfBroken` keep pending trailing
    /// comments waiting; anything else flushes them first.
    fn push(&mut self, d: Doc) {
        let d = match d {
            Doc::HardLine | Doc::BlankLine if self.interp > 0 => Doc::Line,
            d => d,
        };
        let holds = matches!(
            d,
            Doc::GroupClose
                | Doc::GroupHeadClose
                | Doc::IndentClose
                | Doc::IfBroken(_)
                | Doc::ModeClose
        );
        if !holds {
            self.flush_suffix();
        }
        if matches!(
            d,
            Doc::Space | Doc::Line | Doc::SoftLine | Doc::HardLine | Doc::BlankLine
        ) {
            self.gap = true;
        }
        self.docs.push(d);
    }

    /// Emits the pending trailing comments, then a line break: a trailing
    /// comment moves past a following `,` or `;` (which never flush it), and
    /// past nothing else. The break is legal, because the source had a
    /// newline right after the comment.
    fn flush_suffix(&mut self) {
        if self.suffix.is_empty() {
            return;
        }
        for c in std::mem::take(&mut self.suffix) {
            self.docs.push(Doc::LineSuffix(c));
        }
        self.docs.push(Doc::CommentBreak);
        self.gap = true;
    }

    fn slice(&self, t: &Token) -> &'a str {
        self.src
            .get(t.span.start as usize..t.span.end as usize)
            .unwrap_or("")
    }

    fn comment_text(&self, c: u32) -> String {
        self.tokens
            .get(c as usize)
            .map(|t| self.slice(t).trim_end().to_string())
            .unwrap_or_default()
    }

    /// Prints the leading comments of `t`, each on its own line, keeping a
    /// single source blank line where `self.blanks` allows (F-1).
    fn leading(&mut self, t: u32) {
        let mode = match self.blanks {
            Some((at, m)) if at == t => {
                self.blanks = None;
                Some(m)
            }
            _ => None,
        };
        let cs = self.trivia.take_leading(t);
        if cs.is_empty() {
            return;
        }
        for (i, &c) in cs.iter().enumerate() {
            let blank = match mode {
                Some(Blanks::Close) => self.trivia.blank(c),
                Some(Blanks::Stmt | Blanks::Between) => i > 0 && self.trivia.blank(c),
                None => false,
            };
            self.push(if blank { Doc::BlankLine } else { Doc::HardLine });
            let text = self.comment_text(c);
            self.push(Doc::Text(text));
        }
        let blank = mode == Some(Blanks::Stmt) && self.trivia.blank(t);
        self.push(if blank { Doc::BlankLine } else { Doc::HardLine });
    }

    /// Marks the first token of child `n` as a statement start (F-1) and
    /// says whether a blank line comes before the child in the source.
    fn stmt_start(&mut self, n: Option<u32>) -> bool {
        let Some(t) = n.and_then(|n| self.first_token(n)) else {
            return false;
        };
        self.blanks = Some((t, Blanks::Stmt));
        let first = self.trivia.first_leading(t).unwrap_or(t);
        self.trivia.blank(first)
    }

    fn parent_kind(&self) -> SyntaxKind {
        self.frames.last().map_or(SyntaxKind::Error, |f| f.kind)
    }

    /// Prints token `t` with its comments, in the current frame.
    fn emit(&mut self, t: u32) {
        let parent = self.parent_kind();
        self.emit_in(t, parent);
    }

    fn emit_in(&mut self, t: u32, parent: SyntaxKind) {
        let Some(tok) = self.tokens.get(t as usize) else {
            return;
        };
        self.leading(t);
        let doc = match self.block_part(t) {
            Some(part) => Doc::Block(part),
            None => Doc::Text(canonical(tok.kind, self.slice(tok))),
        };
        self.text_doc(tok.kind, parent, doc);
        for c in self.trivia.take_trailing(t) {
            let text = self.comment_text(c);
            self.suffix.push(text);
        }
    }

    /// Prints text standing for a token of `kind`, spaced after the
    /// previous token.
    fn text(&mut self, kind: TokenKind, parent: SyntaxKind, text: String) {
        self.text_doc(kind, parent, Doc::Text(text));
    }

    /// The block content in token `t`, when it is a `StrPart` of a `"""`
    /// block (F-24). Each line after a line break is blank, or content at
    /// an indent relative to the indentation the content lines share.
    fn block_part(&self, t: u32) -> Option<BlockPart> {
        let &(first, old) = self.blocks.get(&t)?;
        let tok = self.tokens.get(t as usize)?;
        let raw = self.slice(tok);
        let mut segments = raw.split('\n');
        let head = segments.next().unwrap_or_default();
        let segments: Vec<&str> = segments.collect();
        let n = segments.len();
        let lines = segments
            .iter()
            .enumerate()
            .map(|(i, seg)| {
                let trailing = i + 1 == n;
                let spaces = seg.len() - seg.trim_start_matches(' ').len();
                if spaces == seg.len() && !trailing {
                    BlockLine::Blank
                } else {
                    BlockLine::Content {
                        rel: spaces.saturating_sub(old),
                        text: unicode_escapes(seg.get(spaces..).unwrap_or_default()),
                    }
                }
            })
            .collect();
        Some(BlockPart {
            first,
            // The opening line holds only spaces after the delimiter.
            head: if first {
                String::new()
            } else {
                unicode_escapes(head)
            },
            lines,
        })
    }

    fn text_doc(&mut self, kind: TokenKind, parent: SyntaxKind, doc: Doc) {
        let prefix = match kind {
            TokenKind::Punct(Punct::Bang) => true,
            TokenKind::Punct(Punct::Minus) => match parent {
                SyntaxKind::PrefixExpr => true,
                SyntaxKind::BinExpr => false,
                _ => !self.prev.is_some_and(ends_operand),
            },
            _ => false,
        };
        let next = Prev {
            kind,
            parent,
            prefix,
        };
        if !matches!(kind, TokenKind::Punct(Punct::Comma | Punct::Semi)) {
            self.flush_suffix();
        }
        if !self.gap
            && let Some(p) = self.prev
            && space_between(p, next)
        {
            self.push(Doc::Space);
        }
        self.docs.push(doc);
        self.gap = false;
        self.prev = Some(next);
    }

    /// Drops token `t` (a trailing comma) but keeps its comments.
    fn drop_token(&mut self, t: u32) {
        self.leading(t);
        for c in self.trivia.take_trailing(t) {
            let text = self.comment_text(c);
            self.suffix.push(text);
        }
    }

    /// Opens a group before token `t`, printing `t`'s leading comments
    /// first so they do not break the group.
    fn group_before(&mut self, t: Option<u32>) {
        if let Some(t) = t {
            self.leading(t);
        }
        self.push(Doc::GroupOpen);
    }

    /// The first significant token in the subtree of `n`.
    fn first_token(&self, n: u32) -> Option<u32> {
        let mut at = n;
        loop {
            match self.sig_children(at).next()? {
                Child::Token(t) => return Some(t),
                Child::Node(m) => at = m,
            }
        }
    }

    /// Prints the pending trailing comments after the first on their own
    /// lines at continuation indent (+2), where a second pass, reading
    /// them as leading comments of the next token, puts them too.
    fn extra_comments(&mut self) {
        if self.suffix.len() < 2 {
            return;
        }
        let extra = self.suffix.split_off(1);
        self.push(Doc::IndentOpen);
        for c in extra {
            self.push(Doc::HardLine);
            self.push(Doc::Text(c));
        }
        self.push(Doc::IndentClose);
    }

    /// Before the `}` of an empty body: a trailing comment on its `{`
    /// ends the line, and `}` starts the next at the outer indent (F-26),
    /// not at the continuation indent `CommentBreak` would give it.
    fn close_after_comment(&mut self) {
        let broke = self
            .docs
            .iter()
            .rev()
            .take_while(|d| !matches!(d, Doc::Text(_)))
            .any(|d| matches!(d, Doc::CommentBreak));
        if broke || !self.suffix.is_empty() {
            self.push(Doc::HardLine);
        }
    }

    /// Prints a closer: its leading comments inside the indent, then the
    /// indent's end, `line`, and the closer.
    fn closer(&mut self, t: u32, line: Option<Doc>) {
        self.leading(t);
        self.push(Doc::IndentClose);
        if let Some(l) = line {
            self.push(l);
        }
        self.emit(t);
    }

    // ---- tree queries ---------------------------------------------------

    fn token_kind(&self, t: u32) -> Option<TokenKind> {
        self.tokens.get(t as usize).map(|t| t.kind)
    }

    fn is_punct(&self, t: u32, p: Punct) -> bool {
        self.token_kind(t) == Some(TokenKind::Punct(p))
    }

    /// The significant children of `n`: nodes, and tokens other than
    /// newlines and plain comments.
    fn sig_children(&self, n: u32) -> impl Iterator<Item = Child> + '_ {
        self.tree.children(n).iter().copied().filter(|c| match c {
            Child::Node(_) => true,
            Child::Token(t) => self.token_kind(*t).is_some_and(significant),
        })
    }

    fn child_nodes(&self, n: u32) -> impl Iterator<Item = u32> + '_ {
        self.tree.children(n).iter().filter_map(|c| match c {
            Child::Node(m) => Some(*m),
            Child::Token(_) => None,
        })
    }

    /// The next significant child of the innermost frame after the one just
    /// walked.
    fn next_sibling(&self) -> Option<Child> {
        let f = self.frames.last()?;
        self.tree
            .children(f.node)
            .get(f.pos..)?
            .iter()
            .copied()
            .find(|c| match c {
                Child::Node(m) => !self.empty_return(*m),
                Child::Token(t) => self.token_kind(*t).is_some_and(significant),
            })
    }

    /// Whether `n` is a body's final `return` or `return ()`, which is
    /// dropped.
    fn empty_return(&self, n: u32) -> bool {
        self.unit.nodes.contains(&n) && self.tree.kind(n) == Some(SyntaxKind::ReturnStmt)
    }

    fn next_is_punct(&self, p: Punct) -> bool {
        matches!(self.next_sibling(), Some(Child::Token(t)) if self.is_punct(t, p))
    }

    fn has_comment(&self, n: u32) -> bool {
        self.tree
            .node(n)
            .is_some_and(|d| self.info.comment_in(d.span.start, d.span.end))
    }

    /// The statements of block `n`.
    fn statements(&self, n: u32) -> Vec<u32> {
        self.child_nodes(n)
            .filter(|&s| !self.empty_return(s))
            .collect()
    }

    /// A `fn`, `law`, `test` or `bench` body prints on one line only when
    /// its one statement is an atom (F-3).
    fn atom_body(&self, n: u32) -> bool {
        let stmts = self.statements(n);
        let [s] = stmts.as_slice() else { return false };
        if self.tree.kind(*s) != Some(SyntaxKind::ExprStmt) || self.has_comment(n) {
            return false;
        }
        let parts: Vec<Child> = self
            .sig_children(*s)
            .filter(|c| !matches!(c, Child::Token(t) if self.unit.tokens.contains(t)))
            .collect();
        matches!(
            parts.as_slice(),
            [Child::Node(e)] if super::is_atom(self.tree.kind(self.unparen(*e)))
        )
    }

    fn is_dropped(&self, n: u32) -> bool {
        self.dropped.get(n as usize).copied().unwrap_or(false)
    }

    /// `n`, or the node inside it when `n` is a redundant paren.
    fn unparen(&self, n: u32) -> u32 {
        let mut at = n;
        while self.is_dropped(at) {
            match self.child_nodes(at).next() {
                Some(c) => at = c,
                None => break,
            }
        }
        at
    }

    /// Whether `child` is the first child node of `n`: a binary left
    /// operand or a postfix receiver.
    fn is_first(&self, n: u32, child: u32) -> bool {
        self.child_nodes(n).next() == Some(child)
    }

    /// The innermost frame below index `below` that is not a redundant
    /// paren, its index, and the node under it on the path to `node`. A
    /// redundant paren is invisible to layout, as it is to the re-parse.
    fn logical_parent(&self, below: usize, node: u32) -> Option<(usize, Frame, u32)> {
        let mut child = node;
        for (i, f) in self.frames.get(..below)?.iter().enumerate().rev() {
            if f.layout == Layout::Dropped {
                child = f.node;
                continue;
            }
            return Some((i, *f, child));
        }
        None
    }

    /// Whether node `n` of a left-recursive chain kind continues the chain
    /// of its parent: it is the parent's first operand and `same` holds for
    /// the parent. Such a node is transparent (design 003, step 4).
    fn continues_chain(&self, n: u32, same: impl Fn(&Self, Frame) -> bool) -> bool {
        self.logical_parent(self.frames.len(), n)
            .is_some_and(|(_, p, child)| same(self, p) && self.is_first(p.node, child))
    }

    /// Records the line breaks of the postfix chain rooted at `root` (F-5).
    /// A segment is a `.name`, called or not. With two or more method calls
    /// and a lambda in an argument after the receiver, each call after the
    /// first starts a line, always. Otherwise, with two or more segments,
    /// each segment after the first starts a line when the chain does not
    /// fit. Returns whether the chain has a group of its own.
    fn chain_breaks(&mut self, root: u32) -> bool {
        // Outermost first, with whether each is the callee of a call.
        let mut segments: Vec<(u32, bool)> = Vec::new();
        let mut called = None;
        let mut at = root;
        loop {
            match self.tree.kind(at) {
                Some(SyntaxKind::CallExpr) => {
                    called = self.child_nodes(at).next().map(|c| self.unparen(c));
                }
                Some(SyntaxKind::FieldExpr) => segments.push((at, called == Some(at))),
                Some(SyntaxKind::TryExpr) => {}
                Some(SyntaxKind::ParenExpr) if self.is_dropped(at) => {}
                _ => break,
            }
            match self.child_nodes(at).next() {
                Some(c) => at = c,
                None => break,
            }
        }
        let calls: Vec<u32> = segments
            .iter()
            .filter_map(|&(s, call)| call.then_some(s))
            .collect();
        if let [later @ .., first] = calls.as_slice() {
            // A lambda in the receiver, before the first call, does not
            // force the breaks.
            let receiver = self
                .child_nodes(*first)
                .next()
                .map_or(0, |r| self.info.lambdas_in(r));
            if !later.is_empty() && self.info.lambdas_in(root) > receiver {
                for &s in later {
                    self.breaks.insert(s, true);
                }
                return true;
            }
        }
        let Some((_, later)) = segments.split_last() else {
            return false;
        };
        if later.is_empty() {
            return false;
        }
        for &(s, _) in later {
            self.breaks.insert(s, false);
        }
        true
    }

    /// A lambda, branch or match-arm block with one statement that holds no
    /// block and no comment (F-3).
    fn small(&self, n: u32) -> bool {
        let stmts = self.statements(n);
        let [s] = stmts.as_slice() else { return false };
        self.info.blocks_in(*s) == 0 && !self.has_comment(n)
    }

    /// Whether the root `if` `n` is used as a statement: its parent, through
    /// dropped parens and a postfix `?`, is an `ExprStmt` (F-22).
    fn statement_if(&self, n: u32) -> bool {
        let mut below = self.frames.len();
        let mut node = n;
        while let Some((i, p, _)) = self.logical_parent(below, node) {
            match p.kind {
                SyntaxKind::ExprStmt => return true,
                SyntaxKind::TryExpr => {
                    below = i;
                    node = p.node;
                }
                _ => return false,
            }
        }
        false
    }

    /// Whether a sum has a variant with fields, so it always breaks (F-6).
    fn sum_has_fields(&self, n: u32) -> bool {
        self.child_nodes(n).any(|v| {
            self.tree.kind(v) == Some(SyntaxKind::Variant)
                && self.tree.children(v).iter().any(|c| match c {
                    Child::Token(t) => self.is_punct(*t, Punct::LParen),
                    Child::Node(_) => false,
                })
        })
    }

    /// Whether every branch of the `if` chain rooted at `n` is small.
    fn chain_small(&self, n: u32) -> bool {
        let mut at = Some(n);
        while let Some(m) = at.take() {
            for c in self.child_nodes(m) {
                match self.tree.kind(c) {
                    Some(SyntaxKind::Block) => {
                        if !self.small(c) {
                            return false;
                        }
                    }
                    Some(SyntaxKind::IfExpr) => at = Some(c),
                    _ => {}
                }
            }
        }
        true
    }

    // ---- the walk -------------------------------------------------------

    fn layout_for(&self, n: u32, kind: SyntaxKind) -> Layout {
        use SyntaxKind as K;
        let paren = Layout::List {
            open: Punct::LParen,
            close: Punct::RParen,
            spaced: false,
        };
        let parent = self.frames.last().map(|f| (f.kind, f.layout));
        match kind {
            K::File | K::ItemList | K::StmtList => Layout::Root,
            K::ParamList
            | K::LamParamList
            | K::ArgList
            | K::TupleExpr
            | K::TuplePat
            | K::SubPatList
            | K::TupleType
            | K::Variant
            | K::FnType
            | K::Attribute => paren,
            K::TypeParams | K::TypeArgs => Layout::List {
                open: Punct::Lt,
                close: Punct::Gt,
                spaced: false,
            },
            K::ListExpr => Layout::List {
                open: Punct::LBracket,
                close: Punct::RBracket,
                spaced: false,
            },
            K::RecordDef => Layout::List {
                open: Punct::LBrace,
                close: Punct::RBrace,
                spaced: true,
            },
            K::InterfaceDecl => Layout::Braced { blank: true },
            K::MatchExpr | K::SelectExpr => Layout::Braced { blank: false },
            K::FnDecl => Layout::FnDecl,
            K::Lambda => Layout::Lambda,
            K::SumDef => Layout::SumDef,
            K::UnionType => Layout::Union,
            K::ParenExpr | K::ParenType if self.is_dropped(n) => Layout::Dropped,
            K::ParenExpr | K::ParenType if self.has_comment(n) => Layout::Paren,
            K::BinExpr => {
                let lvl = parens::level(self.tree, self.tokens, n);
                Layout::Binary {
                    root: !self.continues_chain(n, |b, p| {
                        p.kind == K::BinExpr && parens::level(b.tree, b.tokens, p.node) == lvl
                    }),
                }
            }
            K::FieldExpr | K::CallExpr | K::TryExpr => Layout::Postfix {
                root: !self.continues_chain(n, |_, p| {
                    matches!(p.kind, K::FieldExpr | K::CallExpr | K::TryExpr)
                }),
            },
            K::IfExpr => match parent {
                Some((K::IfExpr, Layout::If { small, .. }))
                    if self
                        .prev
                        .is_some_and(|p| p.kind == TokenKind::Keyword(Keyword::Else)) =>
                {
                    Layout::If { root: false, small }
                }
                // An `if` used as a statement, through dropped parens,
                // always breaks; only one used as a value may sit on one
                // line (F-22).
                _ if self.statement_if(n) => Layout::If {
                    root: true,
                    small: false,
                },
                _ => Layout::If {
                    root: true,
                    small: self.chain_small(n),
                },
            },
            K::Block => match parent {
                Some((K::FnDecl | K::LawDecl | K::BenchDecl, _)) => Layout::Block {
                    flat: self.atom_body(n),
                    group: true,
                    head: false,
                },
                Some((K::Lambda, _)) => Layout::Block {
                    flat: self.small(n),
                    group: true,
                    head: self.interp == 0 && self.trailing_lambda(),
                },
                Some((K::MatchArm | K::SelectArm | K::SelectElse, _)) => Layout::Block {
                    flat: false,
                    group: true,
                    head: false,
                },
                Some((K::IfExpr, Layout::If { small, .. })) => Layout::Block {
                    flat: small,
                    group: false,
                    head: false,
                },
                _ => Layout::Block {
                    flat: false,
                    group: true,
                    head: false,
                },
            },
            _ => Layout::Generic,
        }
    }

    fn enter(&mut self, n: u32) {
        let kind = self.tree.kind(n).unwrap_or(SyntaxKind::Error);
        if let Some(f) = self.frames.last_mut() {
            f.pos += 1;
        }
        if kind == SyntaxKind::ImportDecl
            && self.frames.last().is_some_and(|f| f.layout == Layout::Root)
        {
            self.imports();
            self.skip = Some(n);
            return;
        }
        if self.empty_return(n) {
            // `{ return }` prints as `{}`.
            self.skip = Some(n);
            return;
        }
        self.before_child(kind, Some(n));
        let mut layout = self.layout_for(n, kind);
        if layout == (Layout::Postfix { root: true }) {
            layout = Layout::Postfix {
                root: self.chain_breaks(n),
            };
        }
        match layout {
            Layout::SumDef
            | Layout::Union
            | Layout::Binary { root: true }
            | Layout::Postfix { root: true } => {
                self.group_before(self.first_token(n));
                self.push(Doc::IndentOpen);
            }
            Layout::If { root: true, .. } => self.group_before(self.first_token(n)),
            _ => {}
        }
        if kind == SyntaxKind::Interp {
            self.push(Doc::ModeOpen(Mode::Flat));
            self.interp += 1;
        }
        self.frames.push(Frame {
            node: n,
            kind,
            layout,
            pos: 0,
            phase: Phase::Before,
            count: 0,
            header: false,
            arrow: false,
            clauses: false,
            pipe: false,
            fields: layout == Layout::SumDef && self.sum_has_fields(n),
        });
    }

    /// Separators the innermost frame prints before a child node.
    fn before_child(&mut self, kind: SyntaxKind, n: Option<u32>) {
        let Some(f) = self.frames.last().copied() else {
            return;
        };
        // An attribute is its own line above the declaration (`leave`), so
        // the declaration's layout starts after it.
        if kind == SyntaxKind::Attribute {
            return;
        }
        match f.layout {
            Layout::Root => {
                let blank = self.stmt_start(n);
                if f.count > 0 {
                    let sep = if f.kind == SyntaxKind::StmtList && !blank {
                        Doc::HardLine
                    } else {
                        Doc::BlankLine
                    };
                    self.push(sep);
                }
            }
            Layout::Braced { blank } if f.phase == Phase::Inside => {
                let kept = self.stmt_start(n);
                let sep = if f.count > 0 && (blank || kept) {
                    Doc::BlankLine
                } else {
                    Doc::HardLine
                };
                self.push(sep);
            }
            Layout::Block { .. } if f.phase == Phase::Inside => {
                let blank = self.stmt_start(n);
                if f.count > 0 {
                    self.push(if blank { Doc::BlankLine } else { Doc::HardLine });
                }
            }
            Layout::SumDef => {
                self.push(if f.fields { Doc::HardLine } else { Doc::Line });
            }
            Layout::FnDecl => self.fn_child(f, kind),
            // A record's invariant: its own line, indented once as a
            // function's clause is; `leave` closes the indent.
            Layout::Generic if f.kind == SyntaxKind::TypeDecl && kind == SyntaxKind::Clause => {
                self.push(Doc::IndentOpen);
                self.push(Doc::HardLine);
            }
            Layout::Lambda if kind == SyntaxKind::Block => {
                if f.arrow {
                    self.push(Doc::IndentClose);
                    if let Some(top) = self.frames.last_mut() {
                        top.arrow = false;
                    }
                }
                self.push(Doc::Line);
            }
            _ => {}
        }
        if let Some(f) = self.frames.last_mut() {
            f.count += 1;
        }
    }

    /// A `FnDecl`'s clauses and body (F-17): the header group ends at the
    /// first clause, or holds the line before `{` and ends after it.
    fn fn_child(&mut self, f: Frame, kind: SyntaxKind) {
        let mut f = f;
        match kind {
            SyntaxKind::Clause => {
                if !f.clauses {
                    if f.arrow {
                        self.push(Doc::IndentClose);
                        f.arrow = false;
                    }
                    if f.header {
                        self.push(Doc::GroupClose);
                        f.header = false;
                    }
                    self.push(Doc::IndentOpen);
                    f.clauses = true;
                }
                self.push(Doc::HardLine);
            }
            SyntaxKind::Block => {
                if f.clauses {
                    self.push(Doc::IndentClose);
                    self.push(Doc::HardLine);
                    f.clauses = false;
                } else {
                    if f.arrow {
                        self.push(Doc::IndentClose);
                        f.arrow = false;
                    }
                    // Trailing comments after the first take the header's
                    // continuation indent, as they read back as leading
                    // comments of `{` (FMT-1).
                    self.extra_comments();
                    // The header group stays open through the body's `{`
                    // (`block_token`), so the body does not count.
                    self.push(Doc::Line);
                }
            }
            _ => {}
        }
        if let Some(top) = self.frames.last_mut() {
            top.header = f.header;
            top.arrow = f.arrow;
            top.clauses = f.clauses;
        }
    }

    fn token(&mut self, t: u32) {
        if let Some(f) = self.frames.last_mut() {
            f.pos += 1;
        }
        if self.unit.tokens.contains(&t) {
            return self.drop_token(t);
        }
        let Some(kind) = self.token_kind(t) else {
            return;
        };
        if !significant(kind) {
            return;
        }
        if kind == TokenKind::DocComment {
            self.leading(t);
            if let Some(tok) = self.tokens.get(t as usize) {
                let text = self.slice(tok).trim_end().to_string();
                self.push(Doc::Text(text));
                self.prev = None;
            }
            self.push(Doc::HardLine);
            return;
        }
        let Some(f) = self.frames.last().copied() else {
            self.emit(t);
            return;
        };
        match f.layout {
            Layout::List {
                open,
                close,
                spaced,
            } => self.list_token(f, t, open, close, spaced),
            Layout::Braced { .. } => self.braced_token(f, t),
            Layout::Block { flat, group, head } => self.block_token(f, t, flat, group, head),
            Layout::Dropped => self.drop_token(t),
            Layout::Paren => self.paren_token(f, t),
            Layout::Binary { .. } => {
                // F-7: a chain breaks after each operator of its level.
                self.emit(t);
                self.push(Doc::Line);
            }
            Layout::Postfix { .. } if kind == TokenKind::Punct(Punct::Dot) => {
                if let Some(&hard) = self.breaks.get(&f.node) {
                    let hard = hard && self.interp == 0;
                    self.push(if hard { Doc::HardLine } else { Doc::SoftLine });
                }
                self.emit(t);
            }
            Layout::FnDecl | Layout::Lambda => {
                if !f.header && !f.clauses && f.count == 0 && !f.arrow {
                    self.group_before(Some(t));
                    if let Some(top) = self.frames.last_mut() {
                        top.header = true;
                    }
                }
                if kind == TokenKind::Punct(Punct::Arrow) {
                    self.push(Doc::IndentOpen);
                    self.push(Doc::Line);
                    if let Some(top) = self.frames.last_mut() {
                        top.arrow = true;
                    }
                }
                self.emit(t);
            }
            Layout::SumDef if kind == TokenKind::Punct(Punct::Pipe) => self.drop_token(t),
            Layout::Union if kind == TokenKind::Punct(Punct::Pipe) => {
                self.push(Doc::Line);
                self.emit(t);
            }
            _ => self.emit(t),
        }
    }

    fn set_phase(&mut self, phase: Phase) {
        if let Some(top) = self.frames.last_mut() {
            top.phase = phase;
        }
    }

    fn list_token(&mut self, f: Frame, t: u32, open: Punct, close: Punct, spaced: bool) {
        let inner = if spaced { Doc::Line } else { Doc::SoftLine };
        if f.kind == SyntaxKind::Variant && !f.pipe {
            // A variant prints its leading `|`, written or not (F-6).
            if let Some(top) = self.frames.last_mut() {
                top.pipe = true;
            }
            if self.is_punct(t, Punct::Pipe) {
                self.emit(t);
                return;
            }
            self.text(TokenKind::Punct(Punct::Pipe), f.kind, "|".to_string());
        }
        match f.phase {
            Phase::Before if self.is_punct(t, open) => {
                self.group_before(Some(t));
                self.emit(t);
                self.push(Doc::IndentOpen);
                let empty = self.next_is_punct(close);
                if !empty && !self.next_is_punct(Punct::Semi) {
                    self.push(inner);
                }
                self.set_phase(Phase::Inside);
                if let Some(top) = self.frames.last_mut() {
                    top.count = 0;
                }
            }
            Phase::Inside if self.is_punct(t, Punct::Comma) => {
                let trailing = match self.next_sibling() {
                    None => true,
                    Some(Child::Token(n)) => {
                        self.is_punct(n, close) || self.is_punct(n, Punct::Semi)
                    }
                    Some(Child::Node(_)) => false,
                };
                if trailing {
                    self.drop_token(t);
                } else {
                    let blank = match self.next_sibling() {
                        Some(Child::Node(m)) => self.stmt_start(Some(m)),
                        _ => false,
                    };
                    self.emit(t);
                    self.push(Doc::Line);
                    if blank {
                        self.push(Doc::BlankIfBroken);
                    }
                }
            }
            Phase::Inside if self.is_punct(t, Punct::Semi) => {
                self.emit(t);
                if let Some(top) = self.frames.last_mut() {
                    top.count = 0;
                }
                if !self.next_is_punct(close) {
                    self.push(Doc::Line);
                }
            }
            Phase::Inside if self.is_punct(t, close) => {
                let semi_last = self
                    .prev
                    .is_some_and(|p| p.kind == TokenKind::Punct(Punct::Semi));
                if f.count > 0 && !semi_last {
                    self.push(Doc::IfBroken(","));
                }
                let line = (f.count > 0 || semi_last).then_some(inner);
                self.closer(t, line);
                self.push(Doc::GroupClose);
                self.set_phase(Phase::After);
            }
            Phase::Inside => {
                self.emit(t);
                if let Some(top) = self.frames.last_mut() {
                    top.count = top.count.max(1);
                }
            }
            _ => self.emit(t),
        }
    }

    /// A kept paren with a comment: `(`, the content on its own lines, `)`.
    /// It has no trailing comma, which would make it a tuple.
    fn paren_token(&mut self, f: Frame, t: u32) {
        match f.phase {
            Phase::Before if self.is_punct(t, Punct::LParen) => {
                self.group_before(Some(t));
                self.emit(t);
                self.push(Doc::IndentOpen);
                self.push(Doc::SoftLine);
                self.set_phase(Phase::Inside);
            }
            Phase::Inside if self.is_punct(t, Punct::RParen) => {
                self.closer(t, Some(Doc::SoftLine));
                self.push(Doc::GroupClose);
                self.set_phase(Phase::After);
            }
            _ => self.emit(t),
        }
    }

    fn braced_token(&mut self, f: Frame, t: u32) {
        match f.phase {
            Phase::Before if self.is_punct(t, Punct::LBrace) => {
                self.emit(t);
                self.push(Doc::IndentOpen);
                self.set_phase(Phase::Inside);
                if let Some(top) = self.frames.last_mut() {
                    top.count = 0;
                }
            }
            Phase::Inside if self.is_punct(t, Punct::RBrace) => {
                if f.count == 0 && !self.trivia.has_leading(t) {
                    self.push(Doc::IndentClose);
                    self.close_after_comment();
                    self.emit(t);
                } else {
                    self.closer(t, Some(Doc::HardLine));
                }
                self.set_phase(Phase::After);
            }
            _ => self.emit(t),
        }
    }

    fn block_token(&mut self, f: Frame, t: u32, flat: bool, group: bool, head: bool) {
        let line = if flat { Doc::Line } else { Doc::HardLine };
        match f.phase {
            Phase::Before if self.is_punct(t, Punct::LBrace) => {
                let header = self.lambda_header_open();
                if header || head {
                    if header && self.trivia.has_leading(t) {
                        // Comments between a header and its `{` take the
                        // header's continuation indent, and `{` starts the
                        // next line at the outer one (FMT-1).
                        self.push(Doc::IndentOpen);
                        self.leading(t);
                        self.push(Doc::IndentClose);
                        self.push(Doc::HardLine);
                    }
                    self.emit(t);
                    if header {
                        // A lambda's or fn's header group is measured
                        // through its `{`; the body does not count.
                        self.push(Doc::GroupHeadClose);
                        self.push(Doc::GroupClose);
                    }
                    if head {
                        // The head ends at `{`; the body lays out on its own.
                        self.push(Doc::GroupHeadClose);
                        self.push(Doc::ModeOpen(Mode::Broken));
                    }
                    if group {
                        self.push(Doc::GroupOpen);
                    }
                } else {
                    if group {
                        self.group_before(Some(t));
                    }
                    self.emit(t);
                }
                self.push(Doc::IndentOpen);
                if !self.next_is_punct(Punct::RBrace) {
                    self.push(line);
                }
                self.set_phase(Phase::Inside);
                if let Some(top) = self.frames.last_mut() {
                    top.count = 0;
                }
            }
            Phase::Inside if self.is_punct(t, Punct::RBrace) => {
                if f.count == 0 && !self.trivia.has_leading(t) {
                    self.push(Doc::IndentClose);
                    self.close_after_comment();
                    self.emit(t);
                } else {
                    let mode = if f.count > 0 {
                        Blanks::Close
                    } else {
                        Blanks::Between
                    };
                    self.blanks = Some((t, mode));
                    self.closer(t, Some(line));
                }
                if group {
                    self.push(Doc::GroupClose);
                }
                if head {
                    self.push(Doc::ModeClose);
                }
                self.set_phase(Phase::After);
            }
            _ => self.emit(t),
        }
    }

    /// Whether the frame under the innermost one (a block) is a lambda or
    /// `FnDecl` whose header group is still open, and closes it.
    fn lambda_header_open(&mut self) -> bool {
        let len = self.frames.len();
        match self.frames.get_mut(len.wrapping_sub(2)) {
            Some(f) if matches!(f.layout, Layout::Lambda | Layout::FnDecl) && f.header => {
                f.header = false;
                true
            }
            _ => false,
        }
    }

    /// Whether the innermost frame is a lambda that is the last argument of
    /// a call, labelled or not (F-20).
    fn trailing_lambda(&self) -> bool {
        let len = self.frames.len();
        let Some(lam) = self.frames.get(len.wrapping_sub(1)) else {
            return false;
        };
        let Some((i, arg, _)) = self.logical_parent(len.wrapping_sub(1), lam.node) else {
            return false;
        };
        let Some(list) = self.frames.get(i.wrapping_sub(1)) else {
            return false;
        };
        lam.kind == SyntaxKind::Lambda
            && arg.kind == SyntaxKind::Arg
            && list.kind == SyntaxKind::ArgList
            && self.only_closers_after(arg)
            && self.only_closers_after(*list)
    }

    /// Whether only `,` and `)` remain among the significant children of
    /// frame `f` after the child being walked. Stops at the first node, so
    /// the cost does not grow with the number of arguments.
    fn only_closers_after(&self, f: Frame) -> bool {
        let rest = self.tree.children(f.node).get(f.pos..).unwrap_or(&[]);
        for c in rest {
            match *c {
                Child::Node(_) => return false,
                Child::Token(t) => {
                    let Some(kind) = self.token_kind(t) else {
                        continue;
                    };
                    if significant(kind)
                        && !matches!(kind, TokenKind::Punct(Punct::Comma | Punct::RParen))
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn leave(&mut self) {
        let Some(f) = self.frames.pop() else {
            return;
        };
        match f.layout {
            Layout::SumDef | Layout::Union => {
                self.push(Doc::IndentClose);
                self.push(Doc::GroupClose);
            }
            Layout::If { root: true, .. } => self.push(Doc::GroupClose),
            Layout::Binary { root: true } | Layout::Postfix { root: true } => {
                self.push(Doc::IndentClose);
                self.push(Doc::GroupClose);
            }
            Layout::Lambda => {
                if f.arrow {
                    self.push(Doc::IndentClose);
                }
                if f.header {
                    self.push(Doc::GroupClose);
                }
            }
            Layout::FnDecl => {
                if f.arrow {
                    self.push(Doc::IndentClose);
                }
                if f.header {
                    self.push(Doc::GroupClose);
                }
                if f.clauses {
                    self.push(Doc::IndentClose);
                }
            }
            _ => {}
        }
        if f.kind == SyntaxKind::Clause
            && self
                .frames
                .last()
                .is_some_and(|p| p.kind == SyntaxKind::TypeDecl)
        {
            self.push(Doc::IndentClose);
        }
        if f.kind == SyntaxKind::Attribute {
            self.push(Doc::HardLine);
            self.prev = None;
        }
        if f.kind == SyntaxKind::Interp {
            self.push(Doc::ModeClose);
            self.interp = self.interp.saturating_sub(1);
        }
    }

    /// Prints every import of the file, sorted (F-10). Comments leading the
    /// first import in the source stay above the block; the others travel
    /// with their imports.
    fn imports(&mut self) {
        if self.imports_done {
            return;
        }
        self.imports_done = true;
        let Some(root) = self.frames.last().map(|f| f.node) else {
            return;
        };
        self.before_child(SyntaxKind::ImportDecl, None);
        let first = self
            .child_nodes(root)
            .find(|&n| self.tree.kind(n) == Some(SyntaxKind::ImportDecl))
            .and_then(|n| {
                self.tree.children(n).iter().find_map(|c| match c {
                    Child::Token(t) => Some(*t),
                    Child::Node(_) => None,
                })
            });
        if let Some(t) = first {
            self.blanks = Some((t, Blanks::Between));
            self.leading(t);
        }
        let sorted = imports::sorted(self.src, self.tokens, self.tree, root);
        for (i, imp) in sorted.iter().enumerate() {
            if i > 0 {
                self.push(Doc::HardLine);
            }
            for &(t, parent) in &imp.tokens {
                if self.token_kind(t).is_some_and(significant) {
                    self.emit_in(t, parent);
                }
            }
        }
    }

    /// Comments after the last token follow one blank line.
    fn finish(&mut self) {
        let end = std::mem::take(&mut self.trivia.end);
        if !end.is_empty() {
            self.push(Doc::BlankLine);
            for (i, c) in end.into_iter().enumerate() {
                if i > 0 && self.trivia.blank(c) {
                    self.push(Doc::BlankLine);
                }
                let text = self.comment_text(c);
                self.push(Doc::Text(text));
                self.push(Doc::HardLine);
            }
        }
        self.flush_suffix();
    }
}

/// Whether a token of this kind ends an operand, so a `-` after it is
/// binary.
fn ends_operand(p: Prev) -> bool {
    match p.kind {
        TokenKind::Lower
        | TokenKind::Upper
        | TokenKind::Wildcard
        | TokenKind::Int
        | TokenKind::Float
        | TokenKind::Char
        | TokenKind::StrEnd
        | TokenKind::Punct(Punct::RParen | Punct::RBracket | Punct::Question | Punct::RBrace)
        | TokenKind::Keyword(
            Keyword::SelfValue | Keyword::SelfType | Keyword::True | Keyword::False | Keyword::Todo,
        ) => true,
        TokenKind::Punct(Punct::Gt) => angle(p.parent),
        _ => false,
    }
}

fn angle(parent: SyntaxKind) -> bool {
    matches!(parent, SyntaxKind::TypeArgs | SyntaxKind::TypeParams)
}

fn is_opener(p: Prev) -> bool {
    match p.kind {
        TokenKind::Punct(Punct::LParen | Punct::LBracket) => true,
        TokenKind::Punct(Punct::Lt) => angle(p.parent),
        _ => false,
    }
}

/// Whether one space separates `prev` and `next` on a line (DOC-SPEC 14
/// spacing, design 003 "Spacing").
fn space_between(prev: Prev, next: Prev) -> bool {
    use TokenKind as T;
    let p = |x: Punct| T::Punct(x);
    // Inside text literals and around interpolation braces.
    if matches!(prev.kind, T::StrStart(_) | T::InterpOpen | T::StrPart)
        || matches!(
            next.kind,
            T::StrPart | T::InterpOpen | T::InterpClose | T::StrEnd
        )
    {
        return false;
    }
    if is_opener(prev) || prev.prefix || prev.kind == p(Punct::Dot) || prev.kind == p(Punct::At) {
        return false;
    }
    if next.kind == p(Punct::Gt) && angle(next.parent)
        || next.kind == p(Punct::Lt) && angle(next.parent)
    {
        return false;
    }
    match next.kind {
        T::Punct(
            Punct::RParen
            | Punct::RBracket
            | Punct::Comma
            | Punct::Semi
            | Punct::Colon
            | Punct::Dot
            | Punct::Question,
        ) => return false,
        // A parenthesised high end sits against its range operator, as any
        // other does (F-31).
        T::Punct(Punct::LParen) => {
            return !(ends_operand(prev)
                || matches!(
                    prev.kind,
                    T::Keyword(Keyword::Fn)
                        | T::Punct(Punct::DotDot | Punct::DotDotLt | Punct::DotDotEq)
                ));
        }
        // A keyword that does not end an operand keeps its space, and so
        // does a refinement's `len`, a keyword there though it lexes as a
        // name (F-31).
        T::Punct(Punct::DotDot | Punct::DotDotLt | Punct::DotDotEq) => {
            return matches!(prev.kind, T::Keyword(_)) && !ends_operand(prev)
                || prev.kind == T::Lower && prev.parent == SyntaxKind::RefineDef
                || prev.kind == p(Punct::Comma);
        }
        _ => {}
    }
    if matches!(
        prev.kind,
        T::Punct(Punct::DotDot | Punct::DotDotLt | Punct::DotDotEq)
    ) {
        return next.kind == p(Punct::LBrace);
    }
    if prev.kind == p(Punct::LBrace) && next.kind == p(Punct::RBrace) {
        return false;
    }
    true
}

/// The canonical spelling of a token (F-8): hex digits upper case; the
/// exponent `e` lower case, with no `+` and no leading zeros; `\u{…}`
/// escapes in upper case with no leading zeros; comments without trailing
/// spaces. Everything else, `_` grouping included, stays as written.
fn canonical(kind: TokenKind, text: &str) -> String {
    match kind {
        TokenKind::Int => match text.strip_prefix("0x") {
            Some(digits) => format!("0x{}", digits.to_ascii_uppercase()),
            None => text.to_string(),
        },
        TokenKind::Float => {
            let lower = text.replace('E', "e");
            let Some((mantissa, exp)) = lower.split_once('e') else {
                return lower;
            };
            let (sign, digits) = match exp.strip_prefix(['+', '-']) {
                Some(d) => (if exp.starts_with('-') { "-" } else { "" }, d),
                None => ("", exp),
            };
            let trimmed = digits.trim_start_matches(['0', '_']);
            let digits = if trimmed.is_empty() { "0" } else { trimmed };
            format!("{mantissa}e{sign}{digits}")
        }
        TokenKind::StrPart | TokenKind::Char => unicode_escapes(text),
        TokenKind::Comment | TokenKind::DocComment => text.trim_end().to_string(),
        _ => text.to_string(),
    }
}

/// Rewrites each `\u{…}` escape in a text part with upper-case hex digits
/// and no leading zeros. Escapes are read in pairs, so the `u` of `\\u` is
/// not an escape.
fn unicode_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c != '\\' {
            continue;
        }
        let Some(e) = chars.next() else { break };
        out.push(e);
        if e != 'u' || chars.peek() != Some(&'{') {
            continue;
        }
        let mut hex = String::new();
        let mut rest = chars.clone();
        rest.next();
        while let Some(&h) = rest.peek() {
            if !h.is_ascii_hexdigit() {
                break;
            }
            hex.push(h);
            rest.next();
        }
        if rest.peek() != Some(&'}') || hex.is_empty() {
            continue;
        }
        rest.next();
        chars = rest;
        let trimmed = hex.trim_start_matches('0');
        let digits = if trimmed.is_empty() { "0" } else { trimmed };
        out.push('{');
        out.push_str(&digits.to_ascii_uppercase());
        out.push('}');
    }
    out
}

/// The `StrPart` runs of every `"""` block (F-24), keyed by token index:
/// whether the run is the block's first, and the indentation its content
/// lines share (blank lines aside), which the lexer strips. Literals do not
/// nest, so one pass that remembers the open literal finds them all.
fn block_runs(src: &str, tokens: &[Token]) -> HashMap<u32, (bool, usize)> {
    let mut out = HashMap::new();
    let mut open: Option<(bool, usize, Vec<u32>)> = None;
    for (i, tok) in tokens.iter().enumerate() {
        let Ok(i) = u32::try_from(i) else { break };
        match tok.kind {
            TokenKind::StrStart(form) => {
                open = Some((form.is_block(), tok.span.end as usize, Vec::new()));
            }
            TokenKind::StrPart => {
                if let Some((true, _, runs)) = open.as_mut() {
                    runs.push(i);
                }
            }
            TokenKind::StrEnd => {
                let Some((true, from, runs)) = open.take() else {
                    continue;
                };
                let body = src.get(from..tok.span.start as usize).unwrap_or_default();
                let shared = body
                    .split('\n')
                    .skip(1)
                    .filter(|l| !l.trim_start_matches(' ').is_empty())
                    .map(|l| l.len() - l.trim_start_matches(' ').len())
                    .min()
                    .unwrap_or(0);
                for (k, &r) in runs.iter().enumerate() {
                    let first = k == 0
                        && r > 0
                        && tokens
                            .get(r as usize - 1)
                            .is_some_and(|t| matches!(t.kind, TokenKind::StrStart(_)));
                    out.insert(r, (first, shared));
                }
            }
            _ => {}
        }
    }
    out
}
