//! The parser (spec section 2, design note 002).
//!
//! A hand-written recursive-descent parser over the lexer's tokens. It never
//! rewinds: where the grammar needs lookahead past a type, a memoised pure
//! recogniser answers (`types::Recogniser`). It emits events through a
//! marker API, and [`crate::tree::build`] turns them into the tree after the
//! parse, adding trivia.

mod attrs;
mod cursor;
mod exprs;
mod idioms;
mod items;
mod labels;

pub(crate) use labels::check as labels;
mod patterns;
mod recover;
mod region;
pub use region::MAX_DEPTH;
mod stmts;
mod types;

use crate::diag::{Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, Token, TokenKind};
use crate::tree::{BuildEvent, Tree, build};
use cursor::Cursor;
use std::borrow::Cow;
use std::ops::Range;

pub(crate) use cursor::continues;
pub(crate) use exprs::{COMPARISON, binop};
pub(crate) use region::{Mode, RegionKind};
pub(crate) use types::Recogniser;

/// What a keyword that starts a line begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineKeyword {
    Item,
    Stmt,
}

/// Which production the root holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    File,
    Items,
    Stmts,
    Interface,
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
    /// The raw index of the lexer error token that started the current
    /// hold, while no parser diagnostic has been held back behind it
    /// (note 404).
    lex_hold: Option<usize>,
    /// A new item or statement started; the next successful bump clears
    /// `holding`.
    release_pending: bool,
    /// The raw index of the last token bumped other than a newline.
    last_tok: Option<usize>,
    /// The raw index of the first token of the current item or statement.
    stmt_start: usize,
    /// The E0031 diagnostic that later `;` add their edits to.
    semi_diag: Option<usize>,
    /// Whether an E0054 was reported, so a late `module` line adds no other.
    module_reported: bool,
    /// Which doc comments an item consumed (E0060 for the rest).
    docs_used: Vec<bool>,
    /// Where the lexer reported a broken text literal (E0003, E0004),
    /// sorted: what follows on that line is its consequence.
    text_errors: Vec<u32>,
    rest_is_string: bool,
    recog: Recogniser,
    /// Parsing an interface file (`Entry::Interface`): a `fn` may have no
    /// body, an `impl` header no members, and `Owner.name(…)` is an item.
    pub(crate) interface: bool,
    /// How many loop bodies enclose the current token within the current
    /// function or lambda body: a `break` or `continue` at 0 is E0061.
    pub(crate) loops: u32,
    /// The braces no `}` in the file pairs: only a body whose `{` is
    /// listed may break early.
    unmatched_braces: Unpaired,
    /// Each line of `src`, with its indentation, by start ascending.
    lines: Vec<Line>,
    /// The raw index where the last E0051 was reported. Three readers: an
    /// enclosing `Members` region does not break there too; `release` does
    /// not resume diagnostics there (that line was read in the wrong
    /// region); and a second body unclosed there reports its own E0051.
    unclosed_at: Option<usize>,
    /// Whether the last region reported unclosed at `unclosed_at` was a
    /// bracket that ended before a keyword line: that line starts a new
    /// statement in the enclosing region, read in the right region, so
    /// `release` resumes diagnostics there (#418).
    unclosed_before_keyword_line: bool,
    /// Where a recovery skip last reported a `{` it swallowed (note 328):
    /// a bracket region unclosed there lost its closer to the same skip.
    swallowed_at: Option<usize>,
    /// The closers of the brackets reported there (note 381): a bracket
    /// of the same kind unclosed there takes the closer a fix would add.
    swallowed_closers: Vec<TokenKind>,
    /// The E0053 that missing arm commas last added to, by index in
    /// `diags`, with the byte offset of that comma's spot.
    comma_end: Option<(usize, usize)>,
}

/// A started node, not yet completed.
#[must_use]
pub(crate) struct Marker(u32);

/// A completed node, which `precede` can wrap.
#[derive(Clone, Copy)]
pub(crate) struct Completed(u32);

impl Parser<'_> {
    /// The kind a completed node was given.
    pub(crate) fn node_kind(&self, c: &Completed) -> Option<SyntaxKind> {
        match self.events.get(c.0 as usize) {
            Some(Event::Start { kind, .. }) => *kind,
            _ => None,
        }
    }
}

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
    /// `text_errors` holds where the lexer reported a broken string
    /// literal. `rest_is_string` says an unclosed block (E0015) took the
    /// rest of the input, so no bracket is reported unclosed.
    pub(crate) fn new(
        src: &'t str,
        tokens: &'t [Token],
        mut text_errors: Vec<u32>,
        rest_is_string: bool,
    ) -> Self {
        text_errors.sort_unstable();
        let lines = lines(src);
        Parser {
            src,
            tokens,
            cur: Cursor::new(tokens),
            events: Vec::new(),
            diags: Vec::new(),
            depth: 0,
            holding: false,
            lex_hold: None,
            release_pending: false,
            last_tok: None,
            stmt_start: 0,
            semi_diag: None,
            module_reported: false,
            docs_used: vec![false; tokens.len()],
            text_errors,
            rest_is_string,
            recog: Recogniser::default(),
            interface: false,
            loops: 0,
            unmatched_braces: unmatched_braces(tokens, &lines),
            lines,
            unclosed_at: None,
            unclosed_before_keyword_line: false,
            swallowed_at: None,
            swallowed_closers: Vec::new(),
            comma_end: None,
        }
    }

    pub(crate) fn parse(mut self, entry: Entry) -> (Tree, Vec<Diagnostic>) {
        self.root_region();
        match entry {
            Entry::File => items::file(&mut self),
            Entry::Items => items::item_list(&mut self, SyntaxKind::ItemList),
            Entry::Stmts => stmts::stmt_list(&mut self),
            Entry::Interface => {
                self.interface = true;
                items::interface_file(&mut self);
            }
        }
        if !self.cur.is_stopped() {
            recover::stray_docs(&mut self);
        }
        if self.cur.out_of_fuel() {
            let at = self.span_at(self.cur.current_index());
            self.diags.push(Diagnostic::error(
                "syntax-parser-stalled",
                at,
                "internal: the parser made no progress here; input after this point was not parsed",
            ));
        }
        let events = linearize(&mut self.events);
        let tree = build(&events, self.tokens);
        stmts::defer_not_call(&tree, self.tokens, &mut self.diags);
        (tree, self.diags)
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

    /// Whether the token `n` ahead is the contextual word `capability` before
    /// `type`, which starts a capability type's declaration. Elsewhere it is
    /// a name.
    pub(crate) fn capability_type(&self, n: usize) -> bool {
        self.nth(n) == TokenKind::Lower
            && self.nth(n + 1) == TokenKind::Keyword(Keyword::Type)
            && self.text_at(self.cur.nth_index(n)) == "capability"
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
            TokenKind::Error => self.hold_lexical(i),
            TokenKind::Newline => {}
            _ if self.release_pending => {
                self.holding = false;
                self.lex_hold = None;
                self.release_pending = false;
            }
            _ => {}
        }
        self.bump_quiet(cont);
    }

    /// Holds diagnostics back for the lexer error token at raw index `i`,
    /// noting it as the hold's cause when nothing was held before.
    fn hold_lexical(&mut self, i: usize) {
        if !self.holding {
            self.lex_hold = Some(i);
        }
        self.holding = true;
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
                self.hold_lexical(i);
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
    /// True when there were some. The cursor resolves once, after the last
    /// of them, so a comment of n lines costs O(n).
    pub(crate) fn bump_docs(&mut self) -> bool {
        let end = self.cur.current_index();
        let mut i = self.cur.pos();
        let mut last = None;
        while i < end {
            if self.cur.raw_kind(i) == TokenKind::DocComment {
                self.cur.skip_raw(i, true);
                self.push_token(i);
                if let Some(u) = self.docs_used.get_mut(i) {
                    *u = true;
                }
                last = Some(i);
            }
            i += 1;
        }
        if let Some(i) = last {
            self.cur.bump_raw(i, true);
        }
        last.is_some()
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
        if self.at(close) && !self.at_repaired_closer() {
            self.bump_as(false);
            return;
        }
        if close == TokenKind::Punct(Punct::Gt) && self.at_p(Punct::Ge) {
            self.split_ge();
            return;
        }
        if self.cur.is_stopped() {
            return;
        }
        let opener = self.cur.region().and_then(|r| r.opener);
        // A missing opener was reported already, and so was a broken text
        // literal on the interpolation's line.
        let text_broken =
            close == TokenKind::InterpClose && opener.is_some_and(|o| self.text_error_on_line(o));
        if opener.is_none() || text_broken {
            self.holding = true;
            return;
        }
        let at_eof = self.at(TokenKind::Eof);
        if at_eof || self.at_enclosing_closer() || self.at_region_break() {
            if let Some(o) = opener {
                // A keyword line is not a closer for a held parser error:
                // the bracket stays that error's there (note 328, 1136). A
                // hold a lexer error started, with no parser error held behind
                // it, leaves the bracket its own cause
                // there too (note 404, 1166, 1176). Beside an inner
                // bracket's E0051 here it has no fix, as at a closer (1164,
                // 1174).
                let lexical = self.lex_hold.is_some();
                let own = self.holding
                    && (self.at_enclosing_closer() || lexical)
                    && self.held_bracket_unclosed(o, close);
                self.unclosed(o, close, at_eof, own);
            }
            return;
        }
        let what = closer_text(close);
        let held = self.holding;
        self.error(&format!("expected `{what}`"));
        if recover::skip_to_closer(self) {
            self.bump_as(false);
        } else if let Some(o) = opener
            && held
            && (self.at_repaired_closer() || self.at_enclosing_closer())
            && self.held_bracket_unclosed(o, close)
        {
            // The skip after an earlier error stopped at an enclosing
            // closer (a re-paired `}` among them) or the end of input, and
            // swallowed no closer of this bracket: it is unclosed
            // there too (notes 347, 381). An E0050 here would have named
            // its closer already.
            let at_eof = self.at(TokenKind::Eof);
            self.unclosed(o, close, at_eof, true);
        }
    }

    /// Whether the bracket at raw index `opener`, whose region ends at an
    /// enclosing closer while an earlier error is held, is unclosed as a root
    /// cause of its own (note 381): a `(` or `[` (a `{` at a re-paired `}`,
    /// note 347) whose closer no skip swallowed, with no broken text literal
    /// after it and no diagnostic already at this token.
    fn held_bracket_unclosed(&self, opener: usize, close: TokenKind) -> bool {
        let here = self.cur.current_index();
        let bracket = matches!(close, TokenKind::Punct(Punct::RParen | Punct::RBracket))
            || self.at_repaired_closer();
        let at = self.span_at(here).start;
        bracket
            && !self.diags.iter().any(|d| d.span.start == at)
            && !self.text_error_between(opener, here)
            && !self.closer_between(opener, close, here)
    }

    /// E0050 for `>=` where type arguments or parameters close
    /// (`List<Int>= x`): the lexer reads the longest operator. The safe fix
    /// splits it, and the `>=` is consumed as the closer, so the parse goes
    /// on as if it were split.
    fn split_ge(&mut self) {
        let i = self.cur.current_index();
        let span = self.span_at(i);
        let at = span.start as usize + 1;
        let d = Diagnostic::error(
            "syntax-closing-angle-ambiguous",
            span,
            "expected `>`, found `>=`: a `>` that closes type arguments needs a space before `=`",
        )
        .with_fix(
            "add a space between `>` and `=`",
            Applicability::Safe,
            vec![Edit {
                span: Span::new(at, at),
                replace: " ".to_string(),
            }],
        );
        self.report(d);
        self.bump_as(false);
    }

    /// E0050 at the closer of a list that section 2 requires to hold at
    /// least one element, when it holds none (`fn f<>`, `Foo()` as a
    /// pattern, `budget()`).
    pub(crate) fn empty_list(&mut self, n: usize, close: TokenKind, what: &str) {
        if n == 0 && self.at(close) {
            self.error(&format!("expected {what}"));
        }
    }

    /// E0051 for each bracket a skip from raw index `start` swallowed that
    /// has no closer, when the skip stopped at a `}` the indentation pass
    /// paired differently (notes 067, 328, 347): the swallowed bracket
    /// belongs to no region, so no region will report it.
    pub(crate) fn swallowed_unclosed(&mut self, nest: &[(TokenKind, usize)], start: usize) {
        let here = self.cur.current_index();
        let in_body = self.cur.region().is_some_and(|r| r.opener.is_some());
        let at_eof = self.cur.raw_kind(here) == TokenKind::Eof;
        if !in_body || !at_eof && self.repaired_partner(here).is_none() {
            return;
        }
        self.report_swallowed(nest, start);
    }

    /// E0051, without a fix, for each `nest` entry (closer, raw index of
    /// the opener) of a skip from raw index `start`, before the current
    /// token. Not held back, as at the end of input, since the error that
    /// started the skip is not its cause; but a diagnostic reported at the
    /// bracket the skip started at stands for it, and a broken text literal
    /// after the opener may be what swallowed its closer.
    pub(crate) fn report_swallowed(&mut self, nest: &[(TokenKind, usize)], start: usize) {
        let here = self.cur.current_index();
        if self.cur.is_stopped() {
            return;
        }
        let at_start = self.span_at(start).start;
        let start_reported = self.diags.iter().any(|d| d.span.start == at_start);
        for &(close, o) in nest {
            if o == start && start_reported || self.text_error_between(o, here) {
                continue;
            }
            let found = self.found_text(here);
            let (open_text, what) = (self.text_at(o), closer_text(close));
            self.diags.push(Diagnostic::error(
                "syntax-delimiter-not-closed",
                self.span_at(o),
                format!("`{open_text}` is never closed: expected `{what}` before {found}"),
            ));
            self.unclosed_at = Some(here);
            self.unclosed_before_keyword_line = false;
            if self.swallowed_at != Some(here) {
                self.swallowed_closers.clear();
            }
            self.swallowed_at = Some(here);
            self.swallowed_closers.push(close);
        }
    }

    /// E0051 at `opener`. At the end of input every open region reports
    /// one, so it is not held back there; nor is a second one at a line
    /// that ends two bodies, each missing its own `}` (note 053).
    fn unclosed(&mut self, opener: usize, close: TokenKind, at_eof: bool, own: bool) {
        let here = self.cur.current_index();
        let bracket = self
            .cur
            .region()
            .is_some_and(|r| r.mode == Mode::Insensitive);
        // A skip that swallowed a `{` with no `}` may have swallowed this
        // bracket's closer too: then the `{`'s E0051 is the cause.
        if self.swallowed_at == Some(here) && bracket && self.closer_between(opener, close, here) {
            return;
        }
        // At a `}` the indentation pass gave to an enclosing `{`, every body
        // it ends is reported, not held back: the cascade there was dropped
        // for this E0051 (note 067).
        let repaired = self.repaired_partner(here).is_some();
        // An inner bracket's E0051 at this token: its closer goes where this
        // one's would, so this one has no fix until that one is fixed (PR-1).
        let shared = own
            && (self.unclosed_at == Some(here) && self.swallowed_at != Some(here)
                || self.inner_unclosed(opener, here));
        let again = self.unclosed_at == Some(here)
            && (repaired
                || self.cur.region().is_some_and(|r| r.mode == Mode::Sensitive)
                    && self.at_region_break())
            && !self.text_error_between(opener, here);
        self.unclosed_at = Some(here);
        self.unclosed_before_keyword_line = bracket && self.at_region_break();
        let what = closer_text(close);
        let open_text = self.text_at(opener);
        let found = self.found_text(self.cur.current_index());
        let at = if repaired {
            self.last_deeper_token(opener, here)
        } else {
            self.last_tok.filter(|&t| t >= opener).unwrap_or(opener)
        };
        let end = self.span_at(at).end;
        let d = Diagnostic::error(
            "syntax-delimiter-not-closed",
            self.span_at(opener),
            format!("`{open_text}` is never closed: expected `{what}` before {found}"),
        );
        // In a text literal with no closing quote on its line, the closer
        // would land inside the literal (note 381).
        let in_text = self.in_open_text(at);
        let d = if in_text {
            d
        } else {
            d.with_fix(
                format!("add `{what}`"),
                Applicability::Review,
                vec![Edit {
                    span: Span::new(end as usize, end as usize),
                    replace: what.to_string(),
                }],
            )
        };
        if at_eof {
            // A broken text literal on the opener's line swallowed the
            // closer; the lexer's diagnostic is the cause. A skip that
            // swallowed a bracket of this kind with no closer inside it
            // leaves no fix: the closer added at the end would close that
            // first (note 381).
            let swallowed = self.swallowed_at == Some(here)
                && self.swallowed_closers.contains(&close)
                // Braces are paired by indentation (note 067), not counted.
                || close != TokenKind::Punct(Punct::RBrace) && self.inner_unclosed(opener, here);
            if !self.text_error_on_line(opener) {
                self.diags.push(if swallowed {
                    Diagnostic {
                        fixes: Vec::new(),
                        ..d
                    }
                } else {
                    d
                });
            }
            self.holding = true;
        } else if again {
            // Its `}` would go where the inner body's does and close that
            // one instead, so it has no fix until the inner one is fixed.
            self.diags.push(Diagnostic {
                fixes: Vec::new(),
                ..d
            });
        } else if repaired && !self.cur.is_stopped() {
            // A `{` with no `}` inside this body takes the `}` the fix adds.
            let inner = self.unmatched_braces.open.partition_point(|&o| o <= opener);
            let nested = self
                .unmatched_braces
                .open
                .get(inner)
                .is_some_and(|&o| o < here);
            self.holding = true;
            self.diags.push(if nested {
                Diagnostic {
                    fixes: Vec::new(),
                    ..d
                }
            } else {
                d
            });
        } else if self.holding
            && !self.cur.is_stopped()
            && self.unmatched_braces.open.binary_search(&opener).is_ok()
            && self.at_region_break()
            && !self.text_error_between(opener, here)
            && !self.comma_held_at_end()
        {
            // The brace pass is lexical: a marked `{` has no `}` whatever
            // the held error was, so its E0051 is a root cause of its own
            // (an arm error before the line that ends the body, note 328).
            self.diags.push(d);
        } else if own && !self.cur.is_stopped() {
            // A held error before it is not its cause (note 381).
            self.holding = true;
            self.diags.push(if shared {
                Diagnostic {
                    fixes: Vec::new(),
                    ..d
                }
            } else {
                d
            });
        } else {
            self.report(d);
        }
    }

    /// Whether raw token `i` lies in a text literal that has no closing
    /// quote before it on its line: a string's piece, or a placeholder or
    /// its contents in an `f` literal.
    fn in_open_text(&self, i: usize) -> bool {
        for t in (0..=i).rev() {
            match self.cur.raw_kind(t) {
                TokenKind::StrStart(_) => return true,
                TokenKind::StrEnd | TokenKind::Newline => return false,
                _ => {}
            }
        }
        false
    }

    /// Whether a bracket of `opener`'s kind opened after it is still open at
    /// raw index `before`: a closer added there would close that one first
    /// (note 381).
    fn inner_unclosed(&self, opener: usize, before: usize) -> bool {
        let open = self.cur.raw_kind(opener);
        let Some(close) = recover::matching(open) else {
            return false;
        };
        let mut depth = 0usize;
        for t in opener + 1..before {
            let k = self.cur.raw_kind(t);
            if k == open {
                depth += 1;
            } else if k == close {
                depth = depth.saturating_sub(1);
            }
        }
        depth > 0
    }

    /// Whether the bracket at raw index `opener` has its `close` before raw
    /// index `before`, counting nested brackets of its own kind.
    fn closer_between(&self, opener: usize, close: TokenKind, before: usize) -> bool {
        let open = self.cur.raw_kind(opener);
        let mut depth = 0usize;
        for t in opener + 1..before {
            let k = self.cur.raw_kind(t);
            if k == open {
                depth += 1;
            } else if k == close {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
        }
        false
    }

    /// Whether the held diagnostic is an E0053 whose last missing `,` is
    /// right after the last token: the last arm before the body ends is
    /// missing its `,`, and the body its `}`, at one spot. The E0053 stands
    /// for both; its fix brings the E0051 back (notes 328, 347).
    fn comma_held_at_end(&self) -> bool {
        let end = self.last_tok.map(|t| self.span_at(t).end as usize);
        let last = self.diags.len().checked_sub(1);
        self.comma_end.is_some_and(|(d, at)| {
            Some(d) == last
                && self
                    .diags
                    .get(d)
                    .is_some_and(|x| x.code == "syntax-arm-comma-missing")
                && Some(at) == end
        })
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

    /// Whether the current token ends the innermost region although it is
    /// not its closer (note 002):
    /// - in an Insensitive region, a line that starts with an item or
    ///   statement keyword: `g(a` NL `let b = 1`;
    /// - in a block, a line that starts at column 1 with an item keyword:
    ///   a missing `}` before the next `fn`.
    pub(crate) fn at_region_break(&self) -> bool {
        let Some(r) = self.cur.region() else {
            return false;
        };
        let i = self.cur.current_index();
        match r.mode {
            Mode::Insensitive => self.cur.at_line_start(i) && self.line_keyword().is_some(),
            Mode::Sensitive => {
                let item = || self.line_keyword() == Some(LineKeyword::Item);
                match r.kind {
                    RegionKind::Plain => false,
                    RegionKind::Block => {
                        (self.at_column_one(i) || self.left_of_unclosed_opener(i)) && item()
                    }
                    // `let` too: a constant is an item, and no arm starts with it.
                    RegionKind::Arms | RegionKind::Select { unclosed: true } => {
                        self.cur.at_line_start(i)
                            && (item() || self.current() == TokenKind::Keyword(Keyword::Let))
                    }
                    RegionKind::Select { unclosed: false } => false,
                    RegionKind::Record => {
                        self.cur.at_line_start(i) && self.line_keyword().is_some()
                    }
                    RegionKind::Members => {
                        self.unclosed_at != Some(i) && self.at_column_one(i) && item()
                    }
                }
            }
        }
    }

    /// Whether a region was just reported unclosed at the current token.
    pub(crate) fn unwound_here(&self) -> bool {
        self.unclosed_at == Some(self.cur.current_index())
    }

    /// Whether the innermost region is a select body.
    pub(crate) fn in_select_body(&self) -> bool {
        self.cur
            .region()
            .is_some_and(|r| matches!(r.kind, RegionKind::Select { .. }))
    }

    /// Whether the innermost region's `{` has no matching `}` in the file.
    pub(crate) fn body_unclosed(&self) -> bool {
        self.cur
            .region()
            .and_then(|r| r.opener)
            .is_some_and(|o| self.unmatched_braces.open.binary_search(&o).is_ok())
    }

    /// Sets the innermost region's kind when its `{` is unclosed. An impl
    /// or interface body also needs its first member indented: with
    /// column-1 members a column-1 item line is no sign of a missing `}`,
    /// and the stack pass cannot tell which `}` is missing.
    pub(crate) fn mark_if_unclosed(&mut self, kind: RegionKind) {
        let indented = || !self.at_column_one(self.cur.current_index());
        if self.body_unclosed() && (kind != RegionKind::Members || indented()) {
            self.cur.mark_kind(kind);
        }
    }

    /// Whether the current token is a `}` that the indentation pass paired
    /// with a `{` other than the innermost region's (note 067): that region
    /// is unclosed there, and the `}` is left to its owner.
    fn at_repaired_closer(&self) -> bool {
        let opener = self.cur.region().and_then(|r| r.opener);
        self.repaired_partner(self.cur.current_index())
            .is_some_and(|o| Some(o) != opener)
    }

    /// Whether the current statement or arm starts on a line at or left of
    /// the indentation of the innermost region's `{` line, while that `{`
    /// has no `}`: by indentation it is not in that body (note 067).
    pub(crate) fn stmt_outside_body(&self) -> bool {
        let opener = self.cur.region().and_then(|r| r.opener);
        self.body_unclosed()
            && opener.is_some_and(|o| self.indent_of(self.stmt_start) <= self.indent_of(o))
    }

    /// The `{` the indentation pass paired raw token `i` with, when `i` is
    /// a `}` it paired differently from the plain pass.
    pub(crate) fn repaired_partner(&self, i: usize) -> Option<usize> {
        let r = &self.unmatched_braces.repaired;
        r.binary_search_by_key(&i, |&(c, _)| c)
            .ok()
            .and_then(|n| r.get(n))
            .map(|&(_, o)| o)
    }

    /// The last token before raw index `before` on a line indented deeper
    /// than `opener`'s, or `opener`: where the `}` of a body that ends at
    /// a re-paired `}` goes (note 067). A line at the opener's indentation
    /// is not the body's, as the indentation pass read it.
    fn last_deeper_token(&self, opener: usize, before: usize) -> usize {
        let width = self.indent_of(opener);
        (opener + 1..before)
            .rev()
            .find(|&t| {
                !matches!(
                    self.cur.raw_kind(t),
                    TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
                ) && self.indent_of(t) > width
            })
            .unwrap_or(opener)
    }

    /// Whether raw token `i` starts its line at or left of the indentation
    /// of the line holding the innermost region's `{`, when no `}` pairs
    /// with that `{` (note 067): a method missing its `}` ends at the next
    /// member, indented as the method is.
    fn left_of_unclosed_opener(&self, i: usize) -> bool {
        let opener = self.cur.region().and_then(|r| r.opener);
        self.body_unclosed()
            && self.cur.at_line_start(i)
            && opener.is_some_and(|o| self.indent_of(i) <= self.indent_of(o))
    }

    /// The width of the leading whitespace on the line raw token `i` is on.
    fn indent_of(&self, i: usize) -> usize {
        indent_at(&self.lines, self.span_at(i).start as usize).width
    }

    /// Whether raw token `i` starts at column 1.
    fn at_column_one(&self, i: usize) -> bool {
        let at = self.span_at(i).start as usize;
        at == 0 || self.src.get(at.saturating_sub(1)..at) == Some("\n")
    }

    /// The keyword the current token is, when it starts an item or a
    /// statement. `fn` counts only before a name, so a lambda on its own
    /// line does not; `let` starts a statement (a constant is an item too,
    /// but the keyword cannot tell which).
    pub(crate) fn line_keyword(&self) -> Option<LineKeyword> {
        if self.capability_type(0) {
            return Some(LineKeyword::Item);
        }
        let TokenKind::Keyword(k) = self.current() else {
            return None;
        };
        if item_keyword(k, self.nth(1)) {
            return Some(LineKeyword::Item);
        }
        match k {
            Keyword::Let
            | Keyword::Var
            | Keyword::For
            | Keyword::While
            | Keyword::Return
            | Keyword::Break
            | Keyword::Continue
            | Keyword::Assert
            | Keyword::Guard => Some(LineKeyword::Stmt),
            _ => None,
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
            // A parser error held back behind a lexer error: the hold has
            // a parser error behind it now (note 404, 1177).
            self.lex_hold = None;
            return false;
        }
        self.holding = true;
        self.diags.push(d);
        true
    }

    /// Reports `d`, a rule broken by a complete tree, without holding
    /// later diagnostics back: nothing cascades from it. Skipped while a
    /// syntax error is being held, whose cause comes first.
    pub(crate) fn report_rule(&mut self, d: Diagnostic) {
        if !self.holding && !self.cur.is_stopped() {
            self.diags.push(d);
        }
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
        // A `}` the indentation pass gave to an enclosing `{`, met by a
        // statement or arm the indentation puts outside the body that ends
        // there: that body's E0051 is the cause (note 067).
        if self.holding || (self.at_repaired_closer() && self.stmt_outside_body()) {
            // Held back behind a lexer error: the hold has a parser error
            // behind it now (note 404, 1177).
            self.lex_hold = None;
            return;
        }
        if k == TokenKind::Error || self.after_lone_cr(i) {
            self.holding = true;
            return;
        }
        let span = self.span_at(i);
        let d = match idioms::idiom_at(self, i) {
            Some(d) => d,
            None if matches!(
                k,
                TokenKind::Punct(Punct::DotDot | Punct::DotDotLt | Punct::DotDotEq)
            ) =>
            {
                Diagnostic::error(
                    "syntax-range-value-forbidden",
                    span,
                    "a range is not a value: ranges appear only in `for` headers, patterns and \
                     refinements",
                )
            }
            None => Diagnostic::error(
                "syntax-token-unexpected",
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

    /// Whether the lexer reported a broken text literal on the line of raw
    /// token `i`.
    /// Whether the lexer reported a broken text literal between raw tokens
    /// `a` and `b`: an E0051 there may be its consequence.
    fn text_error_between(&self, a: usize, b: usize) -> bool {
        if self.rest_is_string {
            return true;
        }
        let (start, end) = (self.span_at(a).start, self.span_at(b).start);
        let first = self.text_errors.partition_point(|&e| e < start);
        self.text_errors.get(first).is_some_and(|&e| e < end)
    }

    pub(crate) fn text_error_on_line(&self, i: usize) -> bool {
        if self.rest_is_string {
            return true;
        }
        let at = self.span_at(i).start as usize;
        let start = self
            .src
            .get(..at)
            .and_then(|s| s.rfind('\n'))
            .map_or(0, |n| n + 1);
        let end = self
            .src
            .get(at..)
            .and_then(|s| s.find('\n'))
            .map_or(self.src.len(), |n| at + n);
        let first = self.text_errors.partition_point(|&e| (e as usize) < start);
        self.text_errors
            .get(first)
            .is_some_and(|&e| e as usize <= end)
    }

    /// A new item or statement begins: diagnostics are reported again once
    /// it consumes a token.
    pub(crate) fn release(&mut self) {
        let here = self.cur.current_index();
        // The line where a region was reported unclosed is read in the
        // wrong region, so its errors are that E0051's (note 053); unless
        // that region was a bracket ended by this keyword line (#418).
        self.release_pending = self.unclosed_at != Some(here) || self.unclosed_before_keyword_line;
        self.stmt_start = here;
    }

    /// A new match arm begins: diagnostics are reported again at once,
    /// since an arm that fails on its first token consumes none.
    pub(crate) fn release_now(&mut self) {
        self.holding = false;
        self.lex_hold = None;
        self.release_pending = false;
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

/// How each line of a [`line_seq`] ends.
#[derive(Clone, Copy)]
pub(crate) enum LineEnd {
    /// An item, member or statement: a significant newline, a `;` (E0031)
    /// or the closer; `what` names it in the E0050 for anything else. Its
    /// diagnostics resume once it consumes a token.
    Line(&'static str),
    /// A match arm, which ends itself with `,` (E0053). Its diagnostics
    /// resume at once: an arm that fails on its first token consumes none,
    /// and each bad arm is its own cause.
    Arm,
}

/// One item, member, statement or arm per line, up to the region's closer
/// or a line that ends the region. Blank lines are skipped. A line that
/// consumes nothing goes into an `Error` node, so the loop always moves.
pub(crate) fn line_seq(p: &mut Parser<'_>, end: LineEnd, mut one: impl FnMut(&mut Parser<'_>)) {
    loop {
        if p.at_any_closer() || p.at_region_break() {
            break;
        }
        if p.at(TokenKind::Newline) {
            p.bump();
            continue;
        }
        match end {
            LineEnd::Line(_) => p.release(),
            LineEnd::Arm => p.release_now(),
        }
        let before = p.cur.pos();
        one(p);
        if p.cur.pos() == before {
            match end {
                LineEnd::Line(_) => recover::skip_line(p),
                LineEnd::Arm => recover::skip_arm(p),
            }
            continue;
        }
        if let LineEnd::Line(what) = end {
            recover::end_of_line(p, what);
        }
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
/// a block comment (E0049) or a byte order mark (E0018) is a comment there:
/// it fills no slot, and its diagnostic is already reported. The lexer's
/// tokens are borrowed unless one of those is present.
pub(crate) fn view<'a>(src: &str, tokens: &'a [Token]) -> Cow<'a, [Token]> {
    let as_comment = |t: &Token| {
        t.kind == TokenKind::Error && {
            let text = src.get(t.span.range()).unwrap_or_default();
            text.starts_with("/*") || text == "\u{FEFF}"
        }
    };
    if !tokens.iter().any(as_comment) {
        return Cow::Borrowed(tokens);
    }
    let mut owned = tokens.to_vec();
    for t in &mut owned {
        if as_comment(t) {
            t.kind = TokenKind::Comment;
        }
    }
    Cow::Owned(owned)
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

/// The braces no `}` pairs, as `unmatched_braces` finds them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Unpaired {
    /// The raw indices of the `{` tokens with no matching `}`, ascending.
    pub(crate) open: Vec<usize>,
    /// Each `}` whose indentation pairing skipped open `{` entries to pair
    /// an enclosing one, with that `{`, by `}` ascending: a body whose `{`
    /// is marked ends before one of these (notes 067, 347).
    pub(crate) repaired: Vec<(usize, usize)>,
}

/// The braces no `}` pairs.
///
/// One stack pass over the braces, ignoring every other bracket, marks the
/// outermost `{` left over. When it leaves some, a second pass pairs by
/// indentation, so the body actually missing its `}` is the one marked
/// (notes 067, 347). That pass reads only the braces after the last point
/// where the plain stack was empty: a balanced prefix, like a balanced
/// file, is never read for indentation, and neither is a balanced tail
/// (note 381) nor a balanced item between unclosed ones (note 404). Widths are compared in bytes, so
/// the plain result stands when those brace lines mix tab and space
/// indentation, and also unless every `}` paired differently:
/// - pairs some `{`, and the line after it does not go on the body;
/// - pairs a `{` the plain pass left over, or the plain partner of a later
///   `}` that also pairs differently (a chain of re-pairings);
/// - when it pairs the top of the stack and starts its line, sits at its
///   `{`'s width (a mid-line `}`'s indentation is never read).
pub(crate) fn unmatched_braces(tokens: &[Token], lines: &[Line]) -> Unpaired {
    let plain = pair_braces(tokens, 0, &[], |_| Indent::default());
    let plain_only = Unpaired {
        open: plain.open.clone(),
        repaired: Vec::new(),
    };
    if plain.open.is_empty() {
        return plain_only;
    }
    let from = plain.settled;
    let indent = |i: usize| {
        let at = tokens.get(i).map_or(0, |t| t.span.start as usize);
        indent_at(lines, at)
    };
    let to = balanced_tail(tokens, from, indent);
    let kept = balanced_items(tokens, from, to, indent);
    let is_kept = |i: usize| in_ranges(&kept, i);
    let brace_lines = || {
        tokens
            .iter()
            .enumerate()
            .take(to)
            .skip(from)
            .filter(|&(i, _)| !is_kept(i))
            .filter(|(_, t)| matches!(t.kind, TokenKind::Punct(Punct::LBrace | Punct::RBrace)))
            .map(|(i, _)| indent(i))
    };
    let tab = brace_lines().any(|d| d.tab);
    let space = brace_lines().any(|d| d.space);
    if tab && space {
        return plain_only;
    }
    // A line indented deeper than a re-paired `}` right after it, or in
    // the other style than the brace lines, says the body the `}` was
    // given to goes on: the `}` is misindented, not the end of that body.
    let body_goes_on = |close: usize| {
        let width = indent(close).width;
        tokens
            .iter()
            .enumerate()
            .skip(close + 1)
            .find(|(_, t)| {
                !matches!(
                    t.kind,
                    TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
                )
            })
            .is_some_and(|(j, _)| {
                let next = indent(j);
                let other_style = if tab { next.space } else { space && next.tab };
                next.starts_line && (next.width > width || other_style)
            })
    };
    let by_indent = pair_braces(tokens.get(..to).unwrap_or(tokens), from, &kept, indent);
    let read = plain
        .pairs
        .iter()
        .filter(|p| p.close >= from && !is_kept(p.close));
    let differs: Vec<(&Pair, &Pair)> = read
        .zip(&by_indent.pairs)
        .filter(|(was, now)| was.open != now.open)
        .collect();
    // Whether `{` `o` is the plain partner of a differing `}` after `after`.
    let chained = |o: usize, after: usize| {
        differs
            .iter()
            .any(|(was, _)| was.open == Some(o) && was.close > after)
    };
    for &(_, now) in &differs {
        let Some(o) = now.open else {
            return plain_only;
        };
        let partner_free = plain.open.binary_search(&o).is_ok() || chained(o, now.close);
        let here = indent(now.close);
        // A `}` that left entries over pairs a `{` at its own width.
        let at_width = !here.starts_line || here.width == indent(o).width;
        if !partner_free || !at_width || body_goes_on(now.close) {
            return plain_only;
        }
    }
    Unpaired {
        open: by_indent.open,
        repaired: differs
            .iter()
            .filter(|(_, now)| now.drained)
            .filter_map(|(_, now)| now.open.map(|o| (now.close, o)))
            .collect(),
    }
}

/// The raw index where a brace-balanced tail of the file starts at an item
/// keyword at column 1, the earliest one from `from`, or the token
/// count when there is none. The plain pairing of a balanced tail is its
/// own, so the indentation pass need not read it (note 381): a balanced
/// item after the unclosed one is never read for indentation, as a
/// balanced prefix is not.
fn balanced_tail(tokens: &[Token], from: usize, indent: impl Fn(usize) -> Indent) -> usize {
    // Walking back, `depth` counts the `}` not yet paired; a `{` with none
    // to pair is unclosed in every longer tail.
    let mut depth = 0usize;
    let mut tail = tokens.len();
    for (i, t) in tokens.iter().enumerate().skip(from).rev() {
        match t.kind {
            TokenKind::Punct(Punct::RBrace) => depth += 1,
            TokenKind::Punct(Punct::LBrace) => match depth.checked_sub(1) {
                Some(d) => depth = d,
                None => break,
            },
            TokenKind::Newline | TokenKind::Eof => continue,
            _ => {}
        }
        if depth == 0 && item_start_at(tokens, &indent, i) {
            tail = i;
        }
    }
    tail
}

/// The items between raw indices `from` and `to` that are brace-balanced
/// on their own, each from an item keyword at column 1 up to the next one
/// (or `to`). Their plain pairing is their own, so the indentation pass
/// skips them (note 404): a balanced item between two unclosed ones is not
/// read for indentation, as a balanced tail is not.
fn balanced_items(
    tokens: &[Token],
    from: usize,
    to: usize,
    indent: impl Fn(usize) -> Indent,
) -> Vec<Range<usize>> {
    let starts: Vec<usize> = (from..to)
        .filter(|&i| item_start_at(tokens, &indent, i))
        .collect();
    let ends = starts.iter().skip(1).copied().chain(std::iter::once(to));
    starts
        .iter()
        .zip(ends)
        .map(|(&s, e)| s..e)
        .filter(|r| {
            let mut depth = 0usize;
            for t in tokens.get(r.clone()).unwrap_or_default() {
                match t.kind {
                    TokenKind::Punct(Punct::LBrace) => depth += 1,
                    TokenKind::Punct(Punct::RBrace) => match depth.checked_sub(1) {
                        Some(d) => depth = d,
                        None => return false,
                    },
                    _ => {}
                }
            }
            depth == 0
        })
        .collect()
}

/// Whether raw token `i` is an item keyword at column 1, where
/// `balanced_tail` and `balanced_items` may start a piece of the file.
fn item_start_at(tokens: &[Token], indent: &impl Fn(usize) -> Indent, i: usize) -> bool {
    starts_item(tokens, i) && {
        let here = indent(i);
        here.starts_line && here.width == 0
    }
}

/// Whether `i` lies in one of `ranges`, which are ascending and disjoint.
fn in_ranges(ranges: &[Range<usize>], i: usize) -> bool {
    let n = ranges.partition_point(|r| r.end <= i);
    ranges.get(n).is_some_and(|r| r.contains(&i))
}

/// Whether keyword `k`, followed by a token of kind `next`, starts an
/// item: `fn` only before a name or the type that owns it, so a lambda on
/// its own line does not.
fn item_keyword(k: Keyword, next: TokenKind) -> bool {
    match k {
        Keyword::Fn => matches!(next, TokenKind::Lower | TokenKind::Upper),
        Keyword::Type
        | Keyword::Resource
        | Keyword::Pub
        | Keyword::Impl
        | Keyword::Interface
        | Keyword::Bench
        | Keyword::Foreign
        | Keyword::Law
        | Keyword::Module
        | Keyword::Import => true,
        _ => false,
    }
}

/// Whether raw token `i` starts an item, as [`Parser::line_keyword`] reads
/// one: a comment or a statement at column 1 inside a body does not end
/// that body's part of the file. A name before `type` counts whatever it is,
/// since only `capability` may stand there.
fn starts_item(tokens: &[Token], i: usize) -> bool {
    let next = tokens.get(i + 1).map_or(TokenKind::Eof, |t| t.kind);
    match tokens.get(i).map(|t| t.kind) {
        Some(TokenKind::Keyword(k)) => item_keyword(k, next),
        Some(TokenKind::Lower) => next == TokenKind::Keyword(Keyword::Type),
        _ => false,
    }
}

/// The indentation of a line, as far as a token on it is concerned.
#[derive(Clone, Copy, Default)]
struct Indent {
    /// The width in bytes of the line's leading spaces and tabs.
    width: usize,
    /// Whether that leading whitespace holds a tab.
    tab: bool,
    /// Whether that leading whitespace holds a space.
    space: bool,
    /// Whether only that whitespace precedes the token.
    starts_line: bool,
}

/// One line of the source: where it starts, and its leading whitespace.
#[derive(Clone, Copy)]
pub(crate) struct Line {
    start: usize,
    indent: Indent,
}

/// The indentation of the line byte `at` is on, from the line table.
fn indent_at(lines: &[Line], at: usize) -> Indent {
    let n = lines.partition_point(|l| l.start <= at);
    let Some(line) = n.checked_sub(1).and_then(|k| lines.get(k)) else {
        return Indent::default();
    };
    Indent {
        starts_line: at <= line.start + line.indent.width,
        ..line.indent
    }
}

/// Each line of `src`, with its leading spaces and tabs measured once.
pub(crate) fn lines(src: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut start = 0;
    for text in src.split('\n') {
        let width = text.len() - text.trim_start_matches([' ', '\t']).len();
        let lead = text.as_bytes().iter().take(width);
        out.push(Line {
            start,
            indent: Indent {
                width,
                tab: lead.clone().any(|&b| b == b'\t'),
                space: lead.clone().any(|&b| b == b' '),
                starts_line: true,
            },
        });
        start += text.len() + 1;
    }
    out
}

/// One `}` of a stack pass, with the `{` it pairs.
struct Pair {
    close: usize,
    open: Option<usize>,
    /// Whether open entries above that `{` were left over to pair it.
    drained: bool,
}

/// One stack pass's result: each `}` with the `{` it pairs, in order, the
/// `{` left over, ascending, and the raw index after the last `}` that
/// emptied the stack (0 when none did).
struct Pairing {
    pairs: Vec<Pair>,
    open: Vec<usize>,
    settled: usize,
}

/// One stack pass over the braces from raw index `from`. A `}` that starts
/// its line pairs with the nearest open `{` whose line is indented as its
/// own is, when the top one's line is indented deeper: the entries above
/// are left over. Any other `}` pairs with the top. Braces in `skip`
/// (ascending, disjoint ranges) are not read. With `Indent::default()` for
/// every token and nothing skipped this is the plain pass.
fn pair_braces(
    tokens: &[Token],
    from: usize,
    skip: &[Range<usize>],
    indent: impl Fn(usize) -> Indent,
) -> Pairing {
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut out = Pairing {
        pairs: Vec::new(),
        open: Vec::new(),
        settled: from,
    };
    for (i, t) in tokens.iter().enumerate().skip(from) {
        if in_ranges(skip, i) {
            continue;
        }
        match t.kind {
            TokenKind::Punct(Punct::LBrace) => open.push((i, indent(i).width)),
            TokenKind::Punct(Punct::RBrace) => {
                let here = indent(i);
                let deeper = open.last().is_some_and(|&(_, top)| top > here.width);
                let mut drained = false;
                if here.starts_line
                    && deeper
                    && let Some(pos) = open.iter().rposition(|&(_, w)| w == here.width)
                {
                    out.open.extend(open.drain(pos + 1..).map(|(o, _)| o));
                    drained = true;
                }
                out.pairs.push(Pair {
                    close: i,
                    open: open.pop().map(|(o, _)| o),
                    drained,
                });
                if open.is_empty() {
                    out.settled = i + 1;
                }
            }
            _ => {}
        }
    }
    out.open.extend(open.into_iter().map(|(o, _)| o));
    out.open.sort_unstable();
    out
}

#[cfg(test)]
pub(crate) mod tests;
