//! The parser (spec section 2, design note 002).
//!
//! A hand-written recursive-descent parser over the lexer's tokens. It never
//! rewinds: where the grammar needs lookahead past a type, a memoised pure
//! recogniser answers (`types::Recogniser`). It emits events through a
//! marker API, and [`crate::tree::build`] turns them into the tree after the
//! parse, adding trivia.

mod cursor;
mod exprs;
mod idioms;
mod items;
mod patterns;
mod recover;
mod region;
mod stmts;
mod types;

use crate::diag::Diagnostic;
use crate::span::Span;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, Token, TokenKind};
use crate::tree::{BuildEvent, Tree, build};
use cursor::Cursor;

pub(crate) use cursor::continues;
pub(crate) use region::Mode;
pub(crate) use types::Recogniser;

/// Which production the root holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    File,
    Items,
    Stmts,
}

#[derive(Clone, Copy, Debug)]
enum Event {
    /// `kind` is `None` for a start that was abandoned or not yet completed.
    Start {
        kind: Option<SyntaxKind>,
        forward_parent: Option<u32>,
    },
    Token(u32),
    Finish,
}

pub(crate) struct Parser<'t> {
    src: &'t str,
    tokens: &'t [Token],
    cur: Cursor<'t>,
    events: Vec<Event>,
    diags: Vec<Diagnostic>,
    depth: u32,
    /// Set after a diagnostic; cleared when a new item or statement starts.
    /// Phase B replaces this with the recovery rules of the note.
    holding: bool,
    recog: Recogniser,
}

/// A started node, not yet completed.
#[must_use]
pub(crate) struct Marker(u32);

/// A completed node, which `precede` can wrap.
#[derive(Clone, Copy)]
pub(crate) struct Completed(u32);

impl Marker {
    pub(crate) fn complete(self, p: &mut Parser<'_>, kind: SyntaxKind) -> Completed {
        if let Some(Event::Start { kind: k, .. }) = p.events.get_mut(self.0 as usize) {
            *k = Some(kind);
        }
        p.events.push(Event::Finish);
        Completed(self.0)
    }

    /// Drops the node; its children go to the parent.
    pub(crate) fn abandon(self, p: &mut Parser<'_>) {
        if self.0 as usize + 1 == p.events.len() {
            p.events.pop();
        }
    }
}

impl Completed {
    /// A new node that starts where this one starts and contains it.
    pub(crate) fn precede(self, p: &mut Parser<'_>) -> Marker {
        let m = p.start();
        if let Some(Event::Start { forward_parent, .. }) = p.events.get_mut(self.0 as usize) {
            *forward_parent = Some(m.0);
        }
        m
    }

    pub(crate) fn kind(self, p: &Parser<'_>) -> Option<SyntaxKind> {
        match p.events.get(self.0 as usize) {
            Some(Event::Start { kind, .. }) => *kind,
            _ => None,
        }
    }
}

impl<'t> Parser<'t> {
    pub(crate) fn new(src: &'t str, tokens: &'t [Token]) -> Self {
        Parser {
            src,
            tokens,
            cur: Cursor::new(tokens),
            events: Vec::new(),
            diags: Vec::new(),
            depth: 0,
            holding: false,
            recog: Recogniser::default(),
        }
    }

    pub(crate) fn parse(mut self, entry: Entry) -> (Tree, Vec<Diagnostic>) {
        self.root_region();
        match entry {
            Entry::File => items::file(&mut self),
            Entry::Items => items::item_list(&mut self, SyntaxKind::ItemList),
            Entry::Stmts => stmts::stmt_list(&mut self),
        }
        if self.cur.out_of_fuel() {
            let at = self.span_at(self.cur.current_index());
            self.diags.push(Diagnostic::error(
                "E0050",
                at,
                "internal: the parser made no progress here; input after this point was not parsed",
            ));
        }
        let events = linearize(&mut self.events);
        (build(&events, self.tokens), self.diags)
    }

    // ---- events ----

    pub(crate) fn start(&mut self) -> Marker {
        let i = u32::try_from(self.events.len()).unwrap_or(u32::MAX);
        self.events.push(Event::Start {
            kind: None,
            forward_parent: None,
        });
        Marker(i)
    }

    fn push_token(&mut self, i: usize) {
        self.events
            .push(Event::Token(u32::try_from(i).unwrap_or(u32::MAX)));
    }

    // ---- looking ----

    pub(crate) fn current(&self) -> TokenKind {
        self.cur.current()
    }

    pub(crate) fn nth(&self, n: usize) -> TokenKind {
        self.cur.nth(n)
    }

    pub(crate) fn at(&self, k: TokenKind) -> bool {
        self.current() == k
    }

    pub(crate) fn at_p(&self, p: Punct) -> bool {
        self.at(TokenKind::Punct(p))
    }

    pub(crate) fn at_kw(&self, k: Keyword) -> bool {
        self.at(TokenKind::Keyword(k))
    }

    pub(crate) fn nth_p(&self, n: usize, p: Punct) -> bool {
        self.nth(n) == TokenKind::Punct(p)
    }

    /// Whether the current token is a `lower` with this text.
    pub(crate) fn at_word(&self, w: &str) -> bool {
        self.at(TokenKind::Lower) && self.text_at(self.cur.current_index()) == w
    }

    pub(crate) fn text_at(&self, i: usize) -> &'t str {
        self.tokens
            .get(i)
            .and_then(|t| self.src.get(t.span.range()))
            .unwrap_or_default()
    }

    pub(crate) fn span_at(&self, i: usize) -> Span {
        match self.tokens.get(i) {
            Some(t) => t.span,
            None => {
                let end = self.src.len();
                Span::new(end, end)
            }
        }
    }

    /// The closer of the innermost region.
    pub(crate) fn closer(&self) -> TokenKind {
        self.cur.region().map_or(TokenKind::Eof, |r| r.closer)
    }

    /// At a significant newline, the region's closer or the end of input.
    pub(crate) fn at_line_end(&self) -> bool {
        let k = self.current();
        k == TokenKind::Newline || k == TokenKind::Eof || k == self.closer()
    }

    // ---- consuming ----

    /// Bumps the current token in its default role.
    pub(crate) fn bump(&mut self) {
        let k = self.current();
        self.bump_as(continues(k));
    }

    /// Bumps the current token; `cont` says whether it continues a line.
    pub(crate) fn bump_as(&mut self, cont: bool) {
        if self.cur.is_stopped() || self.cur.current_index() >= self.cur.len() {
            return;
        }
        if self.cur.raw_kind(self.cur.current_index()) == TokenKind::Eof {
            return;
        }
        let i = self.cur.bump(cont);
        self.push_token(i);
    }

    pub(crate) fn eat_p(&mut self, p: Punct) -> bool {
        if self.at_p(p) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub(crate) fn eat_kw(&mut self, k: Keyword) -> bool {
        if self.at_kw(k) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub(crate) fn expect(&mut self, k: TokenKind, what: &str) -> bool {
        if self.at(k) {
            self.bump();
            true
        } else {
            self.error(&format!("expected {what}"));
            false
        }
    }

    pub(crate) fn expect_p(&mut self, p: Punct) -> bool {
        self.expect(TokenKind::Punct(p), &format!("`{}`", p.as_str()))
    }

    pub(crate) fn expect_kw(&mut self, k: Keyword) -> bool {
        self.expect(TokenKind::Keyword(k), &format!("`{}`", k.as_str()))
    }

    /// Bumps any doc comments between the last token and the current one.
    pub(crate) fn bump_docs(&mut self) {
        let end = self.cur.current_index();
        let mut i = self.cur.pos();
        while i < end {
            if self.cur.raw_kind(i) == TokenKind::DocComment {
                self.cur.bump_raw(i, true);
                self.push_token(i);
            }
            i += 1;
        }
    }

    /// `open`, then `f` inside a region of `mode`, then the closer.
    pub(crate) fn delimited<R>(
        &mut self,
        open: Punct,
        close: TokenKind,
        mode: Mode,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let opener = self.cur.current_index();
        self.expect_p(open);
        self.with_region(mode, close, Some(opener), |p| {
            let r = f(p);
            p.expect_closer(close);
            r
        })
    }

    pub(crate) fn expect_closer(&mut self, close: TokenKind) {
        if self.at(close) {
            self.bump_as(false);
        } else {
            let what = match close {
                TokenKind::Punct(p) => format!("`{}`", p.as_str()),
                _ => "the end of the interpolation".to_string(),
            };
            // phase B: E0051 at the opener when the region is unclosed.
            self.error(&format!("expected {what}"));
        }
    }

    // ---- diagnostics ----

    /// E0050 at the current token, unless one is already held.
    pub(crate) fn error(&mut self, expected: &str) {
        if self.holding || self.cur.is_stopped() {
            return;
        }
        self.holding = true;
        // phase B: idioms::idiom_at picks a foreign-idiom code here.
        let i = self.cur.current_index();
        let found = match self.cur.raw_kind(i) {
            TokenKind::Newline => "a line end".to_string(),
            TokenKind::Eof => "the end of input".to_string(),
            _ => format!("`{}`", self.text_at(i)),
        };
        let span = self.span_at(i);
        self.diags.push(Diagnostic::error(
            "E0050",
            span,
            format!("{expected}, found {found}"),
        ));
    }

    /// A new item or statement begins; diagnostics may be reported again.
    pub(crate) fn release(&mut self) {
        self.holding = false;
    }
}

/// Elements separated by commas up to the region's closer, a trailing comma
/// allowed (gap 6). Stops at an element that consumes nothing. Returns the
/// element count and whether the list ended with a comma.
pub(crate) fn comma_list(p: &mut Parser<'_>, mut f: impl FnMut(&mut Parser<'_>)) -> (usize, bool) {
    let mut n = 0;
    let mut trailing = false;
    loop {
        let k = p.current();
        if k == TokenKind::Eof || k == p.closer() {
            break;
        }
        let before = p.cur.pos();
        f(p);
        if p.cur.pos() == before {
            break;
        }
        n += 1;
        trailing = p.eat_p(Punct::Comma);
        if !trailing {
            break;
        }
    }
    (n, trailing)
}

/// Resolves forward parents into a flat open/token/close sequence.
fn linearize(events: &mut [Event]) -> Vec<BuildEvent> {
    let mut out = Vec::with_capacity(events.len());
    let mut chain = Vec::new();
    for i in 0..events.len() {
        let Some(ev) = events.get_mut(i) else { break };
        let ev = std::mem::replace(
            ev,
            Event::Start {
                kind: None,
                forward_parent: None,
            },
        );
        match ev {
            Event::Start {
                kind,
                forward_parent,
            } => {
                chain.clear();
                chain.push(kind);
                let mut fp = forward_parent;
                while let Some(f) = fp {
                    let Some(e) = events.get_mut(f as usize) else {
                        break;
                    };
                    let taken = std::mem::replace(
                        e,
                        Event::Start {
                            kind: None,
                            forward_parent: None,
                        },
                    );
                    fp = match taken {
                        Event::Start {
                            kind,
                            forward_parent,
                        } => {
                            chain.push(kind);
                            forward_parent
                        }
                        _ => None,
                    };
                }
                for k in chain.iter().rev().flatten() {
                    out.push(BuildEvent::Open(*k));
                }
            }
            Event::Token(t) => out.push(BuildEvent::Tok(t)),
            Event::Finish => out.push(BuildEvent::Close),
        }
    }
    out
}

#[cfg(test)]
mod tests;
