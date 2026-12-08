//! Types (spec section 2 `Type`, `TypeParams`), and the type recogniser.
//!
//! `Self` is admitted wherever `TypePath` admits `Upper` (gap 5). A
//! `FnType`'s return chain `fn() -> fn() -> T` is built in a loop, and each
//! link counts one level of depth.

use super::{Completed, Mode, Parser, comma_list, cursor::continues};
use crate::diag::{Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::syntax_kind::SyntaxKind;
use crate::token::{Keyword, Punct, Token, TokenKind};
use std::collections::HashMap;

/// `Type = FnType | UnionType`.
pub(crate) fn type_(p: &mut Parser<'_>) -> Option<Completed> {
    let mut opens = Vec::new();
    while p.at_kw(Keyword::Fn) {
        let m = p.start();
        p.bump();
        p.delimited(
            Punct::LParen,
            TokenKind::Punct(Punct::RParen),
            Mode::Insensitive,
            |p| {
                comma_list(p, |p| {
                    if p.at_kw(Keyword::Mut) || p.at_kw(Keyword::Take) {
                        p.bump();
                    }
                    type_(p);
                });
            },
        );
        p.expect_p(Punct::Arrow);
        opens.push(m);
        p.enter_depth();
    }
    let mut last = union(p);
    while let Some(m) = opens.pop() {
        last = Some(m.complete(p, SyntaxKind::FnType));
        p.leave_depth();
    }
    last
}

/// Whether a token of this kind can start a type.
pub(crate) fn starts_type(k: TokenKind) -> bool {
    matches!(
        k,
        TokenKind::Upper
            | TokenKind::Lower
            | TokenKind::Keyword(Keyword::SelfType | Keyword::Fn)
            | TokenKind::Punct(Punct::LParen)
    )
}

/// `UnionType = AtomType { "|" AtomType }`.
fn union(p: &mut Parser<'_>) -> Option<Completed> {
    let first = atom(p)?;
    if !p.at_p(Punct::Pipe) {
        return Some(first);
    }
    let m = first.precede(p);
    while p.eat_p(Punct::Pipe) {
        atom(p);
    }
    Some(m.complete(p, SyntaxKind::UnionType))
}

fn atom(p: &mut Parser<'_>) -> Option<Completed> {
    let m = p.start();
    match p.current() {
        TokenKind::Punct(Punct::LParen) => {
            let (n, trailing) = p.delimited(
                Punct::LParen,
                TokenKind::Punct(Punct::RParen),
                Mode::Insensitive,
                |p| {
                    comma_list(p, |p| {
                        type_(p);
                    })
                },
            );
            let kind = match n {
                0 => SyntaxKind::UnitType,
                1 => {
                    super::exprs::one_tuple(p, trailing);
                    SyntaxKind::ParenType
                }
                _ => SyntaxKind::TupleType,
            };
            Some(m.complete(p, kind))
        }
        TokenKind::Upper | TokenKind::Keyword(Keyword::SelfType) => {
            p.bump();
            if p.at_p(Punct::Lt) {
                type_args(p);
            }
            Some(m.complete(p, SyntaxKind::PathType))
        }
        TokenKind::Lower => {
            qualifier(p, false);
            if p.at(TokenKind::Upper) || p.at_kw(Keyword::SelfType) {
                p.bump();
            } else {
                p.error("expected a type name");
            }
            if p.at_p(Punct::Lt) {
                type_args(p);
            }
            Some(m.complete(p, SyntaxKind::PathType))
        }
        _ => {
            m.abandon(p);
            p.error("expected a type");
            None
        }
    }
}

/// `TypeArgs = "<" Type { "," Type } ">"`. The `>` does not continue a line.
pub(crate) fn type_args(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    p.delimited(
        Punct::Lt,
        TokenKind::Punct(Punct::Gt),
        Mode::Insensitive,
        |p| {
            let (n, _) = comma_list(p, |p| {
                type_(p);
            });
            p.empty_list(n, TokenKind::Punct(Punct::Gt), "a type");
        },
    );
    m.complete(p, SyntaxKind::TypeArgs)
}

/// `TypeParams = "<" TypeParam { "," TypeParam } ">"`.
pub(crate) fn type_params(p: &mut Parser<'_>) -> Completed {
    let m = p.start();
    p.delimited(
        Punct::Lt,
        TokenKind::Punct(Punct::Gt),
        Mode::Insensitive,
        |p| {
            let (n, _) = comma_list(p, |p| {
                let m = p.start();
                p.expect(TokenKind::Upper, "a type parameter");
                if p.eat_p(Punct::Colon) {
                    bound(p);
                    while p.eat_p(Punct::Plus) {
                        bound(p);
                    }
                }
                m.complete(p, SyntaxKind::TypeParam);
            });
            p.empty_list(n, TokenKind::Punct(Punct::Gt), "a type parameter");
        },
    );
    m.complete(p, SyntaxKind::TypeParams)
}

/// `Bound = TypePath [ TypeArgs ]`, with `TypePath = [ lower "." ] Upper
/// | "Self"`: an interface, qualified by its module when it is another
/// module's (decision N-30), and the interface's type arguments. `Self`
/// parses; the checker rejects it as a type (decision GN-29).
fn bound(p: &mut Parser<'_>) {
    let m = p.start();
    if p.at(TokenKind::Lower) && p.nth(1) == TokenKind::Punct(Punct::Dot) {
        qualifier(p, false);
        p.expect(TokenKind::Upper, "an interface");
    } else if p.at_kw(Keyword::SelfType) {
        p.bump();
    } else {
        p.expect(TokenKind::Upper, "an interface");
    }
    if p.at_p(Punct::Lt) {
        type_args(p);
    }
    m.complete(p, SyntaxKind::Bound);
}

/// `lower "."`, the one-token module qualifier of a type, bound or
/// pattern path, at a `lower`. A longer run before the name, as
/// `ledger.accounts.Entry`, is E0155 (spec section 3): the run stays in
/// the path's node, and the review fix keeps its last segment, which is
/// the qualifier unless the file imports the module under an alias.
/// E0155 is reported only when the run ends at a name the path allows (an
/// `Upper`, or a `lower` where `lower_name` says so, as in `FnPath`) and
/// every segment lexed as a clean name; otherwise the error at the name,
/// or the lexer's, is the one report.
pub(crate) fn qualifier(p: &mut Parser<'_>, lower_name: bool) {
    let first = p.cur.current_index();
    let mut last = first;
    let mut clean = is_name(p.text_at(first));
    p.bump();
    p.expect_p(Punct::Dot);
    while p.at(TokenKind::Lower) && p.nth_p(1, Punct::Dot) {
        last = p.cur.current_index();
        clean &= is_name(p.text_at(last));
        p.bump();
        p.bump();
    }
    let at_self = p.at_kw(Keyword::SelfType);
    let at_name = p.at(TokenKind::Upper) || at_self || (lower_name && p.at(TokenKind::Lower));
    if last == first || !clean || !at_name {
        return;
    }
    let span = Span::new(
        p.span_at(first).start as usize,
        p.span_at(last).end as usize,
    );
    let keep = p.text_at(last).to_string();
    let name = p.text_at(p.cur.current_index());
    let path = p
        .src
        .get(span.range())
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_string();
    let message = if at_self {
        "a qualifier is one name, and `Self` takes none: write `Self`".to_string()
    } else {
        format!(
            "a qualifier is one name: import `{path}` and write `{keep}.{name}`, or its alias \
             in place of `{keep}`"
        )
    };
    let mut d = Diagnostic::error("name-qualifier-invalid", span, message);
    // `Self` takes no qualifier at all, so keeping one segment fixes
    // nothing there (decision GN-29).
    if !at_self {
        d = d.with_fix(
            format!("write `{keep}`"),
            Applicability::Review,
            vec![Edit {
                span,
                replace: keep,
            }],
        );
    }
    p.report(d);
}

/// Whether `s` lexed as a clean `lower` name, `[a-z_][a-z0-9_]*`.
fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// How deep the recogniser nests brackets before it gives up: the parser's
/// own limit. A failure caused by this limit is not memoised.
const RECOGNISER_DEPTH: u32 = super::region::MAX_DEPTH;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fail {
    NoMatch,
    Depth,
}

type Res = Result<usize, Fail>;

/// A pure recogniser for `Type` and `TypeArgs` over the raw tokens: the same
/// grammar as the type parser above, answering only where a type ends. It
/// is memoised by start index, so the work over a parse stays linear.
#[derive(Default)]
pub(crate) struct Recogniser {
    types: HashMap<(usize, bool), Option<usize>>,
    args: HashMap<usize, Option<usize>>,
}

impl Recogniser {
    /// The raw index just past the `TypeArgs` whose `<` is at `start`.
    /// `Err(true)` when the arguments nest too deep to decide; the parser
    /// then reads them as types and reports E0059.
    pub(crate) fn type_args_end(&mut self, tokens: &[Token], start: usize) -> Result<usize, bool> {
        let mut r = Run { tokens, memo: self };
        r.args(start, 0).map_err(|f| f == Fail::Depth)
    }

    /// The raw index just past the `Type` starting at `start`, outside any
    /// bracket, in a Sensitive region.
    pub(crate) fn type_end(&mut self, tokens: &[Token], start: usize) -> Option<usize> {
        let mut r = Run { tokens, memo: self };
        r.ty(start, false, 0).ok()
    }
}

struct Run<'a> {
    tokens: &'a [Token],
    memo: &'a mut Recogniser,
}

impl Run<'_> {
    fn kind(&self, i: usize) -> TokenKind {
        self.tokens.get(i).map_or(TokenKind::Eof, |t| t.kind)
    }

    /// The next significant token at or after `i`, where `i - 1` is the
    /// last token consumed. Inside brackets every newline is skipped.
    /// Outside, the newline rule of section 1 applies, with a `>` (always a
    /// closer here) not continuing the line.
    fn skip(&self, i: usize, nested: bool) -> usize {
        let prev = i.checked_sub(1).map_or(TokenKind::Eof, |j| self.kind(j));
        let prev_continues = continues(prev) && prev != TokenKind::Punct(Punct::Gt);
        let mut j = i;
        loop {
            match self.kind(j) {
                TokenKind::Comment | TokenKind::DocComment => j += 1,
                TokenKind::Newline if nested || prev_continues => j += 1,
                TokenKind::Newline => {
                    let mut k = j + 1;
                    while matches!(
                        self.kind(k),
                        TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
                    ) {
                        k += 1;
                    }
                    return if matches!(self.kind(k), TokenKind::Punct(Punct::Pipe | Punct::Dot)) {
                        k
                    } else {
                        j
                    };
                }
                _ => return j,
            }
        }
    }

    fn ty(&mut self, i: usize, nested: bool, depth: u32) -> Res {
        if depth > RECOGNISER_DEPTH {
            return Err(Fail::Depth);
        }
        let j = self.skip(i, nested);
        if let Some(r) = self.memo.types.get(&(j, nested)) {
            return r.ok_or(Fail::NoMatch);
        }
        let r = self.ty_uncached(j, nested, depth);
        if r != Err(Fail::Depth) {
            self.memo.types.insert((j, nested), r.ok());
        }
        r
    }

    fn ty_uncached(&mut self, j: usize, nested: bool, depth: u32) -> Res {
        if self.kind(j) == TokenKind::Keyword(Keyword::Fn) {
            let mut k = self.skip(j + 1, nested);
            if self.kind(k) != TokenKind::Punct(Punct::LParen) {
                return Err(Fail::NoMatch);
            }
            k = self.list(k + 1, Punct::RParen, depth + 1, true)?;
            k = self.skip(k, nested);
            if self.kind(k) != TokenKind::Punct(Punct::Arrow) {
                return Err(Fail::NoMatch);
            }
            return self.ty(k + 1, nested, depth + 1);
        }
        let mut end = self.atom(j, nested, depth)?;
        loop {
            let k = self.skip(end, nested);
            if self.kind(k) != TokenKind::Punct(Punct::Pipe) {
                return Ok(end);
            }
            end = self.atom(k + 1, nested, depth)?;
        }
    }

    fn atom(&mut self, i: usize, nested: bool, depth: u32) -> Res {
        let j = self.skip(i, nested);
        match self.kind(j) {
            TokenKind::Punct(Punct::LParen) => self.list(j + 1, Punct::RParen, depth + 1, false),
            TokenKind::Upper | TokenKind::Keyword(Keyword::SelfType) => {
                self.path_rest(j + 1, nested, depth)
            }
            TokenKind::Lower => {
                let k = self.skip(j + 1, nested);
                if self.kind(k) != TokenKind::Punct(Punct::Dot) {
                    return Err(Fail::NoMatch);
                }
                let mut k = self.skip(k + 1, nested);
                // A dotted qualifier (E0155) still ends where the type does.
                while self.kind(k) == TokenKind::Lower {
                    let d = self.skip(k + 1, nested);
                    if self.kind(d) != TokenKind::Punct(Punct::Dot) {
                        return Err(Fail::NoMatch);
                    }
                    k = self.skip(d + 1, nested);
                }
                if !matches!(
                    self.kind(k),
                    TokenKind::Upper | TokenKind::Keyword(Keyword::SelfType)
                ) {
                    return Err(Fail::NoMatch);
                }
                self.path_rest(k + 1, nested, depth)
            }
            _ => Err(Fail::NoMatch),
        }
    }

    /// After a type name: optional `TypeArgs`.
    fn path_rest(&mut self, i: usize, nested: bool, depth: u32) -> Res {
        let k = self.skip(i, nested);
        if self.kind(k) == TokenKind::Punct(Punct::Lt) {
            self.args(k, depth)
        } else {
            Ok(i)
        }
    }

    /// `<` at `i`, types, `>`.
    fn args(&mut self, i: usize, depth: u32) -> Res {
        if depth > RECOGNISER_DEPTH {
            return Err(Fail::Depth);
        }
        if self.kind(i) != TokenKind::Punct(Punct::Lt) {
            return Err(Fail::NoMatch);
        }
        if let Some(r) = self.memo.args.get(&i) {
            return r.ok_or(Fail::NoMatch);
        }
        let r = self.list(i + 1, Punct::Gt, depth + 1, false);
        let r = match r {
            // `<>` has no type.
            Ok(end) if self.skip(i + 1, true) + 1 == end => Err(Fail::NoMatch),
            r => r,
        };
        if r != Err(Fail::Depth) {
            self.memo.args.insert(i, r.ok());
        }
        r
    }

    /// Types separated by commas, a trailing comma allowed, up to `close`.
    /// With `modes`, each type may follow `mut` or `take`.
    fn list(&mut self, i: usize, close: Punct, depth: u32, modes: bool) -> Res {
        let mut k = self.skip(i, true);
        loop {
            if self.kind(k) == TokenKind::Punct(close) {
                return Ok(k + 1);
            }
            if modes
                && matches!(
                    self.kind(k),
                    TokenKind::Keyword(Keyword::Mut | Keyword::Take)
                )
            {
                k = self.skip(k + 1, true);
            }
            let end = self.ty(k, true, depth)?;
            k = self.skip(end, true);
            match self.kind(k) {
                TokenKind::Punct(Punct::Comma) => k = self.skip(k + 1, true),
                TokenKind::Punct(p) if p == close => return Ok(k + 1),
                _ => return Err(Fail::NoMatch),
            }
        }
    }
}
