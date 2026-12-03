//! Read access to one parsed file: node children, tokens and their text.
//!
//! Every accessor is total. A node or token index that does not exist gives
//! `None` or an empty list, never a panic.

use agl_syntax::{
    Child, Keyword, Parsed, Punct, Span, StrForm, SyntaxKind, Token, TokenKind, Tree,
};

/// One parsed file and its text.
#[derive(Clone, Copy)]
pub(crate) struct Ast<'a> {
    pub(crate) src: &'a str,
    pub(crate) parsed: &'a Parsed,
}

impl<'a> Ast<'a> {
    pub(crate) fn tree(&self) -> &'a Tree {
        &self.parsed.tree
    }

    pub(crate) fn kind(&self, n: u32) -> Option<SyntaxKind> {
        self.parsed.tree.kind(n)
    }

    pub(crate) fn span(&self, n: u32) -> Span {
        self.parsed.tree.node(n).map(|d| d.span).unwrap_or_default()
    }

    pub(crate) fn token(&self, t: u32) -> Option<&'a Token> {
        self.parsed.tokens.get(t as usize)
    }

    pub(crate) fn text(&self, t: u32) -> &'a str {
        self.token(t)
            .and_then(|tok| self.src.get(tok.span.range()))
            .unwrap_or_default()
    }

    pub(crate) fn token_span(&self, t: u32) -> Span {
        self.token(t).map(|tok| tok.span).unwrap_or_default()
    }

    /// The child nodes of `n`.
    pub(crate) fn nodes(&self, n: u32) -> impl Iterator<Item = u32> + 'a {
        self.parsed.tree.children(n).iter().filter_map(|c| match c {
            Child::Node(m) => Some(*m),
            Child::Token(_) => None,
        })
    }

    /// The first child node of `n` of kind `k`.
    pub(crate) fn node_of(&self, n: u32, k: SyntaxKind) -> Option<u32> {
        self.nodes(n).find(|&m| self.kind(m) == Some(k))
    }

    /// The direct child tokens of `n` that are not trivia.
    pub(crate) fn tokens(&self, n: u32) -> impl Iterator<Item = u32> + 'a {
        let toks = &self.parsed.tokens;
        self.parsed
            .tree
            .children(n)
            .iter()
            .filter_map(|c| match c {
                Child::Token(t) => Some(*t),
                Child::Node(_) => None,
            })
            .filter(move |&t| {
                toks.get(t as usize).is_some_and(|tok| {
                    !matches!(
                        tok.kind,
                        TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
                    )
                })
            })
    }

    /// The first direct `lower` token of `n`.
    pub(crate) fn lower(&self, n: u32) -> Option<u32> {
        self.tokens(n).find(|&t| {
            self.token(t)
                .is_some_and(|tok| tok.kind == TokenKind::Lower)
        })
    }

    /// The first direct `Upper` token of `n`.
    /// The form of string literal `n`, read from its first token.
    pub(crate) fn str_form(&self, n: u32) -> Option<StrForm> {
        let t = self.tokens(n).next()?;
        match self.token(t)?.kind {
            TokenKind::StrStart(form) => Some(form),
            _ => None,
        }
    }

    pub(crate) fn upper(&self, n: u32) -> Option<u32> {
        self.tokens(n).find(|&t| {
            self.token(t)
                .is_some_and(|tok| tok.kind == TokenKind::Upper)
        })
    }

    pub(crate) fn has_keyword(&self, n: u32, k: Keyword) -> bool {
        self.tokens(n).any(|t| {
            self.token(t)
                .is_some_and(|tok| tok.kind == TokenKind::Keyword(k))
        })
    }

    /// The bounds of a `TypeParam`, each as (qualifier, interface name):
    /// `T: m.Show + Ord` gives `[(Some(m), Show), (None, Ord)]`.
    pub(crate) fn bounds(&self, n: u32) -> Vec<(Option<u32>, u32)> {
        let toks: Vec<u32> = self.tokens(n).collect();
        let kind = |t: u32| self.token(t).map(|k| k.kind);
        let mut out = Vec::new();
        let mut i = 1; // past the parameter's own name
        while let Some(&t) = toks.get(i) {
            match kind(t) {
                Some(TokenKind::Lower)
                    if toks.get(i + 1).and_then(|&d| kind(d))
                        == Some(TokenKind::Punct(Punct::Dot)) =>
                {
                    if let Some(&u) = toks.get(i + 2)
                        && kind(u) == Some(TokenKind::Upper)
                    {
                        out.push((Some(t), u));
                    }
                    i += 3;
                }
                Some(TokenKind::Upper) => {
                    out.push((None, t));
                    i += 1;
                }
                _ => i += 1,
            }
        }
        out
    }

    /// The qualifier of a path node: a `lower` token followed directly by
    /// `.` among the direct tokens of `n`, as in `quotes.Quote`.
    pub(crate) fn qualifier(&self, n: u32) -> Option<u32> {
        let mut toks = self.tokens(n);
        let first = toks.next()?;
        let second = toks.next()?;
        let is_lower = self.token(first)?.kind == TokenKind::Lower;
        let dot = self.token(second)?.kind == TokenKind::Punct(Punct::Dot);
        (is_lower && dot).then_some(first)
    }
}
