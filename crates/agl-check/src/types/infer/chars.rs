//! `Char` where another type meets it: the fixes that write the other
//! literal or `Int(c)`, and its patterns (DOC-SPEC 4, 7 and 12; design
//! 1005).

use super::Walk;
use crate::types::ty::{Origin, Prim, Ty};
use agl_ir::spell;
use agl_syntax::diag::{Edit, Fix, Related};
use agl_syntax::{Applicability, Diagnostic, Span, SyntaxKind, TokenKind, lex};

impl Walk<'_, '_> {
    /// The fix of a mismatch at `span` that has a `Char` on one side.
    /// Another spelling of the literal there is safe: a program that used
    /// the other type did not compile. `Int(c)` is a guess, as `c == 5` may
    /// mean `'5'`.
    pub(super) fn char_fix(&self, span: Span, expected: &Ty, found: &Ty) -> Option<Fix> {
        let text = self.ast.src.get(span.range())?;
        match (self.tab.shallow(expected), self.tab.shallow(found)) {
            (Ty::Prim(Prim::String), Ty::Prim(Prim::Char)) => {
                let c = char_written(text)?;
                let mut s = String::from("\"");
                match c {
                    '{' | '}' => s.extend(['\\', c]),
                    c => spell::escape(c, '"', &mut s),
                }
                s.push('"');
                Some(rewrite(span, "write a string", s))
            }
            (Ty::Prim(Prim::Char), Ty::Prim(Prim::String)) => {
                let c = string_of_one(text)?;
                let lit = spell::char_literal(c);
                Some(rewrite(span, "write a character literal", lit))
            }
            (Ty::Prim(to), Ty::Prim(Prim::Char)) if Prim::Char.lossless_to(to) => {
                Some(converted(&[span], to))
            }
            // The other operand is a number literal, as in `1 + c`.
            (Ty::Var(v), Ty::Prim(Prim::Char)) if self.int_literal(v) => {
                Some(converted(&[span], Prim::Int))
            }
            (Ty::Prim(Prim::Char), found) => {
                let to = match self.env.root(&found) {
                    Ty::Prim(p) if Prim::Char.lossless_to(p) => p,
                    Ty::Var(v) if self.int_literal(v) => Prim::Int,
                    _ => return None,
                };
                Some(converted(&[self.left_of(span)?], to))
            }
            _ => None,
        }
    }

    fn int_literal(&self, v: u32) -> bool {
        self.tab.origin(v) == Some(Origin::IntLit)
    }

    /// A `for` header from one character to another, the bounds at `s0`
    /// and `s1`: one report for the two.
    pub(super) fn char_header(&mut self, s0: Span, s1: Span) {
        let mut d = Diagnostic::error(
            "type-value-mismatch",
            Span::new(s0.start as usize, s1.end as usize),
            "a `for` header runs over integers, and the bounds of this range are `Char`"
                .to_string(),
        );
        d.fixes.push(converted(&[s0, s1], Prim::Int));
        self.out.push(d);
    }

    /// The left operand of the operator whose right operand is at `span`,
    /// which is being checked.
    fn left_of(&self, span: Span) -> Option<Span> {
        let n = self.frames.last()?.node;
        if self.ast.kind(n) != Some(SyntaxKind::BinExpr) {
            return None;
        }
        let mut kids = self.ast.nodes(n);
        let (left, right) = (kids.next()?, kids.next()?);
        (self.ast.span(right) == span).then(|| self.ast.span(left))
    }

    /// Arithmetic `sym` on the operands `kids` of `n`, the left one a
    /// `Char`: one report, whatever the right one is.
    pub(super) fn char_arithmetic(&mut self, n: u32, sym: &str, kids: &[(u32, Ty)]) {
        let chars: Vec<Span> = kids
            .iter()
            .filter(|(_, t)| *t == Ty::Prim(Prim::Char))
            .map(|(k, _)| self.ast.span(*k))
            .collect();
        let mut d = Diagnostic::error(
            "type-operator-not-defined",
            self.ast.span(n),
            format!("`{sym}` is not defined for `Char`: `Int(c)` is its code point"),
        );
        let numbers = kids.iter().all(|(_, t)| match self.tab.shallow(t) {
            Ty::Prim(p) => matches!(p, Prim::Char | Prim::Int),
            Ty::Var(v) => self.int_literal(v),
            _ => false,
        });
        if numbers {
            d.fixes.push(converted(&chars, Prim::Int));
        }
        self.out.push(d);
    }

    /// Range pattern `p` with a character for a bound, on a value of type
    /// `ty`.
    pub(super) fn char_range_pattern(&mut self, p: u32, ty: &Ty) {
        let bounds: Vec<(Span, bool)> = self
            .ast
            .tokens(p)
            .filter_map(|t| self.ast.token(t))
            .filter(|k| matches!(k.kind, TokenKind::Int | TokenKind::Char))
            .map(|k| (k.span, k.kind == TokenKind::Char))
            .collect();
        if let [(s0, c0), (s1, c1)] = bounds.as_slice()
            && c0 != c1
        {
            let name = |c: bool| if c { "Char" } else { "Int" };
            let mut d = Diagnostic::error(
                "type-range-bounds-mismatch",
                *s1,
                format!(
                    "the bounds of this range have two types, `{}` and `{}`: a range pattern is \
                     of integers or of characters",
                    name(*c0),
                    name(*c1)
                ),
            );
            d.related.push(Related {
                span: *s0,
                message: format!("the first bound is `{}`", name(*c0)),
            });
            self.out.push(d);
        } else if !self.fits(&Ty::Prim(Prim::Char), ty) {
            self.pattern_mismatch(p, ty, "a range of characters");
        }
    }
}

fn rewrite(span: Span, title: &str, replace: String) -> Fix {
    Fix {
        title: format!("{title}: `{replace}`"),
        applicability: Applicability::Safe,
        edits: vec![Edit { span, replace }],
    }
}

/// The fix that converts the characters at `spans` to `to`.
fn converted(spans: &[Span], to: Prim) -> Fix {
    let name = to.name();
    let at = |at: u32, replace: String| Edit {
        span: Span::new(at as usize, at as usize),
        replace,
    };
    Fix {
        title: format!("convert the character with `{name}(…)`"),
        applicability: Applicability::Review,
        edits: spans
            .iter()
            .flat_map(|s| [at(s.start, format!("{name}(")), at(s.end, ")".into())])
            .collect(),
    }
}

/// The character when `text` is one character literal.
fn char_written(text: &str) -> Option<char> {
    match lex(text).tokens.as_slice() {
        [c, eof] if (c.kind, eof.kind) == (TokenKind::Char, TokenKind::Eof) => {
            c.value.as_deref()?.chars().next()
        }
        _ => None,
    }
}

/// The character when `text` is one string literal that holds just it.
fn string_of_one(text: &str) -> Option<char> {
    let tokens = lex(text).tokens;
    let [start, part, end, eof] = tokens.as_slice() else {
        return None;
    };
    let kinds = (start.kind, part.kind, end.kind, eof.kind);
    if !matches!(
        kinds,
        (
            TokenKind::StrStart(_),
            TokenKind::StrPart,
            TokenKind::StrEnd,
            TokenKind::Eof
        )
    ) {
        return None;
    }
    let content = part
        .value
        .as_deref()
        .or_else(|| text.get(part.span.range()))?;
    let mut chars = content.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}
