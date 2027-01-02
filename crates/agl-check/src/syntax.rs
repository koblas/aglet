//! Read access to one parsed file: node children, tokens and their text.
//!
//! Every accessor is total. A node or token index that does not exist gives
//! `None` or an empty list, never a panic.

use agl_syntax::{
    Child, Keyword, Parsed, Punct, Span, StrForm, SyntaxKind, Token, TokenKind, Tree,
};

/// One written bound: its `Bound` node, its module qualifier token and its
/// interface name token. Its type arguments are the node's `TypeArgs`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BoundRef {
    pub(crate) node: u32,
    pub(crate) qual: Option<u32>,
    pub(crate) name: u32,
}

/// The parts of a `SelectArm` or `SelectElse`, decoded in one place: the
/// binder, the channel expression, the guard and the body. An `else` has
/// only a body.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ArmParts {
    pub(crate) pattern: Option<u32>,
    pub(crate) op: Option<u32>,
    pub(crate) guard: Option<u32>,
    pub(crate) body: Option<u32>,
}

pub(crate) fn arm_parts(ast: &Ast<'_>, arm: u32) -> ArmParts {
    let mut p = ArmParts::default();
    let is_else = ast.kind(arm) == Some(SyntaxKind::SelectElse);
    for k in ast.nodes(arm) {
        match ast.kind(k) {
            Some(SyntaxKind::BindPat | SyntaxKind::WildcardPat)
                if !is_else && p.pattern.is_none() && p.op.is_none() =>
            {
                p.pattern = Some(k);
            }
            Some(SyntaxKind::SelectGuard) => p.guard = Some(k),
            _ if !is_else && p.op.is_none() => p.op = Some(k),
            _ => p.body = Some(k),
        }
    }
    p
}

/// The arms of `select` `e`, its `else` included.
pub(crate) fn select_arms(ast: &Ast<'_>, e: u32) -> Vec<ArmParts> {
    ast.nodes(e)
        .filter(|&a| {
            matches!(
                ast.kind(a),
                Some(SyntaxKind::SelectArm | SyntaxKind::SelectElse)
            )
        })
        .map(|a| arm_parts(ast, a))
        .collect()
}

/// Whether `n` is `a && b` or `a || b`, whose right side may not run.
pub(crate) fn is_short_circuit(ast: &Ast<'_>, n: u32) -> bool {
    ast.kind(n) == Some(SyntaxKind::BinExpr)
        && ast.tokens(n).any(|t| {
            ast.token(t).is_some_and(|k| {
                matches!(
                    k.kind,
                    TokenKind::Punct(Punct::AndAnd) | TokenKind::Punct(Punct::OrOr)
                )
            })
        })
}

#[cfg(test)]
thread_local! {
    /// The children [`Ast::nodes`] and [`Ast::tokens`] have read on this
    /// thread: a count of work for tests, free of the clock.
    static VISITED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Counts one child read by [`Ast::nodes`] or [`Ast::tokens`], in tests.
#[cfg(test)]
fn visited() {
    VISITED.with(|v| v.set(v.get() + 1));
}

#[cfg(not(test))]
fn visited() {}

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

    /// The characters of the character literals written in `n`, a literal
    /// or a pattern, in order.
    pub(crate) fn chars_of(&self, n: u32) -> Vec<char> {
        self.tokens(n)
            .filter_map(|t| self.token(t))
            .filter(|k| k.kind == TokenKind::Char)
            .filter_map(|k| k.value.as_deref()?.chars().next())
            .collect()
    }

    pub(crate) fn token_span(&self, t: u32) -> Span {
        self.token(t).map(|tok| tok.span).unwrap_or_default()
    }

    /// The source of `span` with its comments left out and each run of
    /// white space made one space: code as one line, for a report.
    pub(crate) fn one_line(&self, span: Span) -> String {
        let mut out = String::new();
        let mut at = span.start as usize;
        let end = span.end as usize;
        // Tokens are in source order: start at the first in the span.
        let tokens = &self.parsed.tokens;
        let first = tokens.partition_point(|t| t.span.start < span.start);
        let comments = tokens
            .get(first..)
            .unwrap_or_default()
            .iter()
            .take_while(|t| t.span.start < span.end)
            .filter(|t| {
                matches!(t.kind, TokenKind::Comment | TokenKind::DocComment)
                    && t.span.end <= span.end
            });
        for c in comments {
            out.push_str(self.src.get(at..c.span.start as usize).unwrap_or_default());
            out.push(' ');
            at = c.span.end as usize;
        }
        out.push_str(self.src.get(at..end).unwrap_or_default());
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Whether a comment starts in `span`.
    pub(crate) fn has_comment(&self, span: Span) -> bool {
        let tokens = &self.parsed.tokens;
        let first = tokens.partition_point(|t| t.span.start < span.start);
        (tokens.iter().skip(first))
            .take_while(|t| t.span.start < span.end)
            .any(|t| matches!(t.kind, TokenKind::Comment | TokenKind::DocComment))
    }

    /// The child nodes of `n`. A documented item's doc lines lead its
    /// children and are skipped without a look.
    pub(crate) fn nodes(&self, n: u32) -> impl Iterator<Item = u32> + 'a {
        self.parsed
            .tree
            .children_past_lead(n)
            .iter()
            .inspect(|_| visited())
            .filter_map(|c| match c {
                Child::Node(m) => Some(*m),
                Child::Token(_) => None,
            })
    }

    /// The children of `n`, nodes and tokens, in order.
    pub(crate) fn children(&self, n: u32) -> &'a [Child] {
        self.parsed.tree.children(n)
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
            .children_past_lead(n)
            .iter()
            .inspect(|_| visited())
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

    /// The `@name` attribute of declaration `n` (DOC-SPEC 5 "Attributes").
    pub(crate) fn attribute(&self, n: u32, name: &str) -> Option<u32> {
        self.nodes(n).find(|&a| {
            self.kind(a) == Some(SyntaxKind::Attribute)
                && self.tokens(a).any(|t| {
                    self.token(t)
                        .is_some_and(|tok| tok.kind == TokenKind::Lower)
                        && self.text(t) == name
                })
        })
    }

    /// Whether `ForStmt` `n` loops over a range between two bounds.
    pub(crate) fn loops_over_range(&self, n: u32) -> bool {
        self.tokens(n).any(|t| {
            matches!(
                self.token(t).map(|k| k.kind),
                Some(TokenKind::Punct(op)) if op.is_range_op()
            )
        })
    }

    pub(crate) fn has_keyword(&self, n: u32, k: Keyword) -> bool {
        self.tokens(n).any(|t| {
            self.token(t)
                .is_some_and(|tok| tok.kind == TokenKind::Keyword(k))
        })
    }

    /// Whether `TypeDecl` `n` declares a capability type (spec section 8):
    /// its one lower-case token is the word `capability`.
    pub(crate) fn capability_type(&self, n: u32) -> bool {
        self.kind(n) == Some(SyntaxKind::TypeDecl)
            && self.lower(n).is_some_and(|t| self.text(t) == "capability")
    }

    /// The `Field`s of record declaration `decl`, in order.
    pub(crate) fn parts(&self, decl: u32) -> Vec<u32> {
        (self.node_of(decl, SyntaxKind::RecordDef).into_iter())
            .flat_map(|r| self.nodes(r))
            .filter(|&f| self.kind(f) == Some(SyntaxKind::Field))
            .collect()
    }

    /// The bounds of a `TypeParam`, in order: `T: m.Show + Ord` gives
    /// `m.Show` then `Ord`. The name is an `Upper` token, or the `Self`
    /// keyword (decision GN-29). A `Bound` with no name (a parse error)
    /// is left out.
    pub(crate) fn bounds(&self, n: u32) -> Vec<BoundRef> {
        self.nodes(n)
            .filter(|&b| self.kind(b) == Some(SyntaxKind::Bound))
            .filter_map(|b| {
                let name = self.upper(b).or_else(|| self.self_type(b))?;
                Some(BoundRef {
                    node: b,
                    qual: self.qualifier(b),
                    name,
                })
            })
            .collect()
    }

    /// The `Owner` of a function or constant that names its type.
    pub(crate) fn owner(&self, n: u32) -> Option<u32> {
        self.node_of(n, SyntaxKind::Owner)
    }

    /// The name of the type `n`, a function or constant, belongs to.
    pub(crate) fn owner_name(&self, n: u32) -> Option<&'a str> {
        let owner = self.owner(n)?;
        self.upper(owner).map(|t| self.text(t))
    }

    /// The type in parentheses `n`, through any number of them.
    pub(crate) fn unparen(&self, mut n: u32) -> u32 {
        while self.kind(n) == Some(SyntaxKind::ParenType)
            && let Some(inner) = self.nodes(n).next()
        {
            n = inner;
        }
        n
    }

    /// The base type's node, out of its parentheses, of refinement
    /// declaration `n`.
    pub(crate) fn refined(&self, n: u32) -> Option<u32> {
        let def = self.node_of(n, SyntaxKind::RefineDef)?;
        self.nodes(def)
            .find(|&c| self.kind(c).is_some_and(SyntaxKind::is_type))
            .map(|t| self.unparen(t))
    }

    /// The type an `impl` line is for: the last one it writes.
    pub(crate) fn impl_target(&self, imp: u32) -> Option<u32> {
        self.nodes(imp)
            .filter(|&c| self.kind(c).is_some_and(SyntaxKind::is_type))
            .last()
    }

    /// The `Self` keyword among the direct tokens of `n`.
    pub(crate) fn self_type(&self, n: u32) -> Option<u32> {
        self.tokens(n).find(|&t| {
            self.token(t)
                .is_some_and(|tok| tok.kind == TokenKind::Keyword(Keyword::SelfType))
        })
    }

    /// The type argument nodes of a `PathType` or `Bound`: the types in
    /// its `TypeArgs`.
    pub(crate) fn type_args(&self, n: u32) -> Vec<u32> {
        self.node_of(n, SyntaxKind::TypeArgs)
            .map(|a| {
                self.nodes(a)
                    .filter(|&c| self.kind(c).is_some_and(SyntaxKind::is_type))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The expression of the first argument of call `call`: the count of
    /// a shift call, whose interval the checker proves and lowering looks
    /// up by this node (design 716).
    pub(crate) fn first_arg(&self, call: u32) -> Option<u32> {
        let list = self.node_of(call, SyntaxKind::ArgList)?;
        let arg = self.node_of(list, SyntaxKind::Arg)?;
        self.nodes(arg).next()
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The children read to list the nodes and tokens of a function whose
    /// doc comment has `n` lines.
    fn reads(n: usize) -> u64 {
        let src = format!(
            "module m\n\n{}pub fn f() -> Int {{ 1 }}\n",
            "/// t.check(true)\n".repeat(n)
        );
        let parsed = agl_syntax::parse_file(&src);
        assert!(parsed.diagnostics.is_empty());
        let ast = Ast {
            src: &src,
            parsed: &parsed,
        };
        let f = ast
            .tree()
            .preorder()
            .find_map(|e| match e {
                agl_syntax::WalkEvent::Enter(m) if ast.kind(m) == Some(SyntaxKind::FnDecl) => {
                    Some(m)
                }
                _ => None,
            })
            .expect("a FnDecl");
        let before = VISITED.with(std::cell::Cell::get);
        assert!(ast.nodes(f).count() > 0 && ast.tokens(f).count() > 0);
        VISITED.with(std::cell::Cell::get) - before
    }

    #[test]
    fn listing_a_documented_function_does_not_read_its_doc_lines() {
        assert_eq!(reads(500), reads(1_000));
    }
}
