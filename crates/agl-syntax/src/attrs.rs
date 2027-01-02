//! The attribute rules (DOC-SPEC 5 "Attributes") and the stale spellings
//! they replaced, judged on the finished tree so `agl fmt` and `agl check`
//! report the same diagnostics.
//!
//! Per attribute, first match wins: an unknown name
//! (`name-attribute-unknown`), a wrong host or a repeat
//! (`syntax-attribute-forbidden`, AT-2), then its arguments
//! (`call-attribute-arguments-mismatch`, AT-3, AT-12). The values of
//! `@budget`'s arguments are the checker's. A stale `noalloc` or
//! `deprecated [use f]` clause, or `bench "n" budget(...)`, is
//! `syntax-attribute-spelling-stale` with a safe fix where the attribute
//! it writes would be allowed (AT-8).

use crate::diag::{Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, StrForm, Token, TokenKind};
use crate::tree::{Child, Tree};

/// The attributes, in table order: the order the formatter prints them.
pub const KNOWN: [&str; 5] = ["deprecated", "noalloc", "budget", "notrap", "trusted_pure"];

/// The labels `@budget` takes.
pub const BUDGET_LABELS: [&str; 4] = ["time", "allocs", "bytes", "copied"];

/// The place of `name` in table order; unknown names after.
pub fn rank(name: &str) -> usize {
    KNOWN.iter().position(|k| *k == name).unwrap_or(KNOWN.len())
}

/// What an attribute sits on.
#[derive(Clone, Copy)]
struct Host {
    kind: SyntaxKind,
    /// A `foreign fn`, which a foreign resource type shares its kind with.
    foreign_fn: bool,
    /// Whether the declaration follows the attribute.
    followed: bool,
}

struct Cx<'a> {
    tree: &'a Tree,
    tokens: &'a [Token],
    src: &'a str,
    diags: &'a mut Vec<Diagnostic>,
}

/// Reports every attribute rule and stale spelling in `tree`.
pub(crate) fn check(tree: &Tree, tokens: &[Token], src: &str, diags: &mut Vec<Diagnostic>) {
    let mut cx = Cx {
        tree,
        tokens,
        src,
        diags,
    };
    let len = u32::try_from(tree.len()).unwrap_or(u32::MAX);
    for n in 0..len {
        let Some(kind) = tree.kind(n) else { continue };
        let children = tree.children(n);
        let mut seen: Vec<String> = Vec::new();
        for (i, c) in children.iter().enumerate() {
            let Child::Node(a) = *c else { continue };
            if tree.kind(a) != Some(SyntaxKind::Attribute) {
                continue;
            }
            let followed = children.get(i + 1..).unwrap_or_default().iter().any(
                |c| matches!(c, Child::Node(m) if tree.kind(*m) != Some(SyntaxKind::Attribute)),
            );
            let host = Host {
                kind,
                foreign_fn: kind == SyntaxKind::ForeignDecl
                    && cx.token_of(n, TokenKind::Keyword(Keyword::Fn)).is_some(),
                followed,
            };
            cx.attribute(a, host, &mut seen);
        }
        match kind {
            SyntaxKind::Clause => cx.stale_clause(n),
            SyntaxKind::BenchDecl => cx.bench(n),
            _ => {}
        }
    }
}

/// The parent of every node of `tree` that has one.
fn parents(tree: &Tree) -> Vec<Option<u32>> {
    let mut out = vec![None; tree.len()];
    let len = u32::try_from(tree.len()).unwrap_or(u32::MAX);
    for n in 0..len {
        for c in tree.children(n) {
            if let Child::Node(m) = *c
                && let Some(slot) = out.get_mut(m as usize)
            {
                *slot = Some(n);
            }
        }
    }
    out
}

/// The known attribute within edit distance 2 of `name`, if any.
fn nearest(name: &str) -> Option<&'static str> {
    KNOWN
        .iter()
        .map(|k| (distance(name, k), *k))
        .filter(|(d, _)| *d <= 2)
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| k)
}

/// Levenshtein distance over chars.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = i;
        if let Some(first) = row.first_mut() {
            *first = i + 1;
        }
        for (j, cb) in b.iter().enumerate() {
            let above = row.get(j + 1).copied().unwrap_or(0);
            let left = row.get(j).copied().unwrap_or(0);
            let cost = usize::from(ca != *cb);
            let v = (prev + cost).min(above + 1).min(left + 1);
            prev = above;
            if let Some(slot) = row.get_mut(j + 1) {
                *slot = v;
            }
        }
    }
    row.last().copied().unwrap_or(0)
}

impl Cx<'_> {
    fn text(&self, t: u32) -> &str {
        self.tokens
            .get(t as usize)
            .and_then(|t| self.src.get(t.span.start as usize..t.span.end as usize))
            .unwrap_or("")
    }

    fn kind_of(&self, t: u32) -> Option<TokenKind> {
        self.tokens.get(t as usize).map(|t| t.kind)
    }

    fn span_of(&self, c: Child) -> Span {
        match c {
            Child::Token(t) => self
                .tokens
                .get(t as usize)
                .map_or(Span::new(0, 0), |t| t.span),
            Child::Node(n) => self.tree.node(n).map_or(Span::new(0, 0), |d| d.span),
        }
    }

    fn node_span(&self, n: u32) -> Span {
        self.span_of(Child::Node(n))
    }

    fn slice(&self, s: Span) -> &str {
        self.src.get(s.start as usize..s.end as usize).unwrap_or("")
    }

    /// The first token child of `n` of kind `k`.
    fn token_of(&self, n: u32, k: TokenKind) -> Option<u32> {
        self.tree.children(n).iter().find_map(|c| match *c {
            Child::Token(t) if self.kind_of(t) == Some(k) => Some(t),
            _ => None,
        })
    }

    /// The child nodes of `n` of kind `k`.
    fn nodes_of(&self, n: u32, k: SyntaxKind) -> Vec<u32> {
        self.tree
            .children(n)
            .iter()
            .filter_map(|c| match *c {
                Child::Node(m) if self.tree.kind(m) == Some(k) => Some(m),
                _ => None,
            })
            .collect()
    }

    /// The name token of attribute `a`.
    fn name(&self, a: u32) -> Option<u32> {
        self.tree.children(a).iter().find_map(|c| match *c {
            Child::Token(t)
                if matches!(self.kind_of(t), Some(TokenKind::Lower | TokenKind::Upper)) =>
            {
                Some(t)
            }
            _ => None,
        })
    }

    fn attribute(&mut self, a: u32, host: Host, seen: &mut Vec<String>) {
        let Some(name_tok) = self.name(a) else { return };
        let name = self.text(name_tok).to_string();
        // A malformed name already has its `lex-identifier-invalid`.
        let well_formed = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !KNOWN.contains(&name.as_str()) && !well_formed {
            return;
        }
        if !KNOWN.contains(&name.as_str()) {
            let mut message = format!(
                "`@{name}` is not an attribute; the attributes are `@deprecated`, `@noalloc`, \
                 `@budget`, `@notrap` and `@trusted_pure`"
            );
            if let Some(near) = nearest(&name) {
                message.push_str(&format!("; did you mean `@{near}`?"));
            }
            let span = self.span_of(Child::Token(name_tok));
            self.diags
                .push(Diagnostic::error("name-attribute-unknown", span, message));
            return;
        }
        let span = self.node_span(a);
        if let Some(place) = forbidden_place(host, &name) {
            self.diags.push(Diagnostic::error(
                "syntax-attribute-forbidden",
                span,
                format!(
                    "`@{name}` cannot sit {place}; it sits above {}",
                    hosts(&name)
                ),
            ));
            return;
        }
        if seen.contains(&name) {
            self.diags.push(Diagnostic::error(
                "syntax-attribute-forbidden",
                span,
                format!("`@{name}` is written twice on one declaration; keep one"),
            ));
            return;
        }
        seen.push(name.clone());
        if let Some(problem) = self.arguments(a, &name) {
            let at = self.args_span(a).unwrap_or(span);
            self.diags.push(Diagnostic::error(
                "call-attribute-arguments-mismatch",
                at,
                problem,
            ));
        }
    }

    /// From the attribute's `(` to its `)`.
    fn args_span(&self, a: u32) -> Option<Span> {
        let open = self.token_of(a, TokenKind::Punct(Punct::LParen))?;
        let close = self.token_of(a, TokenKind::Punct(Punct::RParen));
        let end = close.map_or(self.node_span(a).end, |c| self.span_of(Child::Token(c)).end);
        Some(Span::new(
            self.span_of(Child::Token(open)).start as usize,
            end as usize,
        ))
    }

    /// What is wrong with the arguments of a known attribute `@name`.
    fn arguments(&self, a: u32, name: &str) -> Option<String> {
        let parens = self.token_of(a, TokenKind::Punct(Punct::LParen)).is_some();
        let args = self.nodes_of(a, SyntaxKind::AttrArg);
        if parens && args.is_empty() {
            return Some(format!(
                "`@{name}()` has empty parentheses; write `@{name}` with no parentheses, or \
                 give its arguments"
            ));
        }
        match name {
            "deprecated" => {
                if args.len() > 1 {
                    return Some("`@deprecated` takes at most one argument, a message".into());
                }
                let arg = *args.first()?;
                if self.label(arg).is_some() || !self.plain_string(arg) {
                    return Some(
                        "the argument of `@deprecated` is its message, an unlabeled plain string \
                         literal, as in `@deprecated(\"use price_of\")`"
                            .into(),
                    );
                }
                None
            }
            "noalloc" | "notrap" | "trusted_pure" if parens => {
                Some(format!("`@{name}` takes no arguments"))
            }
            "budget" if args.is_empty() => Some(
                "`@budget` takes one or more of `time:`, `allocs:`, `bytes:` and `copied:`".into(),
            ),
            "budget" => {
                let mut labels: Vec<&str> = Vec::new();
                for arg in args {
                    let Some(l) = self.label(arg) else {
                        return Some(
                            "each argument of `@budget` is labeled `time:`, `allocs:`, `bytes:` \
                             or `copied:`"
                                .into(),
                        );
                    };
                    let l = self.text(l);
                    if !BUDGET_LABELS.contains(&l) {
                        return Some(format!(
                            "`@budget` has no `{l}:`; its labels are `time:`, `allocs:`, \
                             `bytes:` and `copied:`"
                        ));
                    }
                    if labels.contains(&l) {
                        return Some(format!("`@budget` gives `{l}:` twice"));
                    }
                    labels.push(l);
                }
                None
            }
            _ => None,
        }
    }

    /// The label token of an `AttrArg`.
    fn label(&self, arg: u32) -> Option<u32> {
        let children = self.tree.children_past_lead(arg);
        match (children.first(), children.get(1)) {
            (Some(Child::Token(l)), Some(Child::Token(c)))
                if self.kind_of(*c) == Some(TokenKind::Punct(Punct::Colon)) =>
            {
                Some(*l)
            }
            _ => None,
        }
    }

    /// Whether `arg` is one plain string literal, embedding nothing.
    fn plain_string(&self, arg: u32) -> bool {
        let Some(lit) = self.nodes_of(arg, SyntaxKind::StringLit).first().copied() else {
            return false;
        };
        if self.tree.children(arg).len() != 1 {
            return false;
        }
        self.tree.children(lit).iter().all(|c| match *c {
            Child::Token(t) => !matches!(
                self.kind_of(t),
                Some(TokenKind::InterpOpen | TokenKind::Error | TokenKind::StrStart(StrForm::F))
            ),
            Child::Node(_) => false,
        })
    }

    /// AT-3: a bench must have a `@budget`; and a stale `budget(...)`.
    fn bench(&mut self, n: u32) {
        let budgets = self.nodes_of(n, SyntaxKind::Budget);
        let stale = self.tree.children(n).iter().find_map(|c| match *c {
            Child::Token(t) if self.text(t) == "budget" => Some(t),
            _ => None,
        });
        let attrs = self.nodes_of(n, SyntaxKind::Attribute);
        let has_attr = attrs
            .iter()
            .any(|a| self.name(*a).is_some_and(|t| self.text(t) == "budget"));
        if let Some(word) = stale {
            self.stale_budget(n, word, &budgets, has_attr);
            return;
        }
        // An unknown attribute may be a misspelt `@budget`: its report is
        // the one root cause.
        let unknown = attrs.iter().any(|a| {
            self.name(*a)
                .is_some_and(|t| !KNOWN.contains(&self.text(t)))
        });
        if has_attr || unknown {
            return;
        }
        let Some(name) = self.tree.children(n).iter().find_map(|c| match *c {
            Child::Node(m) if self.tree.kind(m) == Some(SyntaxKind::StringLit) => Some(m),
            _ => None,
        }) else {
            return;
        };
        self.diags.push(Diagnostic::error(
            "call-attribute-arguments-mismatch",
            self.node_span(name),
            "a bench must have a `@budget` with its limits, as in `@budget(time: time.ms(5))`, \
             on the line above",
        ));
    }

    fn stale_budget(&mut self, n: u32, word: u32, budgets: &[u32], has_attr: bool) {
        let word_span = self.span_of(Child::Token(word));
        let close = self
            .tree
            .children(n)
            .iter()
            .filter_map(|c| match *c {
                Child::Token(t) if self.kind_of(t) == Some(TokenKind::Punct(Punct::RParen)) => {
                    Some(self.span_of(Child::Token(t)).end)
                }
                _ => None,
            })
            .next()
            .unwrap_or(word_span.end);
        let stale = Span::new(word_span.start as usize, close as usize);
        let mut d = Diagnostic::error(
            "syntax-attribute-spelling-stale",
            stale,
            "`budget(...)` after a bench's name is the old spelling; write `@budget(...)` on \
             the line above the bench",
        );
        let mut edits = vec![self.delete_after_prev(n, stale)];
        if !has_attr {
            let args: Vec<&str> = budgets
                .iter()
                .map(|b| self.slice(self.node_span(*b)))
                .collect();
            edits.push(self.insert_above(n, &format!("@budget({})", args.join(", "))));
        }
        d = d.with_fix(
            "write `@budget` above the bench",
            Applicability::Safe,
            edits,
        );
        self.diags.push(d);
    }

    /// A stale `noalloc` or `deprecated [use f]` clause, `n`.
    fn stale_clause(&mut self, n: u32) {
        let Some(Child::Token(first)) = self.tree.children_past_lead(n).first().copied() else {
            return;
        };
        let word = self.text(first).to_string();
        if word != "noalloc" && word != "deprecated" {
            return;
        }
        let span = self.node_span(n);
        let attr = if word == "noalloc" {
            "@noalloc".to_string()
        } else {
            match self.nodes_of(n, SyntaxKind::FnPath).first() {
                Some(path) => format!("@deprecated(\"use {}\")", self.slice(self.node_span(*path))),
                None => "@deprecated".to_string(),
            }
        };
        let message = format!(
            "`{}` is the old spelling; write `{attr}` on the line above",
            self.slice(span)
        );
        let mut d = Diagnostic::error("syntax-attribute-spelling-stale", span, message);
        let parents = parents(self.tree);
        let item = parents.get(n as usize).copied().flatten();
        if let Some(item) = item
            && self.fix_allowed(item, &word, &parents)
        {
            let mut edits = vec![self.delete_after_prev(item, span)];
            let has = self
                .nodes_of(item, SyntaxKind::Attribute)
                .iter()
                .any(|a| self.name(*a).is_some_and(|t| self.text(t) == word));
            let earlier = self.nodes_of(item, SyntaxKind::Clause).iter().any(|c| {
                *c < n
                    && matches!(self.tree.children_past_lead(*c).first(), Some(Child::Token(t)) if self.text(*t) == word)
            });
            if !has && !earlier {
                edits.push(self.insert_above(item, &attr));
            }
            d = d.with_fix(
                format!("write `{attr}` above the declaration"),
                Applicability::Safe,
                edits,
            );
        }
        self.diags.push(d);
    }

    /// Whether the attribute a stale clause of `word` on `item` stands for
    /// would be allowed there.
    fn fix_allowed(&self, item: u32, word: &str, parents: &[Option<u32>]) -> bool {
        if self.tree.kind(item) != Some(SyntaxKind::FnDecl) {
            return false;
        }
        if word != "deprecated" {
            return true;
        }
        // `@deprecated` inside `impl I for T` is name-impl-deprecation-forbidden.
        let owner = parents.get(item as usize).copied().flatten();
        !owner.is_some_and(|o| {
            self.tree.kind(o) == Some(SyntaxKind::ImplDecl)
                && self.token_of(o, TokenKind::Keyword(Keyword::For)).is_some()
        })
    }

    /// Deletes `span` with the spaces and line breaks before it.
    fn delete_after_prev(&self, item: u32, span: Span) -> Edit {
        let before = self
            .tree
            .preorder_from(item)
            .filter_map(|e| match e {
                crate::tree::WalkEvent::Token(t) => self.tokens.get(t as usize),
                _ => None,
            })
            .filter(|t| {
                t.span.end <= span.start
                    && !matches!(
                        t.kind,
                        TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
                    )
            })
            .map(|t| t.span.end)
            .max()
            .unwrap_or(span.start);
        Edit {
            span: Span::new(before as usize, span.end as usize),
            replace: String::new(),
        }
    }

    /// Inserts `line` above `item`, after its doc lines, at its indentation.
    fn insert_above(&self, item: u32, line: &str) -> Edit {
        let at = self.node_span(item).start as usize;
        let line_start = self
            .src
            .get(..at)
            .and_then(|s| s.rfind('\n'))
            .map_or(0, |i| i + 1);
        let indent = self.src.get(line_start..at).unwrap_or("");
        let indent = if indent.chars().all(|c| c == ' ') {
            indent
        } else {
            ""
        };
        Edit {
            span: Span::new(at, at),
            replace: format!("{line}\n{indent}"),
        }
    }
}

/// Where `@name` sits when `host` is not one it takes, as a phrase.
fn forbidden_place(host: Host, name: &str) -> Option<&'static str> {
    use SyntaxKind as K;
    if !host.followed {
        return Some("here: no declaration follows it");
    }
    let fits = match host.kind {
        K::FnDecl => matches!(name, "noalloc" | "notrap" | "deprecated"),
        K::TypeDecl => name == "deprecated",
        K::BenchDecl => name == "budget",
        K::ForeignDecl => host.foreign_fn && name == "trusted_pure",
        _ => false,
    };
    if fits {
        return None;
    }
    Some(match host.kind {
        K::FnDecl => "on a function",
        K::TypeDecl => "on a type",
        K::BenchDecl => "on a bench",
        K::FnSig | K::LawDecl | K::AssocSig => "on an interface member",
        K::InterfaceDecl => "on an interface",
        K::ImplDecl => "on an `impl`",
        K::ConstDecl => "on a `let` constant",
        K::ForeignDecl if host.foreign_fn => "on a `foreign` item",
        K::ForeignDecl => "on a foreign resource type",
        K::Field | K::RecordDef => "on a record field",
        K::Variant | K::SumDef => "on a variant",
        K::File | K::ItemList => "here: no declaration follows it",
        K::Block | K::StmtList => "on a statement",
        _ => "on an expression",
    })
}

/// The hosts of `@name`, as a phrase.
fn hosts(name: &str) -> &'static str {
    match name {
        "deprecated" => "a function, a method or a type",
        "noalloc" | "notrap" => "a function or a method",
        "trusted_pure" => "a `foreign fn`",
        _ => "a bench",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_finds_names_within_two_edits() {
        assert_eq!(nearest("deprecate"), Some("deprecated"));
        assert_eq!(nearest("bugdet"), Some("budget"));
        assert_eq!(nearest("inline"), None);
        assert_eq!(distance("", "abc"), 3);
    }
}
