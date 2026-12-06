//! Foreign idioms detected by the parser (spec section 14, note 002).
//!
//! [`idiom_at`] runs only on the error path, when an E0050 is about to be
//! reported, and looks at no more than [`SCAN`] tokens. It picks E0020,
//! E0023–E0027, E0029–E0037, E0039, E0041 or E0042 from the note's table.
//! The string operators E0038 and E0042 (`"a" + b`, `"%d" % n`) parse, so
//! [`string_operator`] checks them on the success path. The
//! success path has no special cases, so `case`, `catch`, `from`, `try` and
//! `switch` stay valid names.

use super::Parser;
use crate::diag::{Applicability, Diagnostic, Edit};
use crate::loops::is_label;
use crate::token::{Keyword, Punct, TokenKind};

/// The most tokens one look scans along a line.
const SCAN: usize = 64;

/// What to write instead, for each code.
fn advice(code: &str) -> &'static str {
    match code {
        "E0020" => {
            "there are no exceptions (`try`, `catch`, `throw`): return a `Result` and \
             propagate errors with `?`"
        }
        "E0023" => "there is no C-style `for`: loop over a range, `for i in 0..n { … }`",
        "E0024" => "`let` bindings never change: a mutable variable is `var x = …`",
        "E0025" => {
            "there are no classes or inheritance: declare data with `type` and methods \
             with `impl`"
        }
        "E0026" => "there is no `c ? a : b`: write `if c { a } else { b }`",
        "E0027" => "there is no `async` or `await`: call the function and pass it `Io`",
        "E0029" => {
            "there are no macros: print with `io.console.print(…)` or log with \
             `io.log.info(…)`"
        }
        "E0030" => "an import names a module only: `import x`, then refer to `x.name`",
        "E0032" => "there is no indexing with `[…]`: use `xs.get(i)`",
        "E0033" => "there is no `switch` or `case`: use `match`",
        "E0034" => "there is no `new`: call the constructor, `Foo(…)`",
        "E0035" => "a function value is written `fn(x) { … }`",
        "E0036" => "functions are declared with `fn`",
        "E0037" => {
            "values are not references, and there is no `*`: mark `mut` at the parameter \
             and at the call"
        }
        "E0039" => "there is no `if let`: use `guard let … else { … }`, or `match`",
        "E0028" => "there is no `.expect(…)`: use `match`, `?` or `.or(…)`",
        "E0040" => "there is no `.take(n)`: use `.limit(n)`",
        "E0042" => "there is no `format!`: embed values with an `f` literal, `f\"total: {n}\"`",
        "E0041" => "there is no `yield`: return a `Seq` built with `Seq.unfold`",
        "E0043" => crate::codes::TEST_ADVICE,
        "E0044" => "the loop with no condition is `for { … }`",
        _ => "",
    }
}

/// The idiom diagnostic for an error at raw token `i`, if the tokens there
/// match one.
pub(crate) fn idiom_at(p: &Parser<'_>, i: usize) -> Option<Diagnostic> {
    if let Some(d) = spaced_prefix(p, i) {
        return Some(d);
    }
    let (code, at) = classify(p, i)?;
    // `let mut` is one mistake: the span covers both words.
    let span = if code == "E0024" {
        p.span_between(at, i)
    } else {
        p.span_at(at)
    };
    let mut d = Diagnostic::error(code, span, advice(code));
    if code == "E0024"
        && let Some(m) = p.cur.next_on_line(at)
        && p.cur.raw_kind(m) == TokenKind::Keyword(Keyword::Mut)
        && p.cur.next_on_line(m).map(|n| p.cur.raw_kind(n)) == Some(TokenKind::Lower)
    {
        d = d.with_fix(
            "write `var`",
            Applicability::Review,
            vec![Edit {
                span: p.span_between(at, m),
                replace: "var".to_string(),
            }],
        );
    }
    Some(d)
}

/// The code, and the raw token the diagnostic points at.
fn classify(p: &Parser<'_>, i: usize) -> Option<(&'static str, usize)> {
    let kind = |j: usize| p.cur.raw_kind(j);
    let word = |j: usize| {
        if kind(j) == TokenKind::Lower {
            p.text_at(j)
        } else {
            ""
        }
    };
    let k = kind(i);
    let next = p.cur.next_on_line(i);
    let prev = p.cur.prev_on_line(i);
    let start = p.stmt_start;

    // `take` is a keyword, so `.take(` stops the member name.
    if prev.map(kind) == Some(TokenKind::Punct(Punct::Dot))
        && k == TokenKind::Keyword(Keyword::Take)
    {
        return Some(("E0040", i));
    }

    if let Some(at) = foreign_test(p, i) {
        return Some(("E0043", at));
    }

    // The error token is the foreign word itself.
    match word(i) {
        "class" | "extends" => return Some(("E0025", i)),
        "def" | "func" | "function" if i == start => return Some(("E0036", i)),
        "async" if next.map(kind) == Some(TokenKind::Keyword(Keyword::Fn)) => {
            return Some(("E0027", i));
        }
        "from" if i == start && line_has(p, i, |t| t == TokenKind::Keyword(Keyword::Import)) => {
            return Some(("E0030", i));
        }
        "use" if i == start && next.map(kind) == Some(TokenKind::Lower) => {
            return Some(("E0030", i));
        }
        _ => {}
    }

    // A foreign word that parsed as a name, followed by what it governs.
    if let Some(w) = prev {
        let code = match word(w) {
            "throw" => Some("E0020"),
            "try" | "catch" if k == TokenKind::Punct(Punct::LBrace) => Some("E0020"),
            "await" | "async" => Some("E0027"),
            "yield" => Some("E0041"),
            "switch" | "case" => Some("E0033"),
            "lambda" => Some("E0035"),
            "def" | "func" | "function" => Some("E0036"),
            // A name directly before `{` is never valid, so `loop {` is
            // Rust's loop wherever it stands, as a value too.
            "loop" if k == TokenKind::Punct(Punct::LBrace) => Some("E0044"),
            _ => None,
        };
        if let Some(c) = code {
            return Some((c, w));
        }
        match (kind(w), k) {
            (TokenKind::Keyword(Keyword::If), TokenKind::Keyword(Keyword::Let)) => {
                return Some(("E0039", w));
            }
            (TokenKind::Keyword(Keyword::Let), TokenKind::Keyword(Keyword::Mut)) => {
                return Some(("E0024", w));
            }
            (TokenKind::Punct(Punct::Question), _)
                if line_has(p, i, |t| t == TokenKind::Punct(Punct::Colon)) =>
            {
                return Some(("E0026", w));
            }
            _ => {}
        }
    }

    // `catch (e) {` or `switch (x) {` at the start of a statement.
    if k == TokenKind::Punct(Punct::LBrace) {
        match word(start) {
            "try" | "catch" => return Some(("E0020", start)),
            "switch" => return Some(("E0033", start)),
            _ => {}
        }
    }

    // `name: loop {`: a label before Rust's endless loop.
    if i == start + 1
        && is_label(kind(start), k)
        && let Some(w) = next
        && word(w) == "loop"
        && p.cur.next_on_line(w).map(kind) == Some(TokenKind::Punct(Punct::LBrace))
    {
        return Some(("E0044", w));
    }

    // A loop's label, `name:`, comes before its keyword.
    let start = if is_label(
        kind(start),
        p.cur.next_on_line(start).map_or(TokenKind::Eof, kind),
    ) && i > start + 2
    {
        start + 2
    } else {
        start
    };

    // `for (;;)`, C's endless loop.
    if kind(start) == TokenKind::Keyword(Keyword::For)
        && let Some(open) = p.cur.next_on_line(start)
        && kind(open) == TokenKind::Punct(Punct::LParen)
        && let Some(a) = p.cur.next_on_line(open)
        && let Some(b) = p.cur.next_on_line(a)
        && kind(a) == TokenKind::Punct(Punct::Semi)
        && kind(b) == TokenKind::Punct(Punct::Semi)
    {
        return Some(("E0044", start));
    }

    // `for (i = 0; …)`: the error lies inside the parentheses after `for`.
    if kind(start) == TokenKind::Keyword(Keyword::For)
        && p.cur.next_on_line(start).map(kind) == Some(TokenKind::Punct(Punct::LParen))
        && i > start
        && i - start <= SCAN
        && !(start..i).any(|j| kind(j) == TokenKind::Keyword(Keyword::In))
    {
        return Some(("E0023", start));
    }

    let after_operand = prev.is_some_and(|w| ends_operand(kind(w)));
    match k {
        TokenKind::Punct(Punct::FatArrow) => Some(("E0035", i)),
        TokenKind::Punct(Punct::OrOr) if !after_operand => Some(("E0035", i)),
        TokenKind::Punct(Punct::Pipe) if !after_operand && pipe_params(p, i) => Some(("E0035", i)),
        TokenKind::Punct(Punct::Star) if !after_operand => Some(("E0037", i)),
        TokenKind::Keyword(Keyword::New) if next.map(kind) == Some(TokenKind::Upper) => {
            Some(("E0034", i))
        }
        TokenKind::Punct(Punct::Bang)
            if prev.is_some_and(|w| {
                kind(w) == TokenKind::Lower && p.span_at(w).end == p.span_at(i).start
            }) && next.map(kind) == Some(TokenKind::Punct(Punct::LParen)) =>
        {
            let w = prev.unwrap_or(i);
            Some((
                match word(w) {
                    "format" => "E0042",
                    "assert_eq" | "assert_ne" => "E0043",
                    _ => "E0029",
                },
                w,
            ))
        }
        TokenKind::Punct(Punct::LBracket) if after_operand => Some(("E0032", i)),
        _ => None,
    }
}

/// Whether the `|` at raw index `i` opens closure parameters on its line:
/// `|x|` or `|a, b|`.
fn pipe_params(p: &Parser<'_>, i: usize) -> bool {
    let mut j = i;
    let mut want_name = true;
    for _ in 0..SCAN {
        let Some(n) = p.cur.next_on_line(j) else {
            return false;
        };
        match (p.cur.raw_kind(n), want_name) {
            (TokenKind::Lower, true) => want_name = false,
            (TokenKind::Punct(Punct::Comma), false) => want_name = true,
            (TokenKind::Punct(Punct::Pipe), false) => return true,
            _ => return false,
        }
        j = n;
    }
    false
}

/// Whether a token of this kind can end an operand.
fn ends_operand(k: TokenKind) -> bool {
    matches!(
        k,
        TokenKind::Lower
            | TokenKind::Upper
            | TokenKind::Int
            | TokenKind::Float
            | TokenKind::StrEnd
            | TokenKind::Punct(Punct::RParen | Punct::RBracket | Punct::RBrace | Punct::Question)
            | TokenKind::Keyword(
                Keyword::True | Keyword::False | Keyword::SelfValue | Keyword::Todo
            )
    )
}

/// Whether a token after raw index `i` on its line, within [`SCAN`]
/// tokens, satisfies `f`.
fn line_has(p: &Parser<'_>, i: usize, f: impl Fn(TokenKind) -> bool) -> bool {
    let mut j = i;
    for _ in 0..SCAN {
        match p.cur.next_on_line(j) {
            Some(n) if f(p.cur.raw_kind(n)) => return true,
            Some(n) => j = n,
            None => return false,
        }
    }
    false
}

/// `f "x"`: the `f` prefix must touch the opening quote. E0050 at the
/// literal, with a fix that removes the space.
fn spaced_prefix(p: &Parser<'_>, i: usize) -> Option<Diagnostic> {
    if !matches!(p.cur.raw_kind(i), TokenKind::StrStart(_)) {
        return None;
    }
    let w = p.cur.prev_on_line(i)?;
    if p.cur.raw_kind(w) != TokenKind::Lower || p.text_at(w) != "f" {
        return None;
    }
    let gap = crate::span::Span::new(p.span_at(w).end as usize, p.span_at(i).start as usize);
    let d = Diagnostic::error(
        "E0050",
        p.span_between(w, i),
        "the `f` prefix must touch the opening quote: `f\"…\"`",
    )
    .with_fix(
        "remove the space",
        Applicability::Review,
        vec![Edit {
            span: gap,
            replace: String::new(),
        }],
    );
    Some(d)
}

/// E0038 or E0042 for a binary `+` or `%` with a string literal operand,
/// given the operator and the kinds of its two operand nodes. Strings have
/// no `+` (DOC-SPEC 6) and no `%`, so this is never legal code.
pub(crate) fn string_operator(
    op: Punct,
    lhs_string: bool,
    rhs_string: bool,
) -> Option<(&'static str, &'static str)> {
    match op {
        Punct::Plus if lhs_string || rhs_string => Some((
            "E0038",
            "`String` has no `+`: embed values with an `f` literal, as in `f\"{a}{b}\"`",
        )),
        Punct::Percent if lhs_string => Some((
            "E0042",
            "there is no `%` formatting: embed values with an `f` literal, as in \
             `f\"total: {n}\"`",
        )),
        _ => None,
    }
}

/// A test written in another language's form (E0043), at the raw token the
/// diagnostic points at: `test name { }` or `test "…" { }` (with or without
/// `integration`) starting a statement or item, `expect …` starting a
/// statement, and `func TestX(`. `test`, `expect` and `forall` are names, so
/// only a word followed by what a test block or `expect` would govern
/// counts; `expect(x)` and `let test = 1` parse.
fn foreign_test(p: &Parser<'_>, i: usize) -> Option<usize> {
    let kind = |j: usize| p.cur.raw_kind(j);
    let word = |j: usize| {
        if kind(j) == TokenKind::Lower {
            p.text_at(j)
        } else {
            ""
        }
    };
    let start = p.stmt_start;
    // The error is at most the second significant token after `start`, so
    // `expect -` then `}` on the next line still counts (TS-D3).
    let between = (start + 1..i)
        .take(SCAN)
        .filter(|&j| {
            !matches!(
                kind(j),
                TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
            )
        })
        .count();
    if i < start || i - start > SCAN || between > 1 {
        return None;
    }
    let first = if word(start) == "integration" {
        p.cur.next_on_line(start).filter(|&j| word(j) == "test")?
    } else {
        start
    };
    let next = p.cur.next_on_line(first);
    let operand = |j: usize| {
        matches!(
            kind(j),
            TokenKind::Lower
                | TokenKind::Upper
                | TokenKind::Int
                | TokenKind::Float
                | TokenKind::StrStart(_)
                | TokenKind::Keyword(Keyword::True | Keyword::False | Keyword::SelfValue)
                | TokenKind::Punct(Punct::Bang | Punct::Minus)
        ) || (kind(j) == TokenKind::Punct(Punct::LBracket)
            // `expect [1] == [1]`; `expect[0]` stays an index (TS-D1).
            && p.span_at(j).start > p.span_at(first).end)
    };
    match word(first) {
        "test"
            if next
                .is_some_and(|j| matches!(kind(j), TokenKind::Lower | TokenKind::StrStart(_))) =>
        {
            Some(start)
        }
        "expect" if first == start && next.is_some_and(operand) => Some(start),
        "func"
            if first == start
                && next.is_some_and(|j| {
                    kind(j) == TokenKind::Upper && p.text_at(j).starts_with("Test")
                }) =>
        {
            Some(start)
        }
        _ => None,
    }
}
