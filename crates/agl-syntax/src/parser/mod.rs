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

use crate::diag::{Applicability, Diagnostic, Edit};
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
    /// Set after a diagnostic: further ones are held back (one diagnostic
    /// per root cause).
    holding: bool,
    /// A new item or statement started; the next successful bump clears
    /// `holding`.
    release_pending: bool,
    /// The raw index of the last token bumped other than a newline.
    last_tok: Option<usize>,
    /// The raw index of the first token of the current item or statement.
    stmt_start: usize,
    /// How many `test` or `law` bodies enclose the cursor (E0055).
    in_test: u32,
    /// The E0031 diagnostic that later `;` add their edits to.
    semi_diag: Option<usize>,
    /// Whether an E0054 was reported, so a late `module` line adds no other.
    module_reported: bool,
    /// Which doc comments an item consumed (E0060 for the rest).
    docs_used: Vec<bool>,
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
            release_pending: false,
            last_tok: None,
            stmt_start: 0,
            in_test: 0,
            semi_diag: None,
            module_reported: false,
            docs_used: vec![false; tokens.len()],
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
        if !self.cur.is_stopped() {
            recover::stray_docs(&mut self);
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

    // ---- consuming ----

    /// Bumps the current token in its default role.
    pub(crate) fn bump(&mut self) {
        let k = self.current();
        self.bump_as(continues(k));
    }

    /// Bumps the current token; `cont` says whether it continues a line.
    /// A successful bump of a token other than a newline ends the holding
    /// back of diagnostics once a new item or statement has started. A
    /// lexer error token instead starts it: its diagnostic is the cause.
    pub(crate) fn bump_as(&mut self, cont: bool) {
        let i = self.cur.current_index();
        match self.cur.raw_kind(i) {
            TokenKind::Error => self.holding = true,
            TokenKind::Newline => {}
            _ if self.release_pending => {
                self.holding = false;
                self.release_pending = false;
            }
            _ => {}
        }
        self.bump_quiet(cont);
    }

    /// Bumps the current token without ending the holding back: recovery
    /// uses it to skip tokens.
    pub(crate) fn bump_quiet(&mut self, cont: bool) {
        if self.cur.is_stopped() || self.cur.current_index() >= self.cur.len() {
            return;
        }
        let i = self.cur.current_index();
        match self.cur.raw_kind(i) {
            TokenKind::Eof => return,
            TokenKind::Newline => {}
            TokenKind::Error => {
                self.holding = true;
                self.last_tok = Some(i);
            }
            _ => self.last_tok = Some(i),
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
                if let Some(u) = self.docs_used.get_mut(i) {
                    *u = true;
                }
            }
            i += 1;
        }
    }

    /// `open`, then `f` inside a region of `mode`, then the closer. Without
    /// `open` it reports E0050 and parses nothing, so what follows is not
    /// read as the region's contents.
    pub(crate) fn delimited<R: Default>(
        &mut self,
        open: Punct,
        close: TokenKind,
        mode: Mode,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if !self.at_p(open) {
            self.expect_p(open);
            return R::default();
        }
        let opener = Some(self.cur.current_index());
        self.bump();
        self.with_region(mode, close, opener, |p| {
            let r = f(p);
            p.expect_closer(close);
            r
        })
    }

    /// Consumes the innermost region's closer. When it is missing:
    /// - at the end of input, at the closer of an enclosing region, or at a
    ///   keyword line in an Insensitive region, the region is unclosed:
    ///   E0051 at its opener, and nothing is consumed (the region unwinds);
    /// - otherwise E0050, and tokens are skipped up to the closer.
    pub(crate) fn expect_closer(&mut self, close: TokenKind) {
        if self.at(close) {
            self.bump_as(false);
            return;
        }
        if self.cur.is_stopped() {
            return;
        }
        let opener = self.cur.region().and_then(|r| r.opener);
        // The lexer reported an unclosed interpolation (E0003); a missing
        // opener was reported already.
        if close == TokenKind::InterpClose || opener.is_none() {
            self.holding = true;
            return;
        }
        let at_eof = self.at(TokenKind::Eof);
        if at_eof || self.at_enclosing_closer() || self.at_region_break() {
            if let Some(o) = opener {
                self.unclosed(o, close, at_eof);
            }
            return;
        }
        let what = closer_text(close);
        self.error(&format!("expected `{what}`"));
        if recover::skip_to_closer(self) {
            self.bump_as(false);
        }
    }

    /// E0051 at `opener`. At the end of input every open region reports
    /// one, so it is not held back there.
    fn unclosed(&mut self, opener: usize, close: TokenKind, at_eof: bool) {
        let what = closer_text(close);
        let open_text = self.text_at(opener);
        let found = self.found_text(self.cur.current_index());
        let at = self.last_tok.filter(|&t| t >= opener).unwrap_or(opener);
        let end = self.span_at(at).end;
        let d = Diagnostic::error(
            "E0051",
            self.span_at(opener),
            format!("`{open_text}` is never closed: expected `{what}` before {found}"),
        )
        .with_fix(
            format!("add `{what}`"),
            Applicability::Review,
            vec![Edit {
                span: Span::new(end as usize, end as usize),
                replace: what.to_string(),
            }],
        );
        if at_eof {
            self.diags.push(d);
            self.holding = true;
        } else {
            self.report(d);
        }
    }

    // ---- regions and recovery ----

    /// Whether the current token closes an open region other than the
    /// innermost, or is the end of input.
    pub(crate) fn at_enclosing_closer(&self) -> bool {
        let k = self.current();
        let regions = self.cur.regions();
        let n = regions.len().saturating_sub(1);
        k == TokenKind::Eof || regions.iter().take(n).any(|r| r.closer == k)
    }

    /// Whether the current token closes any open region, or is the end of
    /// input. List loops stop here, so recovery can unwind to the owner.
    pub(crate) fn at_any_closer(&self) -> bool {
        let k = self.current();
        k == TokenKind::Eof || self.cur.regions().iter().any(|r| r.closer == k)
    }

    /// In an Insensitive region, a line that starts with a keyword of the
    /// statement-level recovery set ends the region (note 002): `g(a` NL
    /// `let b = 1`.
    pub(crate) fn at_region_break(&self) -> bool {
        let Some(r) = self.cur.region() else {
            return false;
        };
        if r.mode != Mode::Insensitive {
            return false;
        }
        let i = self.cur.current_index();
        self.cur.at_line_start(i) && self.at_break_keyword()
    }

    /// An item or statement keyword that a region-closing line starts with.
    /// `fn` counts only before a name, so a lambda on its own line does not.
    pub(crate) fn at_break_keyword(&self) -> bool {
        match self.current() {
            TokenKind::Keyword(Keyword::Fn) => self.nth(1) == TokenKind::Lower,
            TokenKind::Keyword(k) => matches!(
                k,
                Keyword::Type
                    | Keyword::Pub
                    | Keyword::Impl
                    | Keyword::Interface
                    | Keyword::Test
                    | Keyword::Integration
                    | Keyword::Bench
                    | Keyword::Foreign
                    | Keyword::Law
                    | Keyword::Module
                    | Keyword::Import
                    | Keyword::Let
                    | Keyword::Var
                    | Keyword::For
                    | Keyword::While
                    | Keyword::Return
                    | Keyword::Break
                    | Keyword::Continue
                    | Keyword::Assert
                    | Keyword::Expect
                    | Keyword::Forall
            ),
            _ => false,
        }
    }

    /// Whether an open bracket region will report E0051 at the end of
    /// input, so an E0050 there would repeat it.
    fn eof_owned(&self) -> bool {
        self.cur.regions().iter().any(|r| {
            r.opener.is_some()
                && !matches!(
                    r.closer,
                    TokenKind::InterpClose | TokenKind::Punct(Punct::LBrace)
                )
        })
    }

    // ---- diagnostics ----

    /// Reports `d` unless diagnostics are held back; then holds them back.
    pub(crate) fn report(&mut self, d: Diagnostic) -> bool {
        if self.holding || self.cur.is_stopped() {
            return false;
        }
        self.holding = true;
        self.diags.push(d);
        true
    }

    /// `found ...` text for the token at raw index `i`.
    pub(crate) fn found_text(&self, i: usize) -> String {
        match self.cur.raw_kind(i) {
            TokenKind::Newline => "a line end".to_string(),
            TokenKind::Eof => "the end of input".to_string(),
            _ => format!("`{}`", self.text_at(i)),
        }
    }

    /// E0050 at the current token, or the foreign-idiom code that names
    /// what was written. Nothing when diagnostics are held back, when an
    /// open bracket will report E0051 at the end of input, or at a lexer
    /// error token, whose own diagnostic is the cause.
    pub(crate) fn error(&mut self, expected: &str) {
        if self.cur.is_stopped() {
            return;
        }
        let i = self.cur.current_index();
        let k = self.cur.raw_kind(i);
        if k == TokenKind::Eof && self.eof_owned() {
            return;
        }
        if self.holding {
            return;
        }
        if k == TokenKind::Error || self.after_lone_cr(i) {
            self.holding = true;
            return;
        }
        let span = self.span_at(i);
        let d = match idioms::idiom_at(self, i) {
            Some(d) => d,
            None if matches!(k, TokenKind::Punct(Punct::DotDot | Punct::DotDotEq)) => {
                Diagnostic::error(
                    "E0050",
                    span,
                    "a range is not a value: ranges appear only in `for` headers, patterns and \
                     refinements",
                )
            }
            None => Diagnostic::error(
                "E0050",
                span,
                format!("{expected}, found {}", self.found_text(i)),
            ),
        };
        self.report(d);
    }

    /// Whether a lone carriage return lies between raw token `i` and the
    /// token before it. The lexer reported it (E0001), and its fix turns it
    /// into the line break this token is missing.
    fn after_lone_cr(&self, i: usize) -> bool {
        let end = i.checked_sub(1).map_or(0, |j| self.span_at(j).end as usize);
        let start = self.span_at(i).start as usize;
        self.src
            .get(end..start.max(end))
            .is_some_and(|gap| gap.contains('\r') && !gap.contains("\r\n"))
    }

    /// A new item or statement begins: diagnostics are reported again once
    /// it consumes a token.
    pub(crate) fn release(&mut self) {
        self.release_pending = true;
        self.stmt_start = self.cur.current_index();
    }

    /// The span from the start of raw token `a` to the end of raw token `b`.
    pub(crate) fn span_between(&self, a: usize, b: usize) -> Span {
        let s = self.span_at(a);
        let e = self.span_at(b.max(a));
        Span::new(s.start as usize, e.end as usize)
    }
}

/// The text of a region's closer.
fn closer_text(close: TokenKind) -> &'static str {
    match close {
        TokenKind::Punct(p) => p.as_str(),
        _ => "}",
    }
}

/// Elements separated by commas up to the region's closer, a trailing comma
/// allowed (gap 6). Stops at an element that consumes nothing, at any open
/// region's closer and at a keyword line. Returns the element count and the
/// raw index of a trailing comma.
pub(crate) fn comma_list(
    p: &mut Parser<'_>,
    mut f: impl FnMut(&mut Parser<'_>),
) -> (usize, Option<usize>) {
    let mut n = 0;
    let mut trailing = None;
    loop {
        if p.at_any_closer() || p.at_region_break() {
            break;
        }
        let before = p.cur.pos();
        f(p);
        if p.cur.pos() == before {
            break;
        }
        n += 1;
        let comma = p.cur.current_index();
        if !p.eat_p(Punct::Comma) {
            trailing = None;
            break;
        }
        trailing = Some(comma);
    }
    (n, trailing)
}

/// The tokens as the parser sees them. A lexer error token that stands for
/// a block comment (E0042) or a byte order mark (E0007) is a comment there:
/// it fills no slot, and its diagnostic is already reported.
pub(crate) fn view(src: &str, tokens: &[Token]) -> Vec<Token> {
    tokens
        .iter()
        .map(|t| {
            let mut t = t.clone();
            if t.kind == TokenKind::Error {
                let text = src.get(t.span.range()).unwrap_or_default();
                if text.starts_with("/*") || text == "\u{FEFF}" {
                    t.kind = TokenKind::Comment;
                }
            }
            t
        })
        .collect()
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
