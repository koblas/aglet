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

pub(crate) const MAX_DEPTH: u32 = 256;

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
    /// A `Block`: a line starting at column 1 with an item keyword ends it.
    pub(crate) block: bool,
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
            block: false,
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
            block: false,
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
            "E0059",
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
