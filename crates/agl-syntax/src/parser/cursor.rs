//! The token cursor and the newline rule (spec section 1, IMP-3).
//!
//! The cursor walks the lexer's tokens and yields significant ones. Comments
//! and doc comments are skipped. Lexer error tokens are significant (they
//! fill a slot, note 002), but never continue a line; block comments and a
//! byte order mark reach the cursor as comments (see `parser::view`). A newline is skipped in
//! an Insensitive region; in a Sensitive region it is significant unless the
//! line continues:
//! - the last token the parser bumped continues the line (its role, chosen
//!   by the parser at `bump`), or
//! - the next significant token after the run of newlines is `.`, `|` or
//!   `else`, or the current region's closer (gap 11).
//!
//! A bumped newline continues the line, so a run of newlines is one end.
//! The position is resolved once per bump or region change and cached.

use super::region::{Mode, Region, RegionKind};
use crate::token::{Keyword, Punct, Token, TokenKind};
use std::cell::Cell;

/// Looks allowed since the last bump before the cursor reports `Eof`.
pub(crate) const FUEL: u32 = 1_000;

#[cfg(test)]
thread_local! {
    /// The raw tokens the cursor has stepped over while resolving, on this
    /// thread: a count of work for tests, free of the clock.
    pub(crate) static RESOLVE_STEPS: Cell<u64> = const { Cell::new(0) };
}

pub(crate) struct Cursor<'t> {
    tokens: &'t [Token],
    /// The next raw token not yet consumed.
    pos: usize,
    /// Whether the last bumped token continues the line.
    last_continues: bool,
    /// The raw index of the current significant token.
    cur: usize,
    regions: Vec<Region>,
    stuck: Cell<u32>,
    out_of_fuel: Cell<bool>,
    stopped: bool,
}

/// Whether `kind`, as the last token on a line, continues the line in its
/// default role. The parser overrides this for a `>` that closes type
/// arguments, a prefix `-`, and a `..` with no upper bound.
pub(crate) fn continues(kind: TokenKind) -> bool {
    match kind {
        TokenKind::Punct(p) => matches!(
            p,
            Punct::Plus
                | Punct::Minus
                | Punct::Star
                | Punct::Slash
                | Punct::Percent
                | Punct::EqEq
                | Punct::NotEq
                | Punct::Lt
                | Punct::Le
                | Punct::Gt
                | Punct::Ge
                | Punct::AndAnd
                | Punct::OrOr
                | Punct::Pipe
                | Punct::Eq
                | Punct::Comma
                | Punct::Colon
                | Punct::Arrow
                | Punct::FatArrow
                | Punct::DotDot
                | Punct::DotDotLt
                | Punct::DotDotEq
                | Punct::LParen
                | Punct::LBracket
                | Punct::LBrace
        ),
        TokenKind::InterpOpen | TokenKind::Newline | TokenKind::DocComment => true,
        _ => false,
    }
}

fn is_trivia(kind: TokenKind) -> bool {
    matches!(kind, TokenKind::Comment | TokenKind::DocComment)
}

impl<'t> Cursor<'t> {
    pub(crate) fn new(tokens: &'t [Token]) -> Self {
        let mut c = Cursor {
            tokens,
            pos: 0,
            last_continues: true,
            cur: 0,
            regions: Vec::new(),
            stuck: Cell::new(0),
            out_of_fuel: Cell::new(false),
            stopped: false,
        };
        c.resolve_cache();
        c
    }

    pub(crate) fn raw_kind(&self, i: usize) -> TokenKind {
        self.tokens.get(i).map_or(TokenKind::Eof, |t| t.kind)
    }

    fn look(&self) -> bool {
        if self.stopped {
            return false;
        }
        let n = self.stuck.get().saturating_add(1);
        self.stuck.set(n);
        if n > FUEL {
            self.out_of_fuel.set(true);
            return false;
        }
        true
    }

    /// The current significant token's kind. Costs one unit of fuel.
    pub(crate) fn current(&self) -> TokenKind {
        if !self.look() {
            return TokenKind::Eof;
        }
        self.raw_kind(self.cur)
    }

    /// The raw index of the current significant token.
    pub(crate) fn current_index(&self) -> usize {
        self.cur
    }

    /// The next raw token not yet consumed.
    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    /// The kind `n` significant tokens past the current one, taking each
    /// token in between in its default role.
    pub(crate) fn nth(&self, n: usize) -> TokenKind {
        if !self.look() {
            return TokenKind::Eof;
        }
        self.raw_kind(self.nth_index(n))
    }

    /// The raw index of the token [`Cursor::nth`] reads.
    pub(crate) fn nth_index(&self, n: usize) -> usize {
        let mut i = self.cur;
        for _ in 0..n {
            let k = self.raw_kind(i);
            if k == TokenKind::Eof {
                break;
            }
            i = self.resolve(i + 1, continues(k));
        }
        i
    }

    /// The significant token at or after raw index `from`, when the token
    /// before it continues the line or not.
    pub(crate) fn kind_from(&self, from: usize, last_continues: bool) -> TokenKind {
        self.raw_kind(self.resolve(from, last_continues))
    }

    /// The raw index of that significant token.
    pub(crate) fn index_from(&self, from: usize, last_continues: bool) -> usize {
        self.resolve(from, last_continues)
    }

    /// Consumes the current token. `cont` is its role: whether it continues
    /// the line when it ends one.
    pub(crate) fn bump(&mut self, cont: bool) -> usize {
        let i = self.cur;
        self.bump_raw(i, cont);
        i
    }

    /// Consumes raw token `i`, which lies at or after `pos`.
    pub(crate) fn bump_raw(&mut self, i: usize, cont: bool) {
        self.skip_raw(i, cont);
        self.resolve_cache();
    }

    /// Consumes raw token `i` as [`Cursor::bump_raw`] does, but leaves the
    /// current token unresolved: a run of consumed tokens ends with a
    /// `bump_raw`, which resolves once for the run. Until then the current
    /// token is stale.
    pub(crate) fn skip_raw(&mut self, i: usize, cont: bool) {
        self.pos = i.saturating_add(1);
        self.last_continues = cont;
        self.stuck.set(0);
    }

    pub(crate) fn out_of_fuel(&self) -> bool {
        self.out_of_fuel.get()
    }

    /// After a stop, every look answers `Eof`.
    pub(crate) fn stop(&mut self) {
        self.stopped = true;
        self.pos = self.tokens.len();
        self.cur = self.tokens.len();
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped
    }

    pub(crate) fn len(&self) -> usize {
        self.tokens.len()
    }

    pub(crate) fn push_region(&mut self, r: Region) {
        self.regions.push(r);
        self.resolve_cache();
    }

    /// Pops the innermost region. Unwinding is progress: each open region
    /// is popped once, so the looks spent closing it are not stuck steps.
    pub(crate) fn pop_region(&mut self) {
        self.regions.pop();
        self.stuck.set(0);
        self.resolve_cache();
    }

    /// Sets what the innermost region holds.
    pub(crate) fn mark_kind(&mut self, kind: RegionKind) {
        if let Some(r) = self.regions.last_mut() {
            r.kind = kind;
        }
    }

    pub(crate) fn region(&self) -> Option<&Region> {
        self.regions.last()
    }

    /// Every open region, outermost first.
    pub(crate) fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// Whether raw token `i` is the first significant token on its line.
    pub(crate) fn at_line_start(&self, i: usize) -> bool {
        let mut j = i;
        while let Some(k) = j.checked_sub(1) {
            match self.raw_kind(k) {
                TokenKind::Newline => return true,
                k2 if is_trivia(k2) => j = k,
                _ => return false,
            }
        }
        true
    }

    /// The raw index of the next token after `i` when it lies on the same
    /// line and is not a comment.
    pub(crate) fn next_on_line(&self, i: usize) -> Option<usize> {
        let j = i + 1;
        match self.raw_kind(j) {
            TokenKind::Newline | TokenKind::Eof | TokenKind::Comment | TokenKind::DocComment => {
                None
            }
            _ => Some(j),
        }
    }

    /// The raw index of the significant token before `i` on the same line.
    pub(crate) fn prev_on_line(&self, i: usize) -> Option<usize> {
        let mut j = i;
        while let Some(k) = j.checked_sub(1) {
            match self.raw_kind(k) {
                TokenKind::Newline => return None,
                k2 if is_trivia(k2) => j = k,
                _ => return Some(k),
            }
        }
        None
    }

    fn resolve_cache(&mut self) {
        if self.stopped {
            return;
        }
        self.cur = self.resolve(self.pos, self.last_continues);
    }

    /// The raw index of the first significant token at or after `from`.
    fn resolve(&self, from: usize, last_continues: bool) -> usize {
        let (mode, closer) = self
            .regions
            .last()
            .map_or((Mode::Sensitive, TokenKind::Eof), |r| (r.mode, r.closer));
        let mut i = from;
        loop {
            #[cfg(test)]
            RESOLVE_STEPS.with(|s| s.set(s.get() + 1));
            let k = self.raw_kind(i);
            if is_trivia(k) {
                i += 1;
                continue;
            }
            if k != TokenKind::Newline {
                return i;
            }
            if mode == Mode::Insensitive || last_continues {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            while matches!(self.raw_kind(j), TokenKind::Newline) || is_trivia(self.raw_kind(j)) {
                j += 1;
            }
            let next = self.raw_kind(j);
            let joins = matches!(
                next,
                TokenKind::Punct(Punct::Dot | Punct::Pipe) | TokenKind::Keyword(Keyword::Else)
            ) || next == closer;
            return if joins { j } else { i };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;

    /// The kinds of the significant tokens, bumping each in its default role
    /// inside one region of `mode` closed by `closer`.
    fn walk(src: &str, mode: Mode, closer: TokenKind) -> Vec<String> {
        let lexed = lex(src);
        let mut c = Cursor::new(&lexed.tokens);
        c.push_region(Region {
            mode,
            closer,
            opener: None,
            kind: RegionKind::Plain,
        });
        let mut out = Vec::new();
        loop {
            let i = c.current_index();
            let k = c.current();
            if k == TokenKind::Eof {
                break;
            }
            let t = &lexed.tokens[i];
            out.push(if k == TokenKind::Newline {
                "NL".to_string()
            } else {
                src.get(t.span.range()).unwrap().to_string()
            });
            c.bump(continues(k));
        }
        out
    }

    fn sens(src: &str) -> String {
        walk(src, Mode::Sensitive, TokenKind::Eof).join(" ")
    }

    #[test]
    fn newline_ends_a_line() {
        assert_eq!(sens("a\nb"), "a NL b");
    }

    #[test]
    fn runs_of_newlines_and_comments_collapse() {
        assert_eq!(sens("a\n\n// c\n\nb"), "a NL b");
    }

    #[test]
    fn trailing_operator_continues() {
        assert_eq!(sens("a +\nb"), "a + b");
        assert_eq!(sens("x =\n1"), "x = 1");
        assert_eq!(sens("f(\n"), "f (");
        assert_eq!(sens("a,\nb"), "a , b");
        assert_eq!(sens("a ->\nb"), "a -> b");
    }

    #[test]
    fn leading_dot_pipe_else_continue() {
        assert_eq!(sens("a\n.b"), "a . b");
        assert_eq!(sens("a\n| B"), "a | B");
        assert_eq!(sens("}\nelse"), "} else");
        assert_eq!(sens("a\n// c\n.b"), "a . b");
        assert_eq!(sens("a\n/// d\n| B"), "a | B");
    }

    #[test]
    fn postfix_and_prefix_do_not_continue() {
        assert_eq!(sens("a?\nb"), "a ? NL b");
        assert_eq!(sens("a.\nb"), "a . NL b");
        assert_eq!(sens("!\nb"), "! NL b");
    }

    #[test]
    fn newline_before_closer_is_not_significant() {
        let v = walk("a\n}", Mode::Sensitive, TokenKind::Punct(Punct::RBrace));
        assert_eq!(v.join(" "), "a }");
        assert_eq!(sens("a\n}"), "a NL }");
    }

    #[test]
    fn insensitive_region_skips_newlines() {
        let v = walk("a\nb\n\nc", Mode::Insensitive, TokenKind::Eof);
        assert_eq!(v.join(" "), "a b c");
    }

    #[test]
    fn closing_angle_role_does_not_continue() {
        let lexed = lex("a>\n(c)");
        let mut c = Cursor::new(&lexed.tokens);
        c.bump(false);
        c.bump(false);
        assert_eq!(c.current(), TokenKind::Newline);
        let lexed = lex("a >\nc");
        let mut c = Cursor::new(&lexed.tokens);
        c.bump(false);
        c.bump(continues(TokenKind::Punct(Punct::Gt)));
        assert_eq!(c.current(), TokenKind::Lower);
    }

    #[test]
    fn nth_looks_past_a_continuation() {
        let lexed = lex("A\n| B");
        let c = Cursor::new(&lexed.tokens);
        assert_eq!(c.nth(1), TokenKind::Punct(Punct::Pipe));
        let lexed = lex("A\nB");
        let c = Cursor::new(&lexed.tokens);
        assert_eq!(c.nth(1), TokenKind::Newline);
    }

    #[test]
    fn fuel_runs_out_without_bumps() {
        let lexed = lex("a");
        let c = Cursor::new(&lexed.tokens);
        for _ in 0..FUEL {
            assert_eq!(c.current(), TokenKind::Lower);
        }
        assert_eq!(c.current(), TokenKind::Eof);
        assert!(c.out_of_fuel());
    }
}
