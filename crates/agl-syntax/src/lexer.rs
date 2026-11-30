//! The lexer (spec section 1).
//!
//! The lexer never fails. Every byte of input lies inside some token except
//! spaces, tabs and carriage returns (the last two are reported), and lexing
//! always ends with `Eof`. Every LF is emitted as a token; which ones end a
//! statement depends on brackets the lexer cannot classify, so the parser
//! decides.

use crate::diag::{Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::token::{DurationUnit, Keyword, Punct, Token, TokenKind};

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
        tokens: Vec::new(),
        diags: Vec::new(),
        modes: Vec::new(),
        tabs: Vec::new(),
        crs: Vec::new(),
        lone_crs: Vec::new(),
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
        "E0009",
        Span::new(0, 0),
        format!("source is {len} bytes; the limit is {MAX_SOURCE_LEN}"),
    )
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    /// Inside a text literal whose `"` is at `open`.
    Text { open: usize },
    /// Inside an interpolation whose `{` is at `open`, `depth` braces deep.
    Interp { open: usize, depth: u32 },
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    tokens: Vec<Token>,
    diags: Vec<Diagnostic>,
    modes: Vec<Mode>,
    /// E0001 sites. Each cause is reported once, with one fix holding every
    /// edit, so a CRLF file yields one diagnostic rather than one per line.
    tabs: Vec<Edit>,
    crs: Vec<Edit>,
    /// Lone CRs outside text. Reading one as a line ending is a guess, so
    /// they get their own diagnostic with a `review` fix.
    lone_crs: Vec<Edit>,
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

const PUNCT_CHARS: &str = "+-*/%=!<>&|.?,:;()[]{}";

/// Whether `c` can begin a token, or is whitespace the lexer handles.
fn starts_token(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '"' | '\'' | '\u{FEFF}')
        || c.is_ascii_digit()
        || is_ident_start(c)
        || PUNCT_CHARS.contains(c)
}

impl<'a> Lexer<'a> {
    fn slice(&self, start: usize, end: usize) -> &'a str {
        self.src.get(start..end).unwrap_or_default()
    }

    fn rest(&self) -> &'a str {
        self.src.get(self.pos..).unwrap_or_default()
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

    fn run(&mut self) {
        loop {
            if let Some(Mode::Text { .. }) = self.modes.last() {
                self.lex_text_run();
                continue;
            }
            let Some(c) = self.peek() else { break };
            self.lex_code(c);
        }
        if !self.modes.is_empty() {
            self.unterminated();
        }
        self.push(TokenKind::Eof, self.pos);
        let tabs = std::mem::take(&mut self.tabs);
        self.report_format(
            "tab",
            "replace tabs (two spaces in code and comments, `\\t` in text)",
            Applicability::Safe,
            tabs,
        );
        let crs = std::mem::take(&mut self.crs);
        self.report_format(
            "carriage return",
            "remove carriage returns before LF (in text, write `\\r`)",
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
        let d = Diagnostic::error("E0001", first.span, message);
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

    /// The line ends at `self.pos` with text literals or interpolations
    /// still open. None can span lines, so all of them end here: one
    /// diagnostic, with a fix that closes each from the innermost out.
    fn unterminated(&mut self) {
        let mut closing = String::new();
        for m in self.modes.iter().rev() {
            match m {
                Mode::Interp { depth, .. } => {
                    for _ in 0..=*depth {
                        closing.push('}');
                    }
                }
                Mode::Text { .. } => closing.push('"'),
            }
        }
        let (open, message) = match self.modes.last() {
            Some(Mode::Interp { open, .. }) => (
                *open,
                "interpolation is not closed before the end of the line",
            ),
            Some(Mode::Text { open }) => (
                *open,
                "text literal is not closed before the end of the line",
            ),
            None => return,
        };
        let d = Diagnostic::error("E0003", Span::new(open, self.pos), message).with_fix(
            format!("close it at the end of the line with `{closing}`"),
            Applicability::Review,
            vec![Edit {
                span: Span::new(self.pos, self.pos),
                replace: closing,
            }],
        );
        self.error(d);
        self.modes.clear();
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
                self.newline(start);
            }
            '\u{FEFF}' => {
                self.bump();
                let d = Diagnostic::error(
                    "E0007",
                    Span::new(start, self.pos),
                    "byte order mark; source is UTF-8 without one",
                )
                .with_replacement("remove it", Applicability::Safe, "");
                self.error(d);
                self.push(TokenKind::Error, start);
            }
            '/' if self.peek_nth(1) == Some('/') => self.lex_comment(),
            '/' if self.peek_nth(1) == Some('*') => self.lex_block_comment(),
            '"' => {
                self.bump();
                self.push(TokenKind::TextStart, start);
                self.modes.push(Mode::Text { open: start });
            }
            '\'' => self.lex_single_quoted(),
            '0'..='9' => self.lex_number(),
            c if is_ident_start(c) => self.lex_ident(),
            '{' => {
                self.bump();
                if let Some(Mode::Interp { depth, .. }) = self.modes.last_mut() {
                    *depth += 1;
                }
                self.push(TokenKind::Punct(Punct::LBrace), start);
            }
            '}' => {
                self.bump();
                match self.modes.last_mut() {
                    Some(Mode::Interp { depth: 0, .. }) => {
                        self.modes.pop();
                        self.push(TokenKind::InterpClose, start);
                    }
                    Some(Mode::Interp { depth, .. }) => {
                        *depth -= 1;
                        self.push(TokenKind::Punct(Punct::RBrace), start);
                    }
                    _ => self.push(TokenKind::Punct(Punct::RBrace), start),
                }
            }
            c if PUNCT_CHARS.contains(c) => self.lex_punct(c),
            _ => self.lex_unexpected(),
        }
    }

    fn newline(&mut self, start: usize) {
        if !self.modes.is_empty() {
            // A newline inside an interpolation ends the enclosing literal.
            let end = self.pos;
            self.pos = start;
            self.unterminated();
            self.pos = end;
        }
        self.push(TokenKind::Newline, start);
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
            None => self.pos = self.src.len(),
        }
        self.error(Diagnostic::error(
            "E0042",
            Span::new(start, self.pos),
            "there are no block comments; start each line with `//`",
        ));
        self.push(TokenKind::Error, start);
    }

    /// `'...'` on one line is one E0007 with a fix to a text literal. A lone
    /// `'` is part of an unexpected-character run.
    fn lex_single_quoted(&mut self) {
        let start = self.pos;
        let line = self.rest().split('\n').next().unwrap_or_default();
        let Some(close) = line.get(1..).and_then(|l| l.find('\'')) else {
            return self.lex_unexpected();
        };
        let inner = line.get(1..close + 1).unwrap_or_default();
        self.pos += close + 2;
        let mut fixed = String::from("\"");
        for ch in inner.chars() {
            match ch {
                '"' | '{' | '}' => {
                    fixed.push('\\');
                    fixed.push(ch);
                }
                _ => fixed.push(ch),
            }
        }
        fixed.push('"');
        let mut d = Diagnostic::error(
            "E0007",
            Span::new(start, self.pos),
            "single quotes do not delimit text; text literals use `\"`",
        );
        // With a `\` inside, where the quoted text ends is itself a guess.
        if !inner.contains('\\') {
            d = d.with_replacement(format!("write `{fixed}`"), Applicability::Review, fixed);
        }
        self.error(d);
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
            "E0007",
            Span::new(start, self.pos),
            format!("{what} `{shown}`"),
        ));
        self.push(TokenKind::Error, start);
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
            return self.error(Diagnostic::error("E0002", span, msg));
        }
        let (fixed, msg) = if upper {
            let msg = format!("type-level name `{text}` must be `[A-Z][A-Za-z0-9]*`");
            (to_upper_camel(text), msg)
        } else {
            let msg = format!("value-level name `{text}` must be `[a-z_][a-z0-9_]*`");
            (to_snake(text), msg)
        };
        let mut d = Diagnostic::error("E0002", span, msg);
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
                    "E0037",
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
            ('.', Some('.')) => (2, DotDot),
            ('.', _) => (1, Dot),
            ('?', _) => (1, Question),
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
            "E0022",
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

        // `canonical` keeps the exponent as written: its letter case and a
        // `+` are layout, which the formatter owns. `value` is normalized.
        let mut canonical = strip_leading_zeros(&normalize_group(int_part));
        if let Some(f) = frac_part {
            canonical.push('.');
            canonical.push_str(&normalize_group(f));
        }
        let mut value = canonical.clone();
        let mut is_float = frac_part.is_some();
        if let Some((letter, sign, digits)) = exp {
            let digits = normalize_group(digits);
            if !is_float && self.has_suffix() {
                // `1e9ms`: the suffix is the error to report; see below.
                is_float = true;
            } else if !is_float {
                // `1e9`: a Float needs digits on both sides of the dot.
                let fixed = format!("{canonical}.0{letter}{sign}{digits}");
                let d = Diagnostic::error(
                    "E0005",
                    Span::new(start, core_end),
                    "a Float literal needs digits on both sides of the dot",
                )
                .with_replacement(
                    format!("write `{fixed}`"),
                    Applicability::Safe,
                    fixed.clone(),
                );
                self.error(d);
                canonical = fixed;
                value.push_str(".0");
                is_float = true;
            } else {
                canonical.push_str(letter);
                canonical.push_str(sign);
                canonical.push_str(&digits);
            }
            value.push('e');
            if sign == "-" {
                value.push('-');
            }
            value.push_str(&digits);
        }
        let value = value.replace('_', "");
        let reported_dot = exp.is_some() && frac_part.is_none() && !self.has_suffix();

        if !self.has_suffix() {
            if !reported_dot {
                self.check_canonical(start, &canonical);
            }
            let kind = if is_float {
                TokenKind::Float
            } else {
                TokenKind::Int
            };
            return self.push_value(kind, start, Some(value));
        }

        let suffix_start = self.pos;
        self.eat_while(is_ident_continue);
        let suffix = self.slice(suffix_start, self.pos);
        if is_float {
            self.pos = suffix_start;
            return self.bad_suffix(start, "Float literals take no suffix");
        }
        if let Some(unit) = DurationUnit::from_suffix(suffix) {
            self.check_canonical_at(start, core_end, &canonical);
            return self.push_value(TokenKind::Duration(unit), start, Some(value));
        }
        if suffix == "m" {
            self.check_canonical_at(start, core_end, &canonical);
            let d = Diagnostic::error(
                "E0006",
                Span::new(suffix_start, self.pos),
                "`m` is not a duration unit; minutes are `min`",
            )
            .with_replacement("write `min`", Applicability::Review, "min");
            self.error(d);
            return self.push_value(TokenKind::Duration(DurationUnit::Min), start, Some(value));
        }
        if int_part == "0" && suffix.starts_with(['X', 'B', 'o', 'O']) {
            let written = self.slice(start, self.pos);
            let mut d = Diagnostic::error(
                "E0005",
                Span::new(start, self.pos),
                format!(
                    "`{written}`: the radix prefixes are `0x` and `0b`; there are no octal \
                     literals"
                ),
            );
            if let Some(rest) = suffix.strip_prefix(['X', 'B']) {
                let fixed = format!(
                    "0{}{rest}",
                    suffix.get(..1).unwrap_or_default().to_lowercase()
                );
                d = d.with_replacement(format!("write `{fixed}`"), Applicability::Review, fixed);
            }
            self.error(d);
            return self.push(TokenKind::Error, start);
        }
        self.pos = suffix_start;
        self.bad_suffix(
            start,
            "duration units are `ns`, `us`, `ms`, `s`, `min` and `h`",
        )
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
                "E0005",
                Span::new(start, self.pos),
                format!("`{written}` is not a {name} literal: its digits are 0 and 1"),
            ));
            return self.push(TokenKind::Error, start);
        }
        if self.has_suffix() {
            return self.bad_suffix(
                start,
                "only decimal Int literals take a duration unit, and hex and binary take no \
                 other suffix",
            );
        }
        if digits.chars().all(|c| c == '_') {
            self.error(Diagnostic::error(
                "E0005",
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

    /// The number before `self.pos` has an identifier glued on.
    fn bad_suffix(&mut self, start: usize, why: &str) {
        let suffix_start = self.pos;
        self.eat_while(is_ident_continue);
        let suffix = self.slice(suffix_start, self.pos);
        self.error(Diagnostic::error(
            "E0006",
            Span::new(start, self.pos),
            format!("unknown suffix `{suffix}` on a number literal: {why}"),
        ));
        self.push(TokenKind::Error, start);
    }

    fn check_canonical(&mut self, start: usize, canonical: &str) {
        self.check_canonical_at(start, self.pos, canonical);
    }

    /// Reports E0005 when the literal at `start..end` is not written as
    /// `canonical`. Dropping a leading zero guesses intent (was `0755`
    /// meant as octal?), so that fix is `review`; an underscore fix is `safe`.
    fn check_canonical_at(&mut self, start: usize, end: usize, canonical: &str) {
        let written = self.slice(start, end);
        if written == canonical {
            return;
        }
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
        let d = Diagnostic::error("E0005", Span::new(start, end), message).with_replacement(
            format!("write `{canonical}`"),
            applicability,
            canonical,
        );
        self.error(d);
    }

    // ---- text mode -------------------------------------------------------

    fn lex_text_run(&mut self) {
        let part_start = self.pos;
        let mut buf = String::new();
        loop {
            let Some(c) = self.peek() else {
                self.flush_part(part_start, buf);
                self.unterminated();
                return;
            };
            match c {
                '\n' => {
                    self.flush_part(part_start, buf);
                    self.unterminated();
                    return;
                }
                '\r' if self.peek_nth(1) == Some('\n') => {
                    self.flush_part(part_start, buf);
                    self.unterminated();
                    return;
                }
                '"' => {
                    self.flush_part(part_start, buf);
                    let s = self.pos;
                    self.bump();
                    self.push(TokenKind::TextEnd, s);
                    self.modes.pop();
                    return;
                }
                '{' => {
                    self.flush_part(part_start, buf);
                    let s = self.pos;
                    self.bump();
                    self.push(TokenKind::InterpOpen, s);
                    self.modes.push(Mode::Interp { open: s, depth: 0 });
                    return;
                }
                '}' => {
                    let s = self.pos;
                    self.bump();
                    self.error(
                        Diagnostic::error(
                            "E0004",
                            Span::new(s, self.pos),
                            "a literal `}` in text is written `\\}`",
                        )
                        .with_replacement(
                            "escape it",
                            Applicability::Safe,
                            "\\}",
                        ),
                    );
                    buf.push('}');
                }
                '\\' => {
                    if let Some(ch) = self.lex_escape() {
                        buf.push(ch);
                    }
                }
                '\t' | '\r' => {
                    let s = self.pos;
                    self.bump();
                    // Inside text the character is kept, as its escape.
                    let fix = if c == '\t' { "\\t" } else { "\\r" };
                    self.format_issue(c == '\t', s, fix);
                    buf.push(c);
                }
                _ => {
                    self.bump();
                    buf.push(c);
                }
            }
        }
    }

    fn flush_part(&mut self, start: usize, buf: String) {
        if self.pos > start {
            self.push_value(TokenKind::TextPart, start, Some(buf));
        }
    }

    /// At a `\`. Returns the escaped character, or reports E0004.
    fn lex_escape(&mut self) -> Option<char> {
        let start = self.pos;
        self.bump();
        let simple = match self.peek() {
            Some('n') => Some('\n'),
            Some('t') => Some('\t'),
            Some('r') => Some('\r'),
            Some('\\') => Some('\\'),
            Some('"') => Some('"'),
            Some('{') => Some('{'),
            Some('}') => Some('}'),
            _ => None,
        };
        if let Some(ch) = simple {
            self.bump();
            return Some(ch);
        }
        if self.peek() == Some('u') {
            return self.lex_unicode_escape(start);
        }
        // Unknown escape: consume the next character unless it ends the line.
        if let Some(c) = self.peek()
            && c != '\n'
            && c != '\r'
        {
            self.bump();
        }
        let shown = self.slice(start, self.pos);
        self.error(Diagnostic::error(
            "E0004",
            Span::new(start, self.pos),
            format!(
                "unknown escape `{shown}`; escapes are \\n \\t \\r \\\\ \\\" \\{{ \\}} \\u{{HEX}}"
            ),
        ));
        None
    }

    /// At the `u` of `\u`. A malformed escape is consumed through its `}`
    /// so that brace is not reported a second time.
    fn lex_unicode_escape(&mut self, start: usize) -> Option<char> {
        self.bump();
        if self.peek() != Some('{') {
            self.error(Diagnostic::error(
                "E0004",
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
        self.eat_while(|c| !matches!(c, '}' | '{' | '"' | '\n' | '\r'));
        if self.peek() == Some('}') {
            self.bump();
        }
        if well_formed {
            let ch = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
            if ch.is_none() {
                self.error(Diagnostic::error(
                    "E0004",
                    Span::new(start, self.pos),
                    format!("`\\u{{{hex}}}` is not a Unicode scalar value"),
                ));
            }
            return ch;
        }
        self.error(Diagnostic::error(
            "E0004",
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

    #[test]
    fn contextual_words_are_names() {
        for w in ["result", "old", "len", "matching"] {
            assert_eq!(kinds(w)[0], TokenKind::Lower, "{w}");
        }
    }

    #[test]
    fn durations_and_methods() {
        let k = kinds("800ms 5min 5.min");
        assert_eq!(k[0], TokenKind::Duration(DurationUnit::Ms));
        assert_eq!(k[1], TokenKind::Duration(DurationUnit::Min));
        assert_eq!(k[2], TokenKind::Int);
        assert_eq!(k[3], TokenKind::Punct(Punct::Dot));
        assert_eq!(k[4], TokenKind::Lower);
    }

    #[test]
    fn ranges_do_not_become_floats() {
        let k = kinds("1..10 0..=9");
        assert_eq!(k[0], TokenKind::Int);
        assert_eq!(k[1], TokenKind::Punct(Punct::DotDot));
        assert_eq!(k[4], TokenKind::Punct(Punct::DotDotEq));
    }

    #[test]
    fn number_errors() {
        assert_eq!(codes("007"), ["E0005"]);
        assert_eq!(codes("1__000"), ["E0005"]);
        assert_eq!(codes("1e9"), ["E0005"]);
        assert_eq!(codes("1e-3"), ["E0005"]);
        assert_eq!(codes("0b12"), ["E0005"]);
        assert_eq!(codes("0o17"), ["E0005"]);
        assert_eq!(codes("5m"), ["E0006"]);
        assert_eq!(codes("05m"), ["E0005", "E0006"]);
        assert_eq!(codes("5kg"), ["E0006"]);
        assert_eq!(codes("0x"), ["E0005"]);
        assert!(codes("0 0xFF 0b1010 1_000 3.14 1.0e9 1.5e-3 0s").is_empty());
    }

    #[test]
    fn leading_zero_fix_is_review() {
        for src in ["0755", "0_755", "0_7"] {
            let d = &lex(src).diagnostics[0];
            assert_eq!(d.fixes[0].applicability, Applicability::Review, "{src}");
        }
        assert_eq!(
            lex("0_0").diagnostics[0].fixes[0].applicability,
            Applicability::Review
        );
    }

    #[test]
    fn oversized_source_is_refused() {
        // A real 4 GiB source is too big for a test; check the refusal itself.
        let d = too_large(MAX_SOURCE_LEN + 1);
        assert_eq!(d.code, "E0009");
        assert!(lex("x").diagnostics.is_empty());
    }

    #[test]
    fn identifier_shapes() {
        assert_eq!(codes("fooBar"), ["E0002"]);
        assert_eq!(codes("Foo_Bar"), ["E0002"]);
        assert!(codes("foo_bar FooBar _x HTTPServer Self self").is_empty());
        assert_eq!(
            lex("userId").diagnostics[0].fixes[0].edits[0].replace,
            "user_id"
        );
        assert!(lex("Self_").diagnostics[0].fixes.is_empty());
    }

    #[test]
    fn interpolation_nests() {
        use TokenKind::*;
        assert_eq!(
            kinds(r#""a {f("b {x}")} c""#),
            [
                TextStart,
                TextPart,
                InterpOpen,
                Lower,
                Punct(crate::token::Punct::LParen),
                TextStart,
                TextPart,
                InterpOpen,
                Lower,
                InterpClose,
                TextEnd,
                Punct(crate::token::Punct::RParen),
                InterpClose,
                TextPart,
                TextEnd,
                Eof
            ]
        );
    }

    #[test]
    fn text_errors() {
        assert_eq!(codes("\"abc\nx"), ["E0003"]);
        assert_eq!(codes("\"a {x\n"), ["E0003"]);
        assert_eq!(codes(r#""\q""#), ["E0004"]);
        assert_eq!(codes(r#""}""#), ["E0004"]);
        assert_eq!(codes(r#""\u{zz}""#), ["E0004"]);
        let l = lex(r#""\u{1F600}\{\}""#);
        assert!(l.diagnostics.is_empty());
        assert_eq!(l.tokens[1].value.as_deref(), Some("😀{}"));
    }

    #[test]
    fn unterminated_fix_closes_everything() {
        let d = &lex("\"a {g({x\n").diagnostics[0];
        assert_eq!(d.fixes[0].edits[0].replace, "}}\"");
    }

    #[test]
    fn foreign_idioms() {
        assert_eq!(codes("x += 1"), ["E0022"]);
        assert_eq!(codes("x++"), ["E0022"]);
        assert_eq!(codes("x--\n"), ["E0022"]);
        assert!(codes("a - -b").is_empty());
        assert!(codes("a -- b").is_empty());
        assert_eq!(codes("&x"), ["E0037"]);
        assert_eq!(codes("/* a\nb */"), ["E0042"]);
    }

    #[test]
    fn unexpected_runs_report_once() {
        assert_eq!(codes("@@@@ x"), ["E0007"]);
        assert_eq!(codes("x = 'a'"), ["E0007"]);
    }

    #[test]
    fn tabs_and_carriage_returns() {
        assert_eq!(codes("\tx"), ["E0001"]);
        assert_eq!(codes("x\r\ny\r\n"), ["E0001"]);
        assert_eq!(codes("// a\tb"), ["E0001"]);
        assert!(!kinds("a\rb").contains(&TokenKind::Newline));
        let d = &lex("// x\rlet y = 1").diagnostics[0];
        assert_eq!(d.fixes[0].applicability, Applicability::Review);
        assert_eq!(codes("1e9ms"), ["E0006"]);
        assert_eq!(codes("'\\''"), ["E0007", "E0007"]);
        assert!(lex("'\\''").diagnostics[0].fixes.is_empty());
        assert_eq!(codes(r#""\u{12 {x} y""#), ["E0004"]);
        assert!(kinds(r#""\u{12 {x} y""#).contains(&TokenKind::InterpOpen));
    }
}
