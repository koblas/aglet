//! The lexer (spec section 1).
//!
//! The lexer never fails. Every byte of input lies inside some token except
//! spaces, tabs and carriage returns (the last two are reported), and lexing
//! always ends with `Eof`. Every LF outside a string block is emitted as a
//! token; which ones end a statement depends on brackets the lexer cannot
//! classify, so the parser decides.

use crate::diag::{Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::token::{Keyword, Punct, StrForm, Token, TokenKind};

/// Spans are 32-bit, so a source file may hold at most this many bytes.
pub const MAX_SOURCE_LEN: usize = u32::MAX as usize;

#[derive(Debug)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn lex(src: &str) -> Lexed {
    if src.len() > MAX_SOURCE_LEN {
        return Lexed {
            tokens: vec![Token {
                kind: TokenKind::Eof,
                span: Span::new(0, 0),
                value: None,
            }],
            diagnostics: vec![too_large(src.len())],
        };
    }
    let mut lx = Lexer {
        src,
        pos: 0,
        limit: src.len(),
        tokens: Vec::new(),
        diags: Vec::new(),
        tabs: Vec::new(),
        crs: Vec::new(),
        lone_crs: Vec::new(),
        quote_line_end: 0,
        next_quote: NextQuote::default(),
        unclosed_line: 0,
    };
    lx.run();
    Lexed {
        tokens: lx.tokens,
        diagnostics: lx.diags,
    }
}

/// E0009 for a source of `len` bytes, past what a span can address.
pub fn too_large(len: usize) -> Diagnostic {
    Diagnostic::error(
        "lex-source-oversized",
        Span::new(0, 0),
        format!("source is {len} bytes; the limit is {MAX_SOURCE_LEN}"),
    )
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    /// Lexing stops here. It is the end of input, except while the inside
    /// of a placeholder is lexed as code: then it is the placeholder's `}`.
    limit: usize,
    tokens: Vec<Token>,
    diags: Vec<Diagnostic>,
    /// E0001 sites. Each cause is reported once, with one fix holding every
    /// edit, so a CRLF file yields one diagnostic rather than one per line.
    tabs: Vec<Edit>,
    crs: Vec<Edit>,
    /// Lone CRs outside strings. Reading one as a line ending is a guess, so
    /// they get their own diagnostic with a `review` fix.
    lone_crs: Vec<Edit>,
    /// The end of the line of the last `'` met.
    quote_line_end: usize,
    next_quote: NextQuote,
    /// The end of the line of the last `lex-char-not-closed`.
    unclosed_line: usize,
}

/// The next `'` of a line that no `\` escapes. One search serves every
/// quote before it, so a line of quotes takes linear time.
#[derive(Clone, Copy, Default)]
struct NextQuote {
    /// Where the search started. It never moves back.
    from: usize,
    line_end: usize,
    at: Option<usize>,
    /// The number of `"` between `from` and `at`.
    doubles: usize,
}

impl NextQuote {
    fn find(text: &str, from: usize, line_end: usize) -> Self {
        let mut doubles = 0;
        let mut escaped = false;
        let mut at = None;
        for (i, c) in text.char_indices() {
            match c {
                '\'' if !escaped => {
                    at = Some(from + i);
                    break;
                }
                '"' => doubles += 1,
                _ => {}
            }
            escaped = c == '\\' && !escaped;
        }
        Self {
            from,
            line_end,
            at,
            doubles,
        }
    }
}

/// What an escape is written in. After an unknown prefix (E0014), in `Raw`
/// text, escapes are taken as written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EscapeIn {
    Text,
    Raw,
    Char,
}

/// What one string literal has seen so far.
struct Lit {
    /// Where the literal starts, at its `f` when it has one.
    start: usize,
    embeds: bool,
    /// After an unknown prefix (E0014): escapes are taken as written.
    raw: bool,
    placeholders: usize,
}

/// A run of content between placeholders: where its span starts, and its
/// cooked value so far.
struct Part {
    start: usize,
    buf: String,
}

/// Whether a one-line literal can go on after a character.
enum Flow {
    Go,
    /// A placeholder ran into the end of the line.
    Broken,
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || is_combining_mark(c)
}

/// The main combining-mark blocks, so a decomposed `é` stays inside its
/// identifier (and draws E0002 there) instead of splitting it.
fn is_combining_mark(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{FE20}'..='\u{FE2F}')
}

/// Whether `word`, glued to a quote, reads as a literal prefix.
fn is_prefix(word: &str) -> bool {
    word.len() <= 2
        && word.chars().all(|c| c.is_ascii_alphabetic())
        && Keyword::from_word(word).is_none()
}

/// The length of the character literal at the start of `s`, one with an
/// escape the language does not have included.
fn char_literal_len(s: &str) -> Option<usize> {
    let rest = s.strip_prefix('\'')?;
    let len = match rest.chars().next()? {
        '\'' | '\n' => return None,
        '\\' => escape_len(rest),
        c => c.len_utf8(),
    };
    rest.get(len..)?.starts_with('\'').then_some(len + 2)
}

/// The length of the escape at the `\` that starts `s`, in the form of any
/// language: `\n`, `\u{E9}`, `\u00e9`, `\x41`, `\033`. A `\` that ends its
/// line stands alone.
fn escape_len(s: &str) -> usize {
    let rest = s.get(1..).unwrap_or_default();
    // Hex digits stand for the octal ones too: such an escape is an error.
    let digits = |from: usize, most: usize| {
        let tail = rest.get(from..).unwrap_or_default().chars();
        tail.take(most).take_while(char::is_ascii_hexdigit).count()
    };
    1 + match rest.chars().next() {
        None | Some('\n') => 0,
        Some('u') if rest.starts_with("u{") => {
            let inside = rest.get(2..).unwrap_or_default();
            match inside.find(['}', '\'', '\n']) {
                Some(i) if inside.get(i..).is_some_and(|t| t.starts_with('}')) => i + 3,
                _ => 2 + digits(2, 6),
            }
        }
        Some('x') => 1 + digits(1, 2),
        Some('u') => 1 + digits(1, 4),
        Some('U') => 1 + digits(1, 8),
        Some('0'..='9') => digits(0, 3),
        Some(c) => c.len_utf8(),
    }
}

/// The string literal of `text`, which stood between single quotes. Braces
/// stay as they are: after an `f` they are placeholders. `None` when `text`
/// has an escape that is none of a string or a character.
fn string_of(text: &str) -> Option<String> {
    let mut out = String::from("\"");
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let len = if c == '\\' {
            escape_len(rest)
        } else {
            c.len_utf8()
        };
        let (part, after) = rest.split_at_checked(len)?;
        match part {
            "\"" => out.push_str("\\\""),
            "\t" => out.push_str("\\t"),
            "\r" => out.push_str("\\r"),
            "\\'" => out.push('\''),
            "\\n" | "\\t" | "\\r" | "\\\\" | "\\\"" | "\\{" | "\\}" => out.push_str(part),
            _ if c == '\\' => {
                let hex = part.strip_prefix("\\u{")?.strip_suffix('}')?;
                let valid = hex.len() <= 6 && hex.chars().all(|c| c.is_ascii_hexdigit());
                char::from_u32(u32::from_str_radix(hex, 16).ok().filter(|_| valid)?)?;
                out.push_str(part);
            }
            _ => out.push_str(part),
        }
        rest = after;
    }
    out.push('"');
    Some(out)
}

/// How many lines the lexer searches for the `}` of a placeholder that a
/// block spreads over lines (L-23).
const PLACEHOLDER_LINES: usize = 8;

const PUNCT_CHARS: &str = "+-*/%=!<>&|.?,:;()[]{}@";

/// Whether `c` can begin a token, or is whitespace the lexer handles.
fn starts_token(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '"' | '\'' | '`' | '\u{FEFF}')
        || c.is_ascii_digit()
        || is_ident_start(c)
        || PUNCT_CHARS.contains(c)
}

/// The `std.time` constructor for a unit written after a number, as in
/// `800ms` (IMP-1). `m` is the old spelling of minutes.
fn time_fn(unit: &str) -> Option<&'static str> {
    Some(match unit {
        "ns" => "ns",
        "us" => "us",
        "ms" => "ms",
        "s" => "seconds",
        "m" | "min" => "minutes",
        "h" => "hours",
        _ => return None,
    })
}

impl<'a> Lexer<'a> {
    fn slice(&self, start: usize, end: usize) -> &'a str {
        self.src.get(start..end).unwrap_or_default()
    }

    fn rest(&self) -> &'a str {
        self.src.get(self.pos..self.limit).unwrap_or_default()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek_nth(&self, n: usize) -> Option<char> {
        self.rest().chars().nth(n)
    }

    /// Advances past the next character, if there is one.
    fn bump(&mut self) {
        if let Some(c) = self.peek() {
            self.pos += c.len_utf8();
        }
    }

    fn bump_n(&mut self, n: usize) {
        for _ in 0..n {
            self.bump();
        }
    }

    fn eat_while(&mut self, f: impl Fn(char) -> bool) {
        while let Some(c) = self.peek() {
            if !f(c) {
                break;
            }
            self.pos += c.len_utf8();
        }
    }

    fn push(&mut self, kind: TokenKind, start: usize) {
        self.push_value(kind, start, None);
    }

    fn push_value(&mut self, kind: TokenKind, start: usize, value: Option<String>) {
        self.tokens.push(Token {
            kind,
            span: Span::new(start, self.pos),
            value,
        });
    }

    fn error(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    /// The end of the line holding `at`: its LF, or the limit. A CR right
    /// before the LF is left out.
    fn line_end(&self, at: usize) -> usize {
        let end = self
            .src
            .get(at..self.limit)
            .and_then(|s| s.find('\n'))
            .map_or(self.limit, |n| at + n);
        if end > at && self.src.as_bytes().get(end - 1) == Some(&b'\r') {
            end - 1
        } else {
            end
        }
    }

    fn run(&mut self) {
        while let Some(c) = self.peek() {
            self.lex_code(c);
        }
        self.push(TokenKind::Eof, self.pos);
        let tabs = std::mem::take(&mut self.tabs);
        self.report_format(
            "tab",
            "replace tabs (two spaces in code and comments, `\\t` in strings)",
            Applicability::Safe,
            tabs,
        );
        let crs = std::mem::take(&mut self.crs);
        self.report_format(
            "carriage return",
            "remove carriage returns before LF (in a string, write `\\r`)",
            Applicability::Safe,
            crs,
        );
        let lone = std::mem::take(&mut self.lone_crs);
        self.report_format(
            "lone carriage return",
            "treat each lone carriage return as a line ending (LF)",
            Applicability::Review,
            lone,
        );
    }

    fn report_format(
        &mut self,
        what: &str,
        fix: &str,
        applicability: Applicability,
        edits: Vec<Edit>,
    ) {
        let Some(first) = edits.first() else { return };
        let message = match edits.len() {
            1 => format!("{what} in source"),
            n => format!("{what} in source ({n} occurrences)"),
        };
        let d = Diagnostic::error("lex-whitespace-forbidden", first.span, message);
        self.error(d.with_fix(fix, applicability, edits));
    }

    fn format_issue(&mut self, tab: bool, start: usize, replace: &str) {
        let edit = Edit {
            span: Span::new(start, self.pos),
            replace: replace.into(),
        };
        if tab {
            self.tabs.push(edit);
        } else {
            self.crs.push(edit);
        }
    }

    fn lone_cr(&mut self, start: usize) {
        self.lone_crs.push(Edit {
            span: Span::new(start, self.pos),
            replace: "\n".into(),
        });
    }

    // ---- code mode -------------------------------------------------------

    fn lex_code(&mut self, c: char) {
        let start = self.pos;
        match c {
            ' ' => self.eat_while(|c| c == ' '),
            '\t' => {
                self.bump();
                self.format_issue(true, start, "  ");
            }
            '\r' => {
                // Lines end only at LF. A CR before LF is dropped; a lone CR
                // is taken to be an old line ending and becomes LF.
                self.bump();
                if self.peek() == Some('\n') {
                    self.format_issue(false, start, "");
                } else {
                    self.lone_cr(start);
                }
            }
            '\n' => {
                self.bump();
                self.push(TokenKind::Newline, start);
            }
            '\u{FEFF}' => {
                self.bump();
                let d = Diagnostic::error(
                    "lex-bom-forbidden",
                    Span::new(start, self.pos),
                    "byte order mark; source is UTF-8 without one",
                )
                .with_replacement("remove it", Applicability::Safe, "");
                self.error(d);
                self.push(TokenKind::Error, start);
            }
            '#' if self.rest().starts_with("#[test]") => {
                self.pos += "#[test]".len();
                self.error(Diagnostic::error(
                    "foreign-test-form",
                    Span::new(start, self.pos),
                    crate::codes::TEST_ADVICE,
                ));
                self.push(TokenKind::Error, start);
            }
            '/' if self.peek_nth(1) == Some('/') => self.lex_comment(),
            '/' if self.peek_nth(1) == Some('*') => self.lex_block_comment(),
            '"' => self.lex_string(start, false, false),
            '\'' => self.lex_single_quoted(),
            '`' => self.lex_backtick(),
            '0'..='9' => self.lex_number(),
            c if is_ident_start(c) => self.lex_word(),
            '{' => {
                self.bump();
                self.push(TokenKind::Punct(Punct::LBrace), start);
            }
            '}' => {
                self.bump();
                self.push(TokenKind::Punct(Punct::RBrace), start);
            }
            c if PUNCT_CHARS.contains(c) => self.lex_punct(c),
            _ => self.lex_unexpected(),
        }
    }

    fn lex_comment(&mut self) {
        let start = self.pos;
        let rest = self.rest();
        let doc = rest.starts_with("///") && !rest.starts_with("////");
        while let Some(c) = self.peek() {
            if c == '\n' || (c == '\r' && self.peek_nth(1) == Some('\n')) {
                break;
            }
            let at = self.pos;
            self.bump();
            match c {
                '\t' => self.format_issue(true, at, "  "),
                '\r' => self.lone_cr(at),
                _ => {}
            }
        }
        let kind = if doc {
            TokenKind::DocComment
        } else {
            TokenKind::Comment
        };
        self.push(kind, start);
    }

    /// `/* ... */`, up to the closing `*/` or the end of input. One error
    /// token covers it, newlines included.
    fn lex_block_comment(&mut self) {
        let start = self.pos;
        self.bump_n(2);
        match self.rest().find("*/") {
            Some(i) => self.pos += i + 2,
            None => self.pos = self.limit,
        }
        self.error(Diagnostic::error(
            "foreign-block-comment",
            Span::new(start, self.pos),
            "there are no block comments; start each line with `//`",
        ));
        self.push(TokenKind::Error, start);
    }

    /// `'…'`: a character literal, which holds one character or escape. Any
    /// other text up to a `'` that closes it is one
    /// `lex-single-quote-forbidden`. Else the `'` is one
    /// `lex-char-not-closed`, which takes in the character after it and any
    /// letters, digits or `_` right after that, and no later quote.
    fn lex_single_quoted(&mut self) {
        let start = self.pos;
        let end = self.quote_line(start);
        let line = self.slice(start, end);
        if let Some(len) = char_literal_len(line) {
            self.bump();
            let value = self.quoted_char();
            // An escape the language does not have can end after its error.
            self.pos = start + len;
            let kind = value.map_or(TokenKind::Error, |_| TokenKind::Char);
            return self.push_value(kind, start, value.map(String::from));
        }
        if let Some((close, quotes)) = self.quoted_end(start) {
            self.pos = close;
            return self.quoted_text(start, self.slice(start + quotes, close - quotes));
        }
        if line.starts_with("'''") {
            return self.quoted_quote();
        }
        let after = line.get(1..).unwrap_or_default();
        self.pos += 1 + match after.chars().next() {
            Some('\\') => escape_len(after),
            c => c.map_or(0, char::len_utf8),
        };
        self.eat_while(is_ident_continue);
        self.error(Diagnostic::error(
            "lex-char-not-closed",
            Span::new(start, self.pos),
            "character literal is not closed: a `'` closes it after its one character, as in \
             `'a'`",
        ));
        self.push(TokenKind::Error, start);
        self.unclosed_line = end;
    }

    /// The end of the line that holds the `'` at `at`. Quotes are met in
    /// order, so one search serves all those of a line.
    fn quote_line(&mut self, at: usize) -> usize {
        if at >= self.quote_line_end {
            self.quote_line_end = self.line_end(at);
        }
        self.quote_line_end
    }

    /// Where the text that the `'` at `open` starts ends, after the quote
    /// that closes it, and the number of quotes on each side: `'''` is closed
    /// by `'''`. A `'` is closed by the next one that no `\` escapes, when no
    /// letter, digit or `_` follows that and the text has an even number of
    /// `"`. Else that quote is an apostrophe, or starts a literal, and there
    /// is no end.
    fn quoted_end(&mut self, open: usize) -> Option<(usize, usize)> {
        let end = self.quote_line(open);
        if let Some(rest) = self.slice(open, end).strip_prefix("'''") {
            return rest.find("'''").map(|i| (open + i + 6, 3));
        }
        let from = open + 1;
        let known = self.next_quote;
        self.next_quote = if known.line_end == end && known.at.is_none_or(|at| from <= at) {
            let passed = self.slice(known.from, from).matches('"').count();
            NextQuote {
                from,
                doubles: known.doubles.saturating_sub(passed),
                ..known
            }
        } else {
            NextQuote::find(self.slice(from, end), from, end)
        };
        let NextQuote { at, doubles, .. } = self.next_quote;
        let close = at.filter(|_| doubles.is_multiple_of(2))? + 1;
        let next = self.slice(close, end).chars().next();
        (!next.is_some_and(is_ident_continue)).then_some((close, 1))
    }

    /// The character or escape after a `'`; `None` for an escape it reports.
    fn quoted_char(&mut self) -> Option<char> {
        let at = self.pos;
        let c = self.peek()?;
        if c == '\\' {
            return self.lex_escape(EscapeIn::Char);
        }
        self.bump();
        if matches!(c, '\t' | '\r') {
            // As in a string, the character is kept, as its escape.
            let fix = if c == '\t' { "\\t" } else { "\\r" };
            self.format_issue(c == '\t', at, fix);
        }
        Some(c)
    }

    /// `'''`, with no other `'''` on its line.
    fn quoted_quote(&mut self) {
        let start = self.pos;
        self.pos += 3;
        self.error(
            Diagnostic::error(
                "lex-single-quote-forbidden",
                Span::new(start, self.pos),
                "single quotes hold exactly one character, and `'` itself is written `'\\''`",
            )
            .with_replacement("write `'\\''`", Applicability::Review, "'\\''"),
        );
        self.push(TokenKind::Error, start);
    }

    /// `text`, in single quotes from `start` to `self.pos`: the fix writes
    /// the string. With an escape AGL does not have, what the text holds is
    /// a guess, and there is no fix. After an unclosed quote on the line,
    /// which quotes pair up is a guess, and the fix is for review.
    fn quoted_text(&mut self, start: usize, text: &str) {
        let mut d = Diagnostic::error(
            "lex-single-quote-forbidden",
            Span::new(start, self.pos),
            "single quotes hold exactly one character; text is a string, written with `\"`",
        );
        if let Some(fixed) = string_of(text) {
            let applicability = if start < self.unclosed_line {
                Applicability::Review
            } else {
                Applicability::Safe
            };
            d = d.with_replacement(format!("write `{fixed}`"), applicability, fixed);
        }
        self.error(d);
        self.push(TokenKind::Error, start);
    }

    /// `` `...` ``, on one line or several, is a template string from
    /// another language: one E0042. A lone backtick is an unexpected
    /// character.
    fn lex_backtick(&mut self) {
        let start = self.pos;
        let Some(close) = self.rest().get(1..).and_then(|l| l.find('`')) else {
            return self.lex_unexpected();
        };
        self.pos += close + 2;
        self.error(Diagnostic::error(
            "foreign-interpolation-syntax",
            Span::new(start, self.pos),
            "there are no backtick strings; embed values with an `f` literal, as in \
             `f\"total: {n}\"`",
        ));
        self.push(TokenKind::Error, start);
    }

    /// A run of characters that cannot start a token: one error, one token.
    fn lex_unexpected(&mut self) {
        let start = self.pos;
        self.bump();
        self.eat_while(|c| !starts_token(c));
        let text = self.slice(start, self.pos);
        let shown: String = text.chars().flat_map(char::escape_default).collect();
        let what = if text.chars().count() == 1 {
            "unexpected character"
        } else {
            "unexpected characters"
        };
        self.error(Diagnostic::error(
            "lex-character-invalid",
            Span::new(start, self.pos),
            format!("{what} `{shown}`"),
        ));
        self.push(TokenKind::Error, start);
    }

    /// An identifier, or the prefix of a string literal. `f` glued to a `"`
    /// is the `f` prefix. Any other short word glued to one, as in `r"…"`,
    /// is a prefix from another language (E0014).
    fn lex_word(&mut self) {
        let start = self.pos;
        let rest = self.rest();
        let len = rest
            .find(|c: char| !is_ident_continue(c))
            .unwrap_or(rest.len());
        let word = rest.get(..len).unwrap_or_default();
        if rest.get(len..).is_some_and(|r| r.starts_with('"')) {
            if word == "f" {
                self.pos += len;
                return self.lex_string(start, true, false);
            }
            if is_prefix(word) {
                self.pos += len;
                self.error(Diagnostic::error(
                    "lex-literal-prefix-invalid",
                    Span::new(start, self.pos),
                    format!(
                        "`{word}\"` is not a string literal: `f` is the only literal prefix, and \
                         there are no raw or byte strings"
                    ),
                ));
                self.push(TokenKind::Error, start);
                let quote = self.pos;
                return self.lex_string(quote, false, true);
            }
        }
        if rest.get(len..).is_some_and(|r| r.starts_with('\'')) && word != "f" && is_prefix(word) {
            let quote = start + len;
            let end = self.quote_line(quote);
            let literal = char_literal_len(self.slice(quote, end)).map(|len| quote + len);
            if let Some(close) = literal.or_else(|| Some(self.quoted_end(quote)?.0)) {
                self.pos = close;
                self.error(Diagnostic::error(
                    "lex-literal-prefix-invalid",
                    Span::new(start, self.pos),
                    format!(
                        "`{word}'` starts no literal: `f` is the only literal prefix, for a \
                         string, and there are no byte characters; a code point is `Int('a')`"
                    ),
                ));
                self.push(TokenKind::Error, start);
                return;
            }
        }
        self.lex_ident();
    }

    fn lex_ident(&mut self) {
        let start = self.pos;
        self.eat_while(is_ident_continue);
        let text = self.slice(start, self.pos);
        if text == "_" {
            return self.push(TokenKind::Wildcard, start);
        }
        if let Some(kw) = Keyword::from_word(text) {
            return self.push(TokenKind::Keyword(kw), start);
        }
        let upper = text.chars().next().is_some_and(char::is_uppercase);
        let kind = if upper {
            TokenKind::Upper
        } else {
            TokenKind::Lower
        };
        let lower_ok = text.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
            && text
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        let upper_ok = text.starts_with(|c: char| c.is_ascii_uppercase())
            && text.chars().all(|c| c.is_ascii_alphanumeric());
        if !(lower_ok || upper_ok) {
            self.bad_identifier(start, text, upper);
        }
        self.push(kind, start);
    }

    fn bad_identifier(&mut self, start: usize, text: &str, upper: bool) {
        let span = Span::new(start, self.pos);
        if !text.is_ascii() {
            let msg = format!("identifier `{text}` uses characters outside ASCII");
            return self.error(Diagnostic::error("lex-identifier-invalid", span, msg));
        }
        let (fixed, msg) = if upper {
            let msg = format!("type-level name `{text}` must be `[A-Z][A-Za-z0-9]*`");
            (to_upper_camel(text), msg)
        } else {
            let msg = format!("value-level name `{text}` must be `[a-z_][a-z0-9_]*`");
            (to_snake(text), msg)
        };
        let mut d = Diagnostic::error("lex-identifier-invalid", span, msg);
        // A rename that lands on a reserved word would trade one error for another.
        if !fixed.is_empty() && fixed != "_" && Keyword::from_word(&fixed).is_none() {
            d = d.with_replacement(format!("rename to `{fixed}`"), Applicability::Review, fixed);
        }
        self.error(d);
    }

    fn lex_punct(&mut self, c: char) {
        use Punct::*;
        let start = self.pos;
        let next = self.peek_nth(1);
        let after = self.peek_nth(2);
        let (len, punct) = match (c, next) {
            ('+', Some('+')) => {
                return self.compound(start, "`++` is not an operator; write `x = x + 1`");
            }
            ('+' | '-' | '*' | '/' | '%', Some('=')) => {
                let msg = format!("there is no `{c}=`; write `x = x {c} y`");
                return self.compound(start, &msg);
            }
            ('-', Some('-')) if !self.operand_follows(2) => {
                return self.compound(start, "`--` is not an operator; write `x = x - 1`");
            }
            ('+', _) => (1, Plus),
            ('-', Some('>')) => (2, Arrow),
            ('-', _) => (1, Minus),
            ('*', _) => (1, Star),
            ('/', _) => (1, Slash),
            ('%', _) => (1, Percent),
            ('=', Some('=')) => (2, EqEq),
            ('=', Some('>')) => (2, FatArrow),
            ('=', _) => (1, Eq),
            ('!', Some('=')) => (2, NotEq),
            ('!', _) => (1, Bang),
            ('<', Some('=')) => (2, Le),
            ('<', _) => (1, Lt),
            ('>', Some('=')) => (2, Ge),
            ('>', _) => (1, Gt),
            ('&', Some('&')) => (2, AndAnd),
            ('&', _) => {
                self.bump();
                let d = Diagnostic::error(
                    "foreign-reference-pointer",
                    Span::new(start, self.pos),
                    "`&` is not an operator: values are not references, and there are no \
                     bitwise operators",
                );
                self.error(d);
                return self.push(TokenKind::Error, start);
            }
            ('|', Some('|')) => (2, OrOr),
            ('|', _) => (1, Pipe),
            ('.', Some('.')) if after == Some('=') => (3, DotDotEq),
            ('.', Some('.')) if after == Some('<') => (3, DotDotLt),
            ('.', Some('.')) => (2, DotDot),
            ('.', _) => (1, Dot),
            ('?', _) => (1, Question),
            ('@', _) => (1, At),
            (',', _) => (1, Comma),
            (':', _) => (1, Colon),
            (';', _) => (1, Semi),
            ('(', _) => (1, LParen),
            (')', _) => (1, RParen),
            ('[', _) => (1, LBracket),
            (']', _) => (1, RBracket),
            _ => return self.lex_unexpected(),
        };
        self.bump_n(len);
        self.push(TokenKind::Punct(punct), start);
    }

    /// Whether an operand starts after `skip` characters and any spaces, so
    /// that `a -- b` reads as `a - -b`.
    fn operand_follows(&self, skip: usize) -> bool {
        self.rest()
            .chars()
            .skip(skip)
            .find(|c| *c != ' ')
            .is_some_and(|c| is_ident_continue(c) || matches!(c, '(' | '[' | '"' | '-' | '!'))
    }

    fn compound(&mut self, start: usize, message: &str) {
        self.bump_n(2);
        self.error(Diagnostic::error(
            "foreign-compound-assignment",
            Span::new(start, self.pos),
            message,
        ));
        self.push(TokenKind::Error, start);
    }

    // ---- numbers ---------------------------------------------------------

    fn lex_number(&mut self) {
        let start = self.pos;
        if self.peek() == Some('0') {
            match self.peek_nth(1) {
                Some('x') => return self.lex_radix(start, "0x", 16, "hex"),
                Some('b') => return self.lex_radix(start, "0b", 2, "binary"),
                _ => {}
            }
        }

        // Decimal: int part, optional fraction, optional exponent.
        let int_start = self.pos;
        self.eat_while(|c| c.is_ascii_digit() || c == '_');
        let int_part = self.slice(int_start, self.pos);
        let mut frac_part = None;
        if self.peek() == Some('.') && self.peek_nth(1).is_some_and(|c| c.is_ascii_digit()) {
            self.bump();
            let s = self.pos;
            self.eat_while(|c| c.is_ascii_digit() || c == '_');
            frac_part = Some(self.slice(s, self.pos));
        }
        let exp_follows = match (self.peek(), self.peek_nth(1), self.peek_nth(2)) {
            (Some('e' | 'E'), Some(d), _) if d.is_ascii_digit() => true,
            (Some('e' | 'E'), Some('+' | '-'), Some(d)) if d.is_ascii_digit() => true,
            _ => false,
        };
        let mut exp = None;
        if exp_follows {
            let letter_at = self.pos;
            self.bump();
            let sign_at = self.pos;
            if matches!(self.peek(), Some('+' | '-')) {
                self.bump();
            }
            let digits_at = self.pos;
            self.eat_while(|c| c.is_ascii_digit() || c == '_');
            exp = Some((
                self.slice(letter_at, sign_at),
                self.slice(sign_at, digits_at),
                self.slice(digits_at, self.pos),
            ));
        }
        let core_end = self.pos;
        let is_float = frac_part.is_some() || exp.is_some();

        // A letter glued on makes the whole literal one E0003; nothing else
        // about its spelling is reported.
        if self.has_suffix() {
            let digits = strip_leading_zeros(&normalize_group(int_part)).replace('_', "");
            return self.letter_after(start, int_part == "0", is_float, &digits);
        }

        // `canonical` keeps the exponent as written: its letter case and a
        // `+` are layout, which the formatter owns. `value` is normalized.
        let mut canonical = strip_leading_zeros(&normalize_group(int_part));
        if let Some(f) = frac_part {
            canonical.push('.');
            canonical.push_str(&normalize_group(f));
        }
        let mut value = canonical.clone();
        if let Some((letter, sign, digits)) = exp {
            let digits = normalize_group(digits);
            if frac_part.is_none() {
                // `1e9`: a Float needs digits on both sides of the dot.
                let fixed = format!("{canonical}.0{letter}{sign}{digits}");
                let d = Diagnostic::error(
                    "lex-number-invalid",
                    Span::new(start, core_end),
                    "a Float literal needs digits on both sides of the dot",
                )
                .with_replacement(
                    format!("write `{fixed}`"),
                    Applicability::Safe,
                    fixed.clone(),
                );
                self.error(d);
                value.push_str(".0");
            } else {
                canonical.push_str(letter);
                canonical.push_str(sign);
                canonical.push_str(&digits);
                self.check_canonical(start, &canonical);
            }
            value.push('e');
            if sign == "-" {
                value.push('-');
            }
            value.push_str(&digits);
        } else {
            self.check_canonical(start, &canonical);
        }
        let kind = if is_float {
            TokenKind::Float
        } else {
            TokenKind::Int
        };
        self.push_value(kind, start, Some(value.replace('_', "")))
    }

    /// `0x…` or `0b…`, with `prefix` already known to be at `start`.
    fn lex_radix(&mut self, start: usize, prefix: &str, radix: u32, name: &str) {
        self.bump_n(2);
        let digits_start = self.pos;
        self.eat_while(|c| c.is_digit(radix) || c == '_');
        let digits = self.slice(digits_start, self.pos);
        if self.peek().is_some_and(|c| c.is_ascii_digit()) {
            // Only binary can stop at a decimal digit, as in `0b12`.
            self.eat_while(is_ident_continue);
            let written = self.slice(start, self.pos);
            self.error(Diagnostic::error(
                "lex-number-invalid",
                Span::new(start, self.pos),
                format!("`{written}` is not a {name} literal: its digits are 0 and 1"),
            ));
            return self.push(TokenKind::Error, start);
        }
        if self.has_suffix() {
            return self.letter_after(start, false, false, "");
        }
        if digits.chars().all(|c| c == '_') {
            self.error(Diagnostic::error(
                "lex-number-invalid",
                Span::new(start, self.pos),
                format!("`{prefix}` must be followed by digits"),
            ));
            return self.push(TokenKind::Error, start);
        }
        let canonical = format!("{prefix}{}", normalize_group(digits));
        self.check_canonical(start, &canonical);
        self.push_value(TokenKind::Int, start, Some(canonical.replace('_', "")));
    }

    fn has_suffix(&self) -> bool {
        self.peek().is_some_and(is_ident_start)
    }

    /// E0003: the number at `start..self.pos` has letters glued on. One
    /// error token covers both. `zero` says the number is a lone `0`, where
    /// the letters may be a radix prefix; `digits` is a decimal Int's value,
    /// empty for any other literal.
    fn letter_after(&mut self, start: usize, zero: bool, is_float: bool, digits: &str) {
        let suffix_start = self.pos;
        self.eat_while(is_ident_continue);
        let suffix = self.slice(suffix_start, self.pos);
        let written = self.slice(start, self.pos);
        let span = Span::new(start, self.pos);
        let d = if zero && !is_float && suffix.starts_with(['X', 'B', 'o', 'O']) {
            let d = Diagnostic::error(
                "lex-number-suffix-invalid",
                span,
                format!(
                    "`{written}`: the radix prefixes are `0x` and `0b`; there are no octal \
                     literals"
                ),
            );
            match suffix.strip_prefix(['X', 'B']) {
                Some(rest) => {
                    let fixed = format!(
                        "0{}{rest}",
                        suffix.get(..1).unwrap_or_default().to_lowercase()
                    );
                    d.with_replacement(format!("write `{fixed}`"), Applicability::Review, fixed)
                }
                None => d,
            }
        } else if let Some(f) = time_fn(suffix).filter(|_| !is_float && !digits.is_empty()) {
            let fixed = format!("time.{f}({digits})");
            Diagnostic::error(
                "lex-number-suffix-invalid",
                span,
                format!(
                    "`{written}`: there are no unit suffixes; a duration is a library value, \
                     built with `std.time`"
                ),
            )
            .with_replacement(format!("write `{fixed}`"), Applicability::Review, fixed)
        } else {
            Diagnostic::error(
                "lex-number-suffix-invalid",
                span,
                format!("`{written}`: a number literal cannot be followed directly by a letter"),
            )
        };
        self.error(d);
        self.push(TokenKind::Error, start);
    }

    fn check_canonical(&mut self, start: usize, canonical: &str) {
        let end = self.pos;
        let written = self.slice(start, end);
        if written == canonical {
            return;
        }
        // Reports E0019 when the literal is not written as `canonical`.
        // Dropping a leading zero guesses intent (was `0755` meant as
        // octal?), so that fix is `review`; an underscore fix is `safe`.
        let int_end = written.find(['.', 'e', 'E']).unwrap_or(written.len());
        let int_written = written.get(..int_end).unwrap_or_default();
        let int_digits = int_written.replace('_', "");
        let leading_zero = !written.starts_with("0x")
            && !written.starts_with("0b")
            && int_digits.len() > 1
            && int_digits.starts_with('0');
        let (message, applicability) = if leading_zero {
            (
                "number literal has a leading zero; there are no octal literals",
                Applicability::Review,
            )
        } else {
            ("misplaced `_` in number literal", Applicability::Safe)
        };
        let d = Diagnostic::error("lex-number-not-canonical", Span::new(start, end), message)
            .with_replacement(format!("write `{canonical}`"), applicability, canonical);
        self.error(d);
    }

    // ---- strings ---------------------------------------------------------

    /// A string literal starting at `start` (its `f`, when `embeds`), with
    /// `self.pos` at its first `"`. Emits every token of the literal.
    fn lex_string(&mut self, start: usize, embeds: bool, raw: bool) {
        let mut lit = Lit {
            start,
            embeds,
            raw,
            placeholders: 0,
        };
        if self.rest().starts_with("\"\"\"") {
            self.bump_n(3);
            let form = if embeds {
                StrForm::FBlock
            } else {
                StrForm::Block
            };
            self.push(TokenKind::StrStart(form), start);
            return self.lex_block(&mut lit);
        }
        self.bump();
        let form = if embeds { StrForm::F } else { StrForm::Plain };
        self.push(TokenKind::StrStart(form), start);
        let mut part = Part {
            start: self.pos,
            buf: String::new(),
        };
        loop {
            match self.peek() {
                None | Some('\n') => break self.line_broken(&lit, &mut part, true),
                Some('\r') if self.peek_nth(1) == Some('\n') => {
                    break self.line_broken(&lit, &mut part, true);
                }
                Some('"') => {
                    self.flush_part(&mut part);
                    let s = self.pos;
                    self.bump();
                    self.push(TokenKind::StrEnd, s);
                    self.no_placeholder(&lit);
                    break;
                }
                Some(c) => {
                    if let Flow::Broken = self.string_char(c, &mut lit, &mut part, false) {
                        break self.line_broken(&lit, &mut part, false);
                    }
                }
            }
        }
    }

    /// E0005: the one-line literal `lit` reaches the end of its line. The
    /// fix closes it there, unless a placeholder is open (`f"{x`), where
    /// where the literal should end is a guess.
    fn line_broken(&mut self, lit: &Lit, part: &mut Part, fixable: bool) {
        self.flush_part(part);
        let mut d = Diagnostic::error(
            "lex-string-not-closed",
            Span::new(lit.start, self.pos),
            "string literal is not closed on its line; a string over several lines is a \
             `\"\"\"` block",
        );
        let before = self.slice(lit.start, self.pos);
        let slashes = before.len() - before.trim_end_matches('\\').len();
        if fixable && slashes.is_multiple_of(2) {
            d = d.with_fix(
                "close it at the end of the line",
                Applicability::Review,
                vec![Edit {
                    span: Span::new(self.pos, self.pos),
                    replace: "\"".into(),
                }],
            );
        }
        self.error(d);
    }

    /// E0006 for a well-formed `f` literal that embeds nothing.
    fn no_placeholder(&mut self, lit: &Lit) {
        if !lit.embeds || lit.placeholders > 0 {
            return;
        }
        let d = Diagnostic::error(
            "lex-placeholder-missing",
            Span::new(lit.start, self.pos),
            "`f` literal with no placeholder; a constant is written without the `f`",
        )
        .with_fix(
            "remove the `f`",
            Applicability::Safe,
            vec![Edit {
                span: Span::new(lit.start, lit.start + 1),
                replace: String::new(),
            }],
        );
        self.error(d);
    }

    /// One character of string content at `self.pos`.
    fn string_char(&mut self, c: char, lit: &mut Lit, part: &mut Part, block: bool) -> Flow {
        let s = self.pos;
        match c {
            '{' if lit.embeds => {
                self.flush_part(part);
                let ok = self.placeholder(block);
                lit.placeholders += 1;
                part.start = self.pos;
                if !ok {
                    return Flow::Broken;
                }
            }
            '}' if lit.embeds => {
                self.bump();
                self.error(
                    Diagnostic::error(
                        "lex-brace-not-escaped",
                        Span::new(s, self.pos),
                        "a literal `}` in an `f` literal is written `\\}`",
                    )
                    .with_replacement("escape it", Applicability::Safe, "\\}"),
                );
                part.buf.push('}');
            }
            '$' if lit.embeds && self.peek_nth(1) == Some('{') => {
                self.bump();
                self.error(Diagnostic::error(
                    "foreign-interpolation-syntax",
                    Span::new(s, self.pos),
                    "a placeholder is `{expr}`, with no `$`",
                ));
                part.buf.push('$');
            }
            '\\' => {
                if let Some(ch) = self.lex_escape(if lit.raw {
                    EscapeIn::Raw
                } else {
                    EscapeIn::Text
                }) {
                    part.buf.push(ch);
                }
            }
            '\t' | '\r' => {
                self.bump();
                // Inside a string the character is kept, as its escape.
                let fix = if c == '\t' { "\\t" } else { "\\r" };
                self.format_issue(c == '\t', s, fix);
                part.buf.push(c);
            }
            _ => {
                self.bump();
                part.buf.push(c);
            }
        }
        Flow::Go
    }

    fn flush_part(&mut self, part: &mut Part) {
        if self.pos > part.start {
            let value = std::mem::take(&mut part.buf);
            self.push_value(TokenKind::StrPart, part.start, Some(value));
        }
        part.start = self.pos;
    }

    /// A placeholder at the `{` at `self.pos`. It ends at the `}` that
    /// balances that `{` on the same line. Its inside is lexed as code;
    /// when it is not a simple expression's text (IMP-7) it is one E0007
    /// and one error token. Returns false when the line ends first in a
    /// one-line literal: that literal is broken (E0005), and the rest of
    /// the line is one error token.
    fn placeholder(&mut self, block: bool) -> bool {
        let open = self.pos;
        let close = match self.balancing(open, 1) {
            Ok(close) => close,
            Err(end) if !block => {
                self.pos = end;
                self.push(TokenKind::Error, open);
                return false;
            }
            Err(end) => {
                // In a block the writer may have spread one placeholder over
                // a few lines: it is one E0007, up to the `}` that balances
                // it. The search is bounded, so lexing stays linear.
                self.pos = self
                    .balancing(open, PLACEHOLDER_LINES)
                    .map_or(end, |c| c + 1);
                return self.broken_placeholder(open);
            }
        };
        let inside = self.slice(open + 1, close);
        let why = if inside.trim_matches(' ').is_empty() {
            Some("empty placeholder")
        } else if let Some(quote) = inside.chars().find(|c| matches!(c, '"' | '\'')) {
            Some(if quote == '"' {
                "a placeholder cannot hold a string literal"
            } else {
                "a placeholder cannot hold a character literal"
            })
        } else if inside.contains('{') {
            Some("a placeholder cannot hold a brace")
        } else if inside.contains("//") {
            Some("a placeholder cannot hold a comment")
        } else {
            None
        };
        if let Some(why) = why {
            self.pos = close + 1;
            self.error(Diagnostic::error(
                "lex-placeholder-invalid",
                Span::new(open, self.pos),
                format!("{why}; bind the value to a name first, and embed the name"),
            ));
            self.push(TokenKind::Error, open);
            return true;
        }
        self.bump();
        self.push(TokenKind::InterpOpen, open);
        let saved = self.limit;
        self.limit = close;
        while let Some(c) = self.peek() {
            self.lex_code(c);
        }
        self.limit = saved;
        self.bump();
        self.push(TokenKind::InterpClose, close);
        true
    }

    /// E0007 for a placeholder that ends at `self.pos` without its `}`
    /// on the line where it opened.
    fn broken_placeholder(&mut self, open: usize) -> bool {
        self.error(Diagnostic::error(
            "lex-placeholder-not-closed",
            Span::new(open, self.pos),
            "placeholder is not closed on its line; a placeholder holds one expression on one \
             line",
        ));
        self.push(TokenKind::Error, open);
        true
    }

    /// The `}` that balances the `{` at `open`, with the braces in character
    /// literals passed over, searching at most `lines` lines and never past
    /// the limit. Otherwise `Err` with the end of the first line (before a
    /// CR that ends it).
    fn balancing(&self, open: usize, lines: usize) -> Result<usize, usize> {
        let mut depth = 0usize;
        let mut seen = 0usize;
        let mut first_end = None;
        let text = self.slice(open, self.limit);
        let mut quoted_to = 0;
        for (i, ch) in text.char_indices() {
            if i < quoted_to {
                continue;
            }
            match ch {
                '\'' => {
                    let len = text.get(i..).and_then(char_literal_len);
                    quoted_to = i + len.unwrap_or(1);
                }
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Ok(open + i);
                    }
                }
                '\n' => {
                    first_end.get_or_insert(open + i);
                    seen += 1;
                    if seen >= lines {
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = first_end.unwrap_or(open + text.len());
        Err(
            if end > open && self.src.as_bytes().get(end - 1) == Some(&b'\r') {
                end - 1
            } else {
                end
            },
        )
    }

    /// A CR right before the LF at `at`: reported, with a safe fix that
    /// drops it (L-11). `line_end` leaves it out of a block's lines.
    fn cr_before_lf(&mut self, at: usize) {
        let bytes = self.src.as_bytes();
        if bytes.get(at) == Some(&b'\r') && bytes.get(at + 1) == Some(&b'\n') {
            self.crs.push(Edit {
                span: Span::new(at, at + 1),
                replace: String::new(),
            });
        }
    }

    /// A `"""` block, with `self.pos` just past the opening delimiter.
    fn lex_block(&mut self, lit: &mut Lit) {
        let open_end = self.pos;
        let first_end = self.line_end(open_end);
        let Some(close) = self.find_block_close(open_end) else {
            self.error(Diagnostic::error(
                "lex-block-not-closed",
                Span::new(lit.start, open_end),
                "block string is not closed: the rest of the file is its content",
            ));
            let text = self.slice(open_end, self.limit).to_string();
            self.pos = self.limit;
            if self.pos > open_end {
                self.push_value(TokenKind::StrPart, open_end, Some(text));
            }
            return;
        };
        let mut misplaced = None;
        let tail = self.slice(open_end, first_end.min(close));
        if let Some(i) = tail.find(|c| c != ' ') {
            misplaced = Some(Diagnostic::error(
                "lex-opening-delimiter-misplaced",
                Span::new(open_end + i, first_end.min(close)),
                "a block's opening `\"\"\"` ends its line; its content starts on the next line",
            ));
        }
        if close < first_end {
            // `"""text"""` (or `""""""`) on one line.
            misplaced.get_or_insert(Diagnostic::error(
                "lex-block-not-multiline",
                Span::new(lit.start, close + 3),
                "a block spans lines; a string on one line is written `\"…\"`",
            ));
            self.pos = close;
            let text = self.slice(open_end, close).to_string();
            self.push_value(TokenKind::StrPart, open_end, Some(text));
            return self.close_block(lit, close, misplaced);
        }
        // The closing `"""` follows the last character of the content, so
        // the string visibly ends there (section 1; alone on its line it is
        // E0008). The content is stripped of the indentation its lines share.
        let line_start = self.slice(0, close).rfind('\n').map_or(close, |n| n + 1);
        let lead = self.slice(line_start, close);
        let alone = lead.trim_start_matches(' ').is_empty();
        let first_line = self.next_line(open_end);
        if alone {
            let mut d = Diagnostic::error(
                "lex-closing-delimiter-misplaced",
                Span::new(line_start, close + 3),
                "a block's closing `\"\"\"` follows the last character of its content, on the \
                 same line; a line break before it would read as part of the string",
            );
            // Join it onto the last content line, unless that line is blank
            // or is the opening line (an empty block is `""`), or the join
            // would change what closes the block: a line ending in `"` would
            // run into the delimiter, and one ending in a lone `\` would
            // escape it.
            let prev_end = self.line_end(line_start.saturating_sub(1).max(open_end));
            let prev_start = self.slice(0, prev_end).rfind('\n').map_or(0, |n| n + 1);
            let prev = self.slice(prev_start, prev_end);
            let prev_blank = prev.trim_matches(' ').is_empty();
            let slashes = prev.len() - prev.trim_end_matches('\\').len();
            let joinable = !prev.ends_with('"') && slashes.is_multiple_of(2);
            if line_start > first_line && !prev_blank && joinable {
                d = d.with_fix(
                    "join the closing `\"\"\"` onto the last line",
                    Applicability::Safe,
                    vec![Edit {
                        span: Span::new(prev_end, close),
                        replace: String::new(),
                    }],
                );
            }
            misplaced.get_or_insert(d);
        }
        // The indentation the content lines share; blank lines do not count.
        let mut indent = usize::MAX;
        let mut ls = first_line;
        while ls <= line_start && ls < close {
            let le = if ls == line_start {
                close
            } else {
                self.line_end(ls)
            };
            let line = self.slice(ls, le);
            let spaces = line.len() - line.trim_start_matches(' ').len();
            if spaces < line.len() {
                indent = indent.min(spaces);
            }
            ls = self.next_line(le);
        }
        let indent = if indent == usize::MAX { 0 } else { indent };

        let mut part = Part {
            start: open_end,
            buf: String::new(),
        };
        self.cr_before_lf(first_end);
        // The content ends at the closing delimiter, so nothing inside it,
        // a broken placeholder included, can read past it.
        let saved = self.limit;
        self.limit = close;
        let mut first = true;
        let mut ls = first_line;
        // Where lexing reached; a placeholder spread over lines can carry it
        // into the closing line.
        let mut reached = open_end;
        while ls < line_start {
            let le = self.line_end(ls);
            reached = self.content_line(lit, &mut part, ls, le, indent, &mut first);
            ls = self.next_line(reached);
        }
        if !alone && line_start >= first_line && reached < line_start {
            self.content_line(lit, &mut part, line_start, close, indent, &mut first);
        }
        self.limit = saved;
        self.pos = close;
        self.flush_part(&mut part);
        self.close_block(lit, close, misplaced);
    }

    /// One content line of a block, at `ls..le`, stripped of `indent`
    /// spaces. A line of only spaces is blank. Returns where the line
    /// ends, which is later than `le` when a broken placeholder ran on to
    /// a later line.
    fn content_line(
        &mut self,
        lit: &mut Lit,
        part: &mut Part,
        ls: usize,
        le: usize,
        indent: usize,
        first: &mut bool,
    ) -> usize {
        if !*first {
            part.buf.push('\n');
        }
        *first = false;
        let line = self.slice(ls, le);
        let spaces = line.len() - line.trim_start_matches(' ').len();
        if spaces == line.len() {
            self.cr_before_lf(le);
            return le;
        }
        self.pos = ls + spaces.min(indent);
        let mut le = le;
        loop {
            while self.pos < le {
                let Some(c) = self.peek() else { break };
                self.string_char(c, lit, part, true);
            }
            if self.pos <= le {
                self.cr_before_lf(le);
                return le;
            }
            le = self.line_end(self.pos);
        }
    }

    /// The closing `"""` at `close`: the E0016 for a misplaced delimiter,
    /// if any, then the `StrEnd`, then E0006.
    fn close_block(&mut self, lit: &Lit, close: usize, misplaced: Option<Diagnostic>) {
        let clean = misplaced.is_none();
        if let Some(d) = misplaced {
            self.error(d);
        }
        self.pos = close;
        self.bump_n(3);
        self.push(TokenKind::StrEnd, close);
        if clean {
            self.no_placeholder(lit);
        }
    }

    /// The start of the line after the one holding `at`, or the limit.
    fn next_line(&self, at: usize) -> usize {
        self.src
            .get(at..self.limit)
            .and_then(|s| s.find('\n'))
            .map_or(self.limit, |n| at + n + 1)
    }

    /// The first `"""` from `from` that is not escaped.
    fn find_block_close(&self, from: usize) -> Option<usize> {
        let text = self.src.get(from..self.limit)?;
        let mut chars = text.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '\\' => {
                    chars.next();
                }
                '"' if text.get(i..).is_some_and(|t| t.starts_with("\"\"\"")) => {
                    return Some(from + i);
                }
                _ => {}
            }
        }
        None
    }

    /// At a `\`. Returns the escaped character, or reports E0004. `Raw`
    /// escapes are taken as written, unreported.
    fn lex_escape(&mut self, within: EscapeIn) -> Option<char> {
        let start = self.pos;
        self.bump();
        let in_char = within == EscapeIn::Char;
        if within == EscapeIn::Raw {
            if self.peek().is_some_and(|c| c != '\n' && c != '\r') {
                self.bump();
            }
            return None;
        }
        let simple = match self.peek() {
            Some('n') => Some('\n'),
            Some('t') => Some('\t'),
            Some('r') => Some('\r'),
            Some('\\') => Some('\\'),
            Some('\'') if in_char => Some('\''),
            Some(c @ ('"' | '{' | '}')) if !in_char => Some(c),
            _ => None,
        };
        if let Some(ch) = simple {
            self.bump();
            return Some(ch);
        }
        if self.peek() == Some('u') {
            return self.lex_unicode_escape(start, in_char);
        }
        if self.peek() == Some('(') && !in_char {
            self.bump();
            self.error(Diagnostic::error(
                "foreign-interpolation-syntax",
                Span::new(start, self.pos),
                "`\\(…)` is not interpolation; embed values with an `f` literal, as in \
                 `f\"total: {n}\"`",
            ));
            return None;
        }
        // Unknown escape: consume the next character unless it ends the line.
        if let Some(c) = self.peek()
            && c != '\n'
            && c != '\r'
        {
            self.bump();
        }
        let shown = self.slice(start, self.pos);
        let span = Span::new(start, self.pos);
        let plain = shown.get(1..).unwrap_or_default();
        let d = if !in_char {
            let message = format!(
                "unknown escape `{shown}`; escapes are \\n \\t \\r \\\\ \\\" \\{{ \\}} \\u{{HEX}}"
            );
            Diagnostic::error("lex-escape-invalid", span, message)
        } else if matches!(plain, "\"" | "{" | "}") {
            let message = format!("in a character literal `{plain}` is written as itself");
            Diagnostic::error("lex-escape-invalid", span, message).with_replacement(
                format!("write `{plain}`"),
                Applicability::Safe,
                plain,
            )
        } else {
            let message = format!(
                "unknown escape `{shown}`; the escapes of a character literal are \\n \\t \\r \\\\ \\' \
                 \\u{{HEX}}"
            );
            Diagnostic::error("lex-escape-invalid", span, message)
        };
        self.error(d);
        None
    }

    /// At the `u` of `\u`. A malformed escape is consumed through its `}`
    /// so that brace is not reported a second time.
    fn lex_unicode_escape(&mut self, start: usize, in_char: bool) -> Option<char> {
        self.bump();
        if self.peek() != Some('{') {
            self.error(Diagnostic::error(
                "lex-escape-invalid",
                Span::new(start, self.pos),
                "a Unicode escape is `\\u{HEX}` with one to six hex digits",
            ));
            return None;
        }
        self.bump();
        let hex_start = self.pos;
        self.eat_while(|c| c.is_ascii_hexdigit());
        let hex = self.slice(hex_start, self.pos);
        let well_formed = self.peek() == Some('}') && (1..=6).contains(&hex.len());
        self.eat_while(|c| !matches!(c, '}' | '{' | '"' | '\n' | '\r') && !(in_char && c == '\''));
        if self.peek() == Some('}') {
            self.bump();
        }
        if well_formed {
            let ch = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
            if ch.is_none() {
                self.error(Diagnostic::error(
                    "lex-escape-invalid",
                    Span::new(start, self.pos),
                    format!("`\\u{{{hex}}}` is not a Unicode scalar value"),
                ));
            }
            return ch;
        }
        self.error(Diagnostic::error(
            "lex-escape-invalid",
            Span::new(start, self.pos),
            "a Unicode escape is `\\u{HEX}` with one to six hex digits",
        ));
        None
    }
}

/// Collapses doubled `_` and drops leading or trailing `_` in a digit group.
fn normalize_group(s: &str) -> String {
    s.split('_')
        .filter(|g| !g.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

fn strip_leading_zeros(s: &str) -> String {
    let trimmed = s.trim_start_matches(['0', '_']);
    if !trimmed.is_empty() {
        trimmed.to_string()
    } else if s.is_empty() {
        String::new()
    } else {
        "0".into()
    }
}

fn to_snake(s: &str) -> String {
    let mut out = String::new();
    let mut prev_lower_or_digit = false;
    for c in s.chars() {
        if c.is_ascii_uppercase() {
            if prev_lower_or_digit {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower_or_digit = false;
        } else {
            out.push(c);
            prev_lower_or_digit = c.is_ascii_lowercase() || c.is_ascii_digit();
        }
    }
    out
}

fn to_upper_camel(s: &str) -> String {
    let mut out = String::new();
    let mut upper_next = true;
    for c in s.chars() {
        if c == '_' {
            upper_next = true;
        } else if upper_next {
            out.push(c.to_ascii_uppercase());
            upper_next = false;
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(src).tokens.iter().map(|t| t.kind).collect()
    }

    fn codes(src: &str) -> Vec<&'static str> {
        lex(src).diagnostics.iter().map(|d| d.code).collect()
    }

    fn parts(src: &str) -> Vec<String> {
        lex(src)
            .tokens
            .iter()
            .filter(|t| t.kind == TokenKind::StrPart)
            .filter_map(|t| t.value.clone())
            .collect()
    }

    #[test]
    fn contextual_words_are_names() {
        for w in crate::token::CONTEXTUAL.into_iter().chain(["f"]) {
            assert_eq!(kinds(w)[0], TokenKind::Lower, "{w}");
        }
    }

    #[test]
    fn numbers_then_methods() {
        let k = kinds("5.abs()");
        assert_eq!(k[0], TokenKind::Int);
        assert_eq!(k[1], TokenKind::Punct(Punct::Dot));
        assert_eq!(k[2], TokenKind::Lower);
    }

    #[test]
    fn ranges_do_not_become_floats() {
        let k = kinds("1..10 0..=9 2..<5");
        assert_eq!(k[0], TokenKind::Int);
        assert_eq!(k[1], TokenKind::Punct(Punct::DotDot));
        assert_eq!(k[4], TokenKind::Punct(Punct::DotDotEq));
        assert_eq!(k[7], TokenKind::Punct(Punct::DotDotLt));
    }

    #[test]
    fn number_errors() {
        assert_eq!(codes("007"), ["lex-number-not-canonical"]);
        assert_eq!(codes("1__000"), ["lex-number-not-canonical"]);
        assert_eq!(codes("1e9"), ["lex-number-invalid"]);
        assert_eq!(codes("1e-3"), ["lex-number-invalid"]);
        assert_eq!(codes("0b12"), ["lex-number-invalid"]);
        assert_eq!(codes("0o17"), ["lex-number-suffix-invalid"]);
        assert_eq!(codes("5m"), ["lex-number-suffix-invalid"]);
        assert_eq!(codes("05min"), ["lex-number-suffix-invalid"]);
        assert_eq!(codes("5kg"), ["lex-number-suffix-invalid"]);
        assert_eq!(codes("1e9ms"), ["lex-number-suffix-invalid"]);
        assert_eq!(codes("0x10ms"), ["lex-number-suffix-invalid"]);
        assert_eq!(codes("0x"), ["lex-number-invalid"]);
        assert!(codes("0 0xFF 0b1010 1_000 3.14 1.0e9 1.5e-3 2.0E+10").is_empty());
    }

    #[test]
    fn unit_suffix_fix_calls_std_time() {
        let fix = |src| lex(src).diagnostics[0].fixes[0].edits[0].replace.clone();
        assert_eq!(fix("800ms"), "time.ms(800)");
        assert_eq!(fix("2s"), "time.seconds(2)");
        assert_eq!(fix("5m"), "time.minutes(5)");
        assert_eq!(fix("1_000h"), "time.hours(1000)");
        assert!(lex("1.5s").diagnostics[0].fixes.is_empty());
        assert!(lex("5kg").diagnostics[0].fixes.is_empty());
    }

    #[test]
    fn leading_zero_fix_is_review() {
        for src in ["0755", "0_755", "0_7", "0_0"] {
            let d = &lex(src).diagnostics[0];
            assert_eq!(d.fixes[0].applicability, Applicability::Review, "{src}");
        }
    }

    #[test]
    fn oversized_source_is_refused() {
        // A real 4 GiB source is too big for a test; check the refusal itself.
        let d = too_large(MAX_SOURCE_LEN + 1);
        assert_eq!(d.code, "lex-source-oversized");
        assert!(lex("x").diagnostics.is_empty());
    }

    #[test]
    fn identifier_shapes() {
        assert_eq!(codes("fooBar"), ["lex-identifier-invalid"]);
        assert_eq!(codes("Foo_Bar"), ["lex-identifier-invalid"]);
        assert!(codes("foo_bar FooBar _x HTTPServer Self self").is_empty());
        assert_eq!(
            lex("userId").diagnostics[0].fixes[0].edits[0].replace,
            "user_id"
        );
        assert!(lex("Self_").diagnostics[0].fixes.is_empty());
    }

    #[test]
    fn string_forms() {
        use StrForm::*;
        assert_eq!(kinds(r#""a""#)[0], TokenKind::StrStart(Plain));
        assert_eq!(kinds(r#"f"{a}""#)[0], TokenKind::StrStart(F));
        assert_eq!(kinds("\"\"\"\n  a\"\"\"")[0], TokenKind::StrStart(Block));
        assert_eq!(
            kinds("f\"\"\"\n  {a}\"\"\"")[0],
            TokenKind::StrStart(FBlock)
        );
        // Braces are ordinary in a plain literal.
        assert!(codes(r#""[0-9]{3} { } }""#).is_empty());
        assert_eq!(parts(r#""a{b}""#), ["a{b}"]);
    }

    #[test]
    fn placeholders() {
        use TokenKind::*;
        assert_eq!(
            kinds(r#"f"a {g(x)} c""#),
            [
                StrStart(StrForm::F),
                StrPart,
                InterpOpen,
                Lower,
                Punct(crate::token::Punct::LParen),
                Lower,
                Punct(crate::token::Punct::RParen),
                InterpClose,
                StrPart,
                StrEnd,
                Eof
            ]
        );
        assert!(codes(r#"f"\{ {x} \}""#).is_empty());
        assert_eq!(parts(r#"f"\{ {x} \}""#), ["{ ", " }"]);
    }

    #[test]
    fn string_errors() {
        assert_eq!(codes("\"abc\nx"), ["lex-string-not-closed"]);
        assert_eq!(codes("\"abc"), ["lex-string-not-closed"]);
        assert_eq!(codes("f\"a {x\n"), ["lex-string-not-closed"]);
        assert!(lex("f\"a {x\n").diagnostics[0].fixes.is_empty());
        // Appending `"` after a lone `\` would only escape it.
        let d = lex("f\"{a}\\\nx").diagnostics;
        assert!(
            d.iter()
                .all(|d| d.code != "lex-string-not-closed" || d.fixes.is_empty())
        );
        assert_eq!(codes(r#""\q""#), ["lex-escape-invalid"]);
        assert_eq!(codes(r#"f"}{x}""#), ["lex-brace-not-escaped"]);
        assert_eq!(codes(r#""\u{zz}""#), ["lex-escape-invalid"]);
        assert_eq!(codes(r#"f"plain""#), ["lex-placeholder-missing"]);
        assert_eq!(
            codes(r#"f"a\q""#),
            ["lex-escape-invalid", "lex-placeholder-missing"]
        );
        assert_eq!(codes(r#"f"{m.get("k")}""#), ["lex-placeholder-invalid"]);
        assert_eq!(
            codes(r#"f"{if a { b } else { c }}""#),
            ["lex-placeholder-invalid"]
        );
        assert_eq!(codes(r#"f"{}""#), ["lex-placeholder-invalid"]);
        assert_eq!(codes(r#"f"{a // b}""#), ["lex-placeholder-invalid"]);
        let l = lex(r#""\u{1F600}\{\}""#);
        assert!(l.diagnostics.is_empty());
        assert_eq!(l.tokens[1].value.as_deref(), Some("😀{}"));
    }

    #[test]
    fn blocks_strip_their_shared_indentation() {
        // F-24: the closing `"""` follows the last character of the content.
        let src = "\"\"\"\n    usage\n      --json\n\n    say \"hi\" \\\"\"\"\"\"\"";
        assert!(codes(src).is_empty(), "{:?}", lex(src).diagnostics);
        assert_eq!(parts(src), ["usage\n  --json\n\nsay \"hi\" \""]);
        assert_eq!(parts("\"\"\"\n  a\n    b  \"\"\".lines()"), ["a\n  b  "]);
        assert!(!kinds("\"\"\"\n  a\n  b\"\"\"").contains(&TokenKind::Newline));
    }

    #[test]
    fn block_errors() {
        // A closing `"""` alone on its line: E0008, with a safe fix that
        // joins it onto the last content line.
        let d = &lex("\"\"\"\n  a\n  \"\"\"").diagnostics;
        assert_eq!(d[0].code, "lex-closing-delimiter-misplaced");
        assert_eq!(d[0].fixes[0].applicability, Applicability::Safe);
        assert!(lex("\"\"\"\n  \"\"\"").diagnostics[0].fixes.is_empty());
        // Where a fix is offered, applying it leaves a clean block; where
        // joining would change what closes the block, none is offered.
        for src in ["\"\"\"\n  a\n  \"\"\"", "\"\"\"\n  a\\\\\n  \"\"\""] {
            let d = &lex(src).diagnostics[0];
            let fixed = crate::diag::apply_edits(src, &d.fixes[0].edits);
            assert!(codes(&fixed).is_empty(), "{fixed:?}");
        }
        for src in ["\"\"\"\n  say \"hi\"\n  \"\"\"", "\"\"\"\n  a\\\n  \"\"\""] {
            let d = lex(src).diagnostics;
            assert!(
                d.iter()
                    .all(|d| d.code != "lex-closing-delimiter-misplaced" || d.fixes.is_empty()),
                "{src:?}"
            );
        }
        assert_eq!(
            codes("\"\"\"x\n  a\"\"\""),
            ["lex-opening-delimiter-misplaced"]
        );
        assert_eq!(codes("\"\"\"\n  a\n"), ["lex-block-not-closed"]);
        assert_eq!(codes("\"\"\"\"\"\""), ["lex-block-not-multiline"]);
        assert_eq!(
            codes("f\"\"\"\n  {a\n  }\n  b\"\"\""),
            ["lex-placeholder-not-closed"]
        );
        assert_eq!(codes("f\"\"\"\n  a\"\"\""), ["lex-placeholder-missing"]);
    }

    /// Tokens are in order and never overlap, so every byte has one token.
    fn assert_monotone(src: &str) {
        let mut at = 0;
        for t in lex(src).tokens {
            assert!(
                t.span.start as usize >= at,
                "{src:?}: overlap at {:?}",
                t.span
            );
            at = t.span.end as usize;
        }
    }

    #[test]
    fn block_content_stops_at_its_delimiter() {
        let src = "let s = f\"\"\"\n  a {x\"\"\"} more\n";
        assert_monotone(src);
        assert_eq!(codes(src), ["lex-placeholder-not-closed"]);
    }

    #[test]
    fn crlf_inside_a_block_is_reported() {
        let src = "let s = \"\"\"\r\n    a\r\n    b\"\"\"\n";
        let d = &lex(src).diagnostics;
        assert_eq!(codes(src), ["lex-whitespace-forbidden"]);
        assert_eq!(d[0].fixes[0].edits.len(), 2);
    }

    #[test]
    fn unbalanced_placeholders_lex_in_linear_time() {
        // Each lone `{` searches a bounded number of lines, so this takes
        // milliseconds; a search to the block's end would take seconds.
        let src = format!("f\"\"\"\n{}  x\"\"\"\n", "  {\n".repeat(20_000));
        assert_monotone(&src);
        assert_eq!(codes(&src), ["lex-placeholder-not-closed"; 20_000]);
        let line = format!("f\"{}\"", "{a}x".repeat(50_000));
        assert!(codes(&line).is_empty());
    }

    #[test]
    fn prefixes() {
        assert_eq!(codes(r#"r"\d+""#), ["lex-literal-prefix-invalid"]);
        assert_eq!(
            codes(r#"b"x" F"y""#),
            ["lex-literal-prefix-invalid", "lex-literal-prefix-invalid"]
        );
        assert!(codes("let f = f(x)").is_empty());
        // Reserved words glued to a quote are keywords, not prefixes.
        assert!(codes(r#"if"a" == b in"c" fn"d""#).is_empty());
    }

    #[test]
    fn foreign_idioms() {
        assert_eq!(codes("x += 1"), ["foreign-compound-assignment"]);
        assert_eq!(codes("x++"), ["foreign-compound-assignment"]);
        assert_eq!(codes("x--\n"), ["foreign-compound-assignment"]);
        assert!(codes("a - -b").is_empty());
        assert!(codes("a -- b").is_empty());
        assert_eq!(codes("&x"), ["foreign-reference-pointer"]);
        assert_eq!(codes("/* a\nb */"), ["foreign-block-comment"]);
        assert_eq!(codes("`a ${b}`"), ["foreign-interpolation-syntax"]);
        assert_eq!(codes("x = a`b\nc`"), ["foreign-interpolation-syntax"]);
        assert_eq!(codes(r#""a \(b)""#), ["foreign-interpolation-syntax"]);
        assert_eq!(codes(r#"f"a ${b}""#), ["foreign-interpolation-syntax"]);
        assert!(codes(r#""${HOME}""#).is_empty());
    }

    #[test]
    fn unexpected_runs_report_once() {
        assert_eq!(codes("~~~~ x"), ["lex-character-invalid"]);
        assert_eq!(codes("x = 'ab'"), ["lex-single-quote-forbidden"]);
    }

    #[test]
    fn a_quoted_text_is_one_error_token() {
        // The braces inside it open and close nothing.
        assert_eq!(kinds(r#"'{"a": 1}'"#), [TokenKind::Error, TokenKind::Eof]);
        assert_eq!(kinds("b'{'"), [TokenKind::Error, TokenKind::Eof]);
        assert_eq!(
            kinds("'a, 'b'"),
            [
                TokenKind::Error,
                TokenKind::Punct(Punct::Comma),
                TokenKind::Char,
                TokenKind::Eof
            ]
        );
        assert_eq!(codes("'"), ["lex-char-not-closed"]);
        assert_eq!(codes("'\\"), ["lex-char-not-closed"]);
        assert_eq!(codes("'\\u{41"), ["lex-char-not-closed"]);
        assert_eq!(
            codes("'\r\n"),
            ["lex-char-not-closed", "lex-whitespace-forbidden"]
        );
    }

    #[test]
    fn a_quoted_text_ends_at_the_next_quote_that_can_close_it() {
        // The first token's text, and whether it is one error or a literal.
        let first = |src: &str| {
            let lexed = lex(src);
            let span = lexed.tokens[0].span;
            (
                src.get(span.range()).unwrap_or_default().to_string(),
                lexed.diagnostics.first().map(|d| d.code.to_string()),
            )
        };
        let text = |s: &str| {
            (
                s.to_string(),
                Some("lex-single-quote-forbidden".to_string()),
            )
        };
        let open = |s: &str| (s.to_string(), Some("lex-char-not-closed".to_string()));
        assert_eq!(first("', ')"), text("', '"));
        assert_eq!(first("'a // b'"), text("'a // b'"));
        assert_eq!(first(r"'don\'t'"), text(r"'don\'t'"));
        assert_eq!(first(r"'a\\' + b"), text(r"'a\\'"));
        // A letter, a digit or `_` after it: the quote closes nothing.
        assert_eq!(first("'a, 'b'"), open("'a"));
        assert_eq!(first("'a, '_'"), open("'a"));
        assert_eq!(first("''abc"), open("''abc"));
        // An odd number of `"`: the quote is inside a string.
        assert_eq!(first(r#"'a, "x'""#), open("'a"));
        assert_eq!(first(r#"'a "x" y'"#), text(r#"'a "x" y'"#));
        assert_eq!(first(r"'\'"), open(r"'\'"));
        assert_eq!(first("'\\"), open("'\\"));
    }

    #[test]
    fn a_quoted_text_is_fixed_to_the_string_it_holds() {
        let fixed = |src: &str| {
            let d = &lex(src).diagnostics[0];
            assert_eq!(d.code, "lex-single-quote-forbidden");
            let fix = d.fixes.first()?;
            assert_eq!(fix.applicability, Applicability::Safe);
            let new = fix.edits[0].replace.clone();
            assert!(codes(&new).is_empty(), "{new}");
            Some(new)
        };
        let some = |s: &str| Some(s.to_string());
        assert_eq!(fixed(r#"'say "hi"'"#), some(r#""say \"hi\"""#));
        assert_eq!(fixed(r#"'say \"hi\"'"#), some(r#""say \"hi\"""#));
        assert_eq!(fixed(r"'don\'t'"), some(r#""don't""#));
        assert_eq!(fixed(r"'\\n\n\u{E9}'"), some(r#""\\n\n\u{E9}""#));
        assert_eq!(fixed("'a\tb\rc'"), some(r#""a\tb\rc""#));
        assert_eq!(fixed("''"), some("\"\""));
        // Which quotes pair up after an unclosed one, up to the end of its
        // line, is a guess.
        let applicability = |src: &str| -> Vec<_> {
            let found = lex(src).diagnostics;
            let fixes = found.iter().flat_map(|d| &d.fixes);
            fixes.map(|f| f.applicability).collect()
        };
        let (safe, review) = (Applicability::Safe, Applicability::Review);
        assert_eq!(applicability("'it's here' + 'ab'"), [review, review]);
        assert_eq!(applicability("'ab' + 'it's here'"), [safe, review]);
        assert_eq!(applicability("'it's\n'ab'"), [safe]);
        assert_eq!(applicability("[b'a, 'b c']\n'ab'"), [review, safe]);
        // What an escape of another language stands for is a guess.
        for src in [
            r"'\d+'",
            r"'\x41b'",
            r"'\u{D800}b'",
            r"'\u{+41}b'",
            r"'\u{}b'",
        ] {
            assert_eq!(fixed(src), None, "{src}");
        }
        // After an `f` the braces are placeholders, and stay.
        let src = "f'total: {n}'";
        let edit = &lex(src).diagnostics[0].fixes[0].edits[0];
        assert_eq!((edit.span.start, &*edit.replace), (1, r#""total: {n}""#));
    }

    #[test]
    fn an_escape_of_any_form_is_one_character() {
        for src in [
            r"'\q'",
            r"'\x41'",
            r"'\033'",
            r"'\u00e9'",
            r"'\U0001F600'",
            r"'\u{41'",
            r"'\u{x y}'",
            r"'\u{110000}'",
        ] {
            assert_eq!(codes(src), ["lex-escape-invalid"], "{src}");
            assert_eq!(kinds(src), [TokenKind::Error, TokenKind::Eof], "{src}");
        }
    }

    #[test]
    fn a_line_of_quotes_lexes_in_linear_time() {
        let n = 200_000;
        assert!(codes(&"'a' ".repeat(n)).is_empty());
        assert_eq!(codes(&"'a;".repeat(n)).len(), n);
        assert_eq!(codes(&"'it' ".repeat(n)).len(), n);
        assert_eq!(codes(&format!("f\"{}\"", "{'}'}".repeat(n))).len(), n);
        // Every quote but the first is escaped, and each opens one again:
        // with no end, with one that a letter follows, and with an odd `"`.
        for tail in ["", "'x", "\"'"] {
            let src = format!("'{}{tail}", r"\'".repeat(n));
            assert!(codes(&src).len() >= n / 2);
        }
        assert_eq!(codes(&"b'a;".repeat(n)).len(), n);
    }

    #[test]
    fn tabs_and_carriage_returns() {
        assert_eq!(codes("\tx"), ["lex-whitespace-forbidden"]);
        assert_eq!(codes("x\r\ny\r\n"), ["lex-whitespace-forbidden"]);
        assert_eq!(codes("// a\tb"), ["lex-whitespace-forbidden"]);
        assert!(!kinds("a\rb").contains(&TokenKind::Newline));
        // Between quotes a raw one is the character, spelled as its escape.
        let quoted = lex("'\r'");
        assert_eq!(quoted.tokens[0].kind, TokenKind::Char);
        assert_eq!(quoted.tokens[0].value.as_deref(), Some("\r"));
        assert_eq!(quoted.diagnostics.len(), 1);
        assert_eq!(quoted.diagnostics[0].code, "lex-whitespace-forbidden");
        assert_eq!(quoted.diagnostics[0].fixes[0].edits[0].replace, "\\r");
        let d = &lex("// x\rlet y = 1").diagnostics[0];
        assert_eq!(d.fixes[0].applicability, Applicability::Review);
        assert_eq!(codes(r#"f"\u{12 {x} y""#), ["lex-escape-invalid"]);
        assert!(kinds(r#"f"\u{12 {x} y""#).contains(&TokenKind::InterpOpen));
    }
}
