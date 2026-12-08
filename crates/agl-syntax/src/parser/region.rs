//! Newline regions (spec section 1) and the shared depth limit.
//!
//! Brackets, type arguments and parameters `< >`, text interpolation and the
//! `fn` header of a FnDecl or Lambda are Insensitive. Blocks, record and
//! match bodies, `impl` and `interface` bodies and the root are Sensitive.
//! A region is entered only through [`Parser::with_region`], which pops it
//! on every path.
//!
//! Depth counts open regions below the root, plus each link of a `FnType`
//! return chain and each `if` condition and `match` scrutinee, the
//! recursions that open no region. Each nesting level of a production
//! therefore costs one. Past [`MAX_DEPTH`] the parser
//! reports E0059 once, wraps the rest of the input in `Error` and stops.

use super::Parser;
use crate::diag::Diagnostic;
use crate::syntax_kind::SyntaxKind;
use crate::token::TokenKind;

/// How deeply the parser nests regions before it stops with a
/// diagnostic: a tree it builds is never deeper.
pub const MAX_DEPTH: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Sensitive,
    Insensitive,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Region {
    pub(crate) mode: Mode,
    /// The token that ends the region: `)`, `]`, `}`, `>`, the interpolation
    /// close, the body's `{` for a `fn` header, or `Eof` for the root.
    pub(crate) closer: TokenKind,
    /// The raw index of the token that opened it, for E0051.
    pub(crate) opener: Option<usize>,
    /// Which lines end the region although they are not its closer.
    pub(crate) kind: RegionKind,
}

/// What a Sensitive region holds, which decides the lines that end it when
/// its closer is missing (note 053). Apart from `Block` (R3) and `Select`'s
/// `else =>` rule, a kind is set only when the body's `{` has no matching
/// `}` anywhere in the file, so no break fires on a closed body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RegionKind {
    /// Brackets, `< >`, interpolation, a `fn` header, the root, and a
    /// closed match, record, impl or interface body.
    Plain,
    /// A `Block`: a line starting at column 1 with an item keyword (R3);
    /// when its `{` is unclosed, also one starting at or left of the
    /// opener line's indentation (note 067).
    Block,
    /// An unclosed match body: a line starting with an item keyword or
    /// `let`, at any column.
    Arms,
    /// A select body: an `if` arm body stops before `else =>` (RS-8). When
    /// its `{` is unclosed, it also breaks as `Arms` does.
    Select { unclosed: bool },
    /// An unclosed record type's fields: a line starting with an item or a
    /// statement keyword, at any column.
    Record,
    /// An unclosed impl or interface body: a line starting at column 1 with
    /// an item keyword, unless another region was reported unclosed at
    /// that token.
    Members,
}

impl Parser<'_> {
    /// Runs `f` inside a region. The region is popped on every path.
    pub(crate) fn with_region<R>(
        &mut self,
        mode: Mode,
        closer: TokenKind,
        opener: Option<usize>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.enter_depth();
        self.cur.push_region(Region {
            mode,
            closer,
            opener,
            kind: RegionKind::Plain,
        });
        let r = f(self);
        self.cur.pop_region();
        self.leave_depth();
        r
    }

    /// Pushes the root region, which does not count toward the depth.
    pub(crate) fn root_region(&mut self) {
        self.cur.push_region(Region {
            mode: Mode::Sensitive,
            closer: TokenKind::Eof,
            opener: None,
            kind: RegionKind::Plain,
        });
    }

    pub(crate) fn enter_depth(&mut self) {
        self.depth = self.depth.saturating_add(1);
        if self.depth > MAX_DEPTH && !self.cur.is_stopped() {
            self.too_deep();
        }
    }

    pub(crate) fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    /// E0059, then everything left goes into one `Error` node.
    fn too_deep(&mut self) {
        let at = self.span_at(self.cur.current_index());
        self.diags.push(Diagnostic::error(
            "syntax-nesting-excessive",
            at,
            format!("nesting is deeper than {MAX_DEPTH} levels"),
        ));
        let m = self.start();
        let mut i = self.cur.pos();
        while i < self.cur.len() {
            if self.cur.raw_kind(i) != TokenKind::Eof {
                self.push_token(i);
            }
            i += 1;
        }
        m.complete(self, SyntaxKind::Error);
        self.cur.stop();
    }
}
