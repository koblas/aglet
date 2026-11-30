//! The lexer (spec section 1).
//!
//! The lexer never fails: every byte of input ends up inside some token or
//! is reported by a diagnostic, and lexing always ends with `Eof`. Newlines
//! are emitted as tokens; which of them end a statement depends on brackets
//! the lexer cannot classify (IMP-2), so the parser decides (decision L-1).

use crate::diag::{Applicability, Diagnostic, Edit};
use crate::span::Span;
use crate::token::{DurationUnit, Keyword, Punct, Token, TokenKind};

#[derive(Debug)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn lex(src: &str) -> Lexed {
    let mut lx = Lexer {
        src,
        pos: 0,
        tokens: Vec::new(),
        diags: Vec::new(),
        modes: Vec::new(),
        tabs: Vec::new(),
        crs: Vec::new(),
    };
    lx.run();
    Lexed {
        tokens: lx.tokens,
        diagnostics: lx.diags,
    }
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    /// Inside a text literal whose `"` is at `open`.
    Text { open: usize },
    /// Inside `{ ... }` in a text literal, `depth` braces deep.
    Interp { depth: u32 },
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    tokens: Vec<Token>,
    diags: Vec<Diagnostic>,
    modes: Vec<Mode>,
    /// E0001 sites, reported as one diagnostic per cause with one safe fix
    /// carrying every edit, so a CRLF file yields one diagnostic, not one
    /// per line (decision L-10).
    tabs: Vec<Edit>,
    crs: Vec<Edit>,
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl<'a> Lexer<'a> {
    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn peek_nth(&self, n: usize) -> Option<char> {
        self.src[self.pos..].chars().nth(n)
    }

    fn bump(&mut self) -> char {
        let c = self.peek().expect("bump at end of input");
        self.pos += c.len_utf8();
        c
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
            if let Some(Mode::Text { open }) = self.modes.last().copied() {
                self.lex_text_run(open);
                continue;
            }
            let Some(c) = self.peek() else { break };
            self.lex_code(c);
        }
        if let Some(open) = self.innermost_text() {
            self.unterminated(open);
        }
        self.push(TokenKind::Eof, self.pos);
        let tabs = std::mem::take(&mut self.tabs);
        self.report_format("tab", "replace each tab", tabs);
        let crs = std::mem::take(&mut self.crs);
        self.report_format("carriage return", "remove each carriage return", crs);
    }

    fn report_format(&mut self, what: &str, fix: &str, edits: Vec<Edit>) {
        let Some(first) = edits.first() else { return };
        let message = match edits.len() {
            1 => format!("{what} in source"),
            n => format!("{what} in source ({n} occurrences)"),
        };
        let d = Diagnostic::error("E0001", first.span, message);
        self.error(d.with_fix(fix, Applicability::Safe, edits));
    }

    fn format_issue(&mut self, tab: bool, start: usize, replace: &str) {
        let edit = Edit {
            span: Span::new(start, self.pos),
            replace: replace.into(),
        };
        if tab {
            self.tabs.push(edit)
        } else {
            self.crs.push(edit)
        }
    }

    fn innermost_text(&self) -> Option<usize> {
        self.modes.iter().rev().find_map(|m| match m {
            Mode::Text { open } => Some(*open),
            Mode::Interp { .. } => None,
        })
    }

    /// A text literal reached the end of its line. Every open literal ends
    /// here, since none can span lines.
    fn unterminated(&mut self, open: usize) {
        let d = Diagnostic::error(
            "E0003",
            Span::new(open, self.pos),
            "text literal is not closed before the end of the line",
        )
        .with_fix(
            "close the text at the end of the line",
            Applicability::Review,
            vec![Edit {
                span: Span::new(self.pos, self.pos),
                replace: "\"".into(),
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
                self.bump();
                if self.peek() == Some('\n') {
                    self.format_issue(false, start, "");
                } else {
                    // A lone CR is a line ending: replace it with LF.
                    self.format_issue(false, start, "\n");
                    self.newline(start);
                }
            }
            '\n' => {
                self.bump();
                self.newline(start);
            }
            '/' if self.peek_nth(1) == Some('/') => self.lex_comment(),
            '"' => {
                self.bump();
                self.push(TokenKind::TextStart, start);
                self.modes.push(Mode::Text { open: start });
            }
            '0'..='9' => self.lex_number(),
            c if is_ident_start(c) => self.lex_ident(),
            '{' => {
                self.bump();
                if let Some(Mode::Interp { depth }) = self.modes.last_mut() {
                    *depth += 1;
                }
                self.push(TokenKind::Punct(Punct::LBrace), start);
            }
            '}' => {
                self.bump();
                match self.modes.last_mut() {
                    Some(Mode::Interp { depth: 0 }) => {
                        self.modes.pop();
                        self.push(TokenKind::InterpClose, start);
                    }
                    Some(Mode::Interp { depth }) => {
                        *depth -= 1;
                        self.push(TokenKind::Punct(Punct::RBrace), start);
                    }
                    _ => self.push(TokenKind::Punct(Punct::RBrace), start),
                }
            }
            _ => self.lex_punct(c),
        }
    }

    fn newline(&mut self, start: usize) {
        if let Some(open) = self.innermost_text() {
            // A newline inside an interpolation ends the enclosing literal.
            let end = self.pos;
            self.pos = start;
            self.unterminated(open);
            self.pos = end;
        }
        self.push(TokenKind::Newline, start);
    }

    fn lex_comment(&mut self) {
        let start = self.pos;
        let doc = self.src[start..].starts_with("///") && !self.src[start..].starts_with("////");
        while let Some(c) = self.peek() {
            if c == '\n' || c == '\r' {
                break;
            }
            let at = self.pos;
            self.bump();
            if c == '\t' {
                self.format_issue(true, at, "  ");
            }
        }
        let kind = if doc {
            TokenKind::DocComment
        } else {
            TokenKind::Comment
        };
        self.push(kind, start);
    }

    fn lex_ident(&mut self) {
        let start = self.pos;
        self.eat_while(is_ident_continue);
        let text = &self.src[start..self.pos];
        if text == "_" {
            return self.push(TokenKind::Wildcard, start);
        }
        if let Some(kw) = Keyword::from_word(text) {
            return self.push(TokenKind::Keyword(kw), start);
        }
        let first = text.chars().next().expect("identifier is non-empty");
        let lower_ok = (first.is_ascii_lowercase() || first == '_')
            && text
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        let upper_ok =
            first.is_ascii_uppercase() && text.chars().all(|c| c.is_ascii_alphanumeric());
        let kind = if first.is_uppercase() {
            TokenKind::Upper
        } else {
            TokenKind::Lower
        };
        if !(lower_ok || upper_ok) {
            let span = Span::new(start, self.pos);
            let mut d;
            if !text.is_ascii() {
                d = Diagnostic::error(
                    "E0002",
                    span,
                    format!("identifier `{text}` uses characters outside ASCII"),
                );
            } else if kind == TokenKind::Upper {
                let fixed = to_upper_camel(text);
                d = Diagnostic::error(
                    "E0002",
                    span,
                    format!("type-level name `{text}` must be `[A-Z][A-Za-z0-9]*`"),
                );
                if is_valid_upper(&fixed) {
                    d = d.with_replacement(
                        format!("rename to `{fixed}`"),
                        Applicability::Review,
                        fixed,
                    );
                }
            } else {
                let fixed = to_snake(text);
                d = Diagnostic::error(
                    "E0002",
                    span,
                    format!("value-level name `{text}` must be `[a-z_][a-z0-9_]*`"),
                );
                if Keyword::from_word(&fixed).is_none() {
                    d = d.with_replacement(
                        format!("rename to `{fixed}`"),
                        Applicability::Review,
                        fixed,
                    );
                }
            }
            self.error(d);
        }
        self.push(kind, start);
    }

    fn lex_punct(&mut self, c: char) {
        use Punct::*;
        let start = self.pos;
        let next = self.peek_nth(1);
        let after = self.peek_nth(2);
        let (len, punct) = match (c, next) {
            ('+', Some('+')) => return self.compound(start, 2, "`++` is not an operator"),
            ('+', Some('='))
            | ('-', Some('='))
            | ('*', Some('='))
            | ('/', Some('='))
            | ('%', Some('=')) => {
                return self.compound(start, 2, "there is no compound assignment");
            }
            // `x--` at the end of an expression is the C decrement. `a--b` is
            // `a - -b` and is left to the formatter.
            ('-', Some('-')) if !after.is_some_and(|a| is_ident_continue(a) || a == '(') => {
                return self.compound(start, 2, "`--` is not an operator");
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
                    "`&` is not an operator: values are not references",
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
            _ => {
                self.bump();
                let shown = c.escape_default().to_string();
                self.error(Diagnostic::error(
                    "E0007",
                    Span::new(start, self.pos),
                    format!("unexpected character `{shown}`"),
                ));
                return self.push(TokenKind::Error, start);
            }
        };
        for _ in 0..len {
            self.bump();
        }
        self.push(TokenKind::Punct(punct), start);
    }

    fn compound(&mut self, start: usize, len: usize, what: &str) {
        for _ in 0..len {
            self.bump();
        }
        self.error(Diagnostic::error(
            "E0022",
            Span::new(start, self.pos),
            format!("{what}; write `x = x + 1`"),
        ));
        self.push(TokenKind::Error, start);
    }

    // ---- numbers ---------------------------------------------------------

    fn lex_number(&mut self) {
        let start = self.pos;
        let radix_prefix = match (self.peek(), self.peek_nth(1)) {
            (Some('0'), Some('x')) => Some(("0x", 16)),
            (Some('0'), Some('b')) => Some(("0b", 2)),
            _ => None,
        };

        if let Some((prefix, radix)) = radix_prefix {
            self.pos += 2;
            let digits_start = self.pos;
            self.eat_while(|c| c.is_digit(radix) || c == '_');
            let digits = &self.src[digits_start..self.pos];
            if self.has_suffix() {
                return self.bad_suffix(start, "hex and binary literals take no suffix");
            }
            if digits.chars().all(|c| c == '_') {
                self.error(Diagnostic::error(
                    "E0005",
                    Span::new(start, self.pos),
                    format!("`{prefix}` must be followed by digits"),
                ));
                return self.push(TokenKind::Error, start);
            }
            let norm = normalize_group(digits);
            let canonical = format!("{prefix}{norm}");
            self.check_canonical(start, &canonical, "misplaced `_` in number literal");
            return self.push_value(TokenKind::Int, start, Some(canonical.replace('_', "")));
        }

        // Decimal: int part, optional fraction, optional exponent.
        let int_start = self.pos;
        self.eat_while(|c| c.is_ascii_digit() || c == '_');
        let int_part = &self.src[int_start..self.pos];
        let mut frac_part = None;
        let mut exp_part = None;
        if self.peek() == Some('.') && self.peek_nth(1).is_some_and(|c| c.is_ascii_digit()) {
            self.bump();
            let s = self.pos;
            self.eat_while(|c| c.is_ascii_digit() || c == '_');
            frac_part = Some(&self.src[s..self.pos]);
            let exp_follows = match (self.peek(), self.peek_nth(1), self.peek_nth(2)) {
                (Some('e' | 'E'), Some(d), _) if d.is_ascii_digit() => true,
                (Some('e' | 'E'), Some('+' | '-'), Some(d)) if d.is_ascii_digit() => true,
                _ => false,
            };
            if exp_follows {
                self.bump();
                let s = self.pos;
                if matches!(self.peek(), Some('+' | '-')) {
                    self.bump();
                }
                self.eat_while(|c| c.is_ascii_digit() || c == '_');
                exp_part = Some(&self.src[s..self.pos]);
            }
        }
        let core_end = self.pos;

        let mut canonical = strip_leading_zeros(&normalize_group(int_part));
        if let Some(f) = frac_part {
            canonical.push('.');
            canonical.push_str(&normalize_group(f));
        }
        // E0005 covers only underscores and leading zeros. The exponent's
        // letter case and a `+` sign are layout, left to the formatter.
        let mut value = canonical.clone();
        if let Some(e) = exp_part {
            let letter = &self.src[core_end - e.len() - 1..core_end - e.len()];
            let (sign, digits) = match e.as_bytes().first() {
                Some(b'+' | b'-') => e.split_at(1),
                _ => ("", e),
            };
            let digits = normalize_group(digits);
            canonical.push_str(letter);
            canonical.push_str(sign);
            canonical.push_str(&digits);
            value.push('e');
            if sign == "-" {
                value.push('-');
            }
            value.push_str(&digits);
        }
        let value = value.replace('_', "");

        if self.has_suffix() {
            let suffix_start = self.pos;
            self.eat_while(is_ident_continue);
            let suffix = &self.src[suffix_start..self.pos];
            let is_float = frac_part.is_some();
            if !is_float && let Some(unit) = DurationUnit::from_suffix(suffix) {
                self.pos = core_end;
                self.check_canonical(start, &canonical, "malformed number literal");
                self.pos = suffix_start + suffix.len();
                return self.push_value(TokenKind::Duration(unit), start, Some(value));
            }
            if !is_float && suffix == "m" {
                let d = Diagnostic::error(
                    "E0006",
                    Span::new(suffix_start, self.pos),
                    "`m` is not a duration unit; minutes are `min`",
                )
                .with_replacement("write `min`", Applicability::Review, "min");
                self.error(d);
                return self.push_value(TokenKind::Duration(DurationUnit::Min), start, Some(value));
            }
            if !is_float
                && let Some(exp) = suffix.strip_prefix(['e', 'E'])
                && !exp.is_empty()
                && exp.chars().all(|c| c.is_ascii_digit())
            {
                let fixed = format!("{canonical}.0e{exp}");
                let d = Diagnostic::error(
                    "E0005",
                    Span::new(start, self.pos),
                    "a Float literal needs digits on both sides of the dot",
                )
                .with_replacement(
                    format!("write `{fixed}`"),
                    Applicability::Safe,
                    fixed.clone(),
                );
                self.error(d);
                return self.push_value(TokenKind::Float, start, Some(fixed));
            }
            self.pos = suffix_start;
            let why = if is_float {
                "Float literals take no suffix"
            } else {
                "duration units are `ns`, `us`, `ms`, `s`, `min` and `h`"
            };
            return self.bad_suffix(start, why);
        }

        self.check_canonical(start, &canonical, "malformed number literal");
        let kind = if frac_part.is_some() {
            TokenKind::Float
        } else {
            TokenKind::Int
        };
        self.push_value(kind, start, Some(value));
    }

    fn has_suffix(&self) -> bool {
        self.peek().is_some_and(is_ident_start)
    }

    /// The number before `self.pos` has an identifier glued on.
    fn bad_suffix(&mut self, start: usize, why: &str) {
        let suffix_start = self.pos;
        self.eat_while(is_ident_continue);
        let suffix = &self.src[suffix_start..self.pos];
        self.error(Diagnostic::error(
            "E0006",
            Span::new(start, self.pos),
            format!("unknown suffix `{suffix}` on a number literal: {why}"),
        ));
        self.push(TokenKind::Error, start);
    }

    /// Reports E0005 when the literal at `start..self.pos` is not written
    /// as `canonical`, with a safe fix to rewrite it.
    fn check_canonical(&mut self, start: usize, canonical: &str, what: &str) {
        let written = &self.src[start..self.pos];
        if written == canonical {
            return;
        }
        let int_end = written.find(['.', 'e', 'E']).unwrap_or(written.len());
        let int_written = &written[..int_end];
        let message = if !written.starts_with("0x")
            && !written.starts_with("0b")
            && int_written.len() > 1
            && int_written.starts_with('0')
            && !int_written[1..].starts_with('_')
        {
            "number literal has a leading zero; there are no octal literals".to_string()
        } else {
            what.to_string()
        };
        let d = Diagnostic::error("E0005", Span::new(start, self.pos), message).with_replacement(
            format!("write `{canonical}`"),
            Applicability::Safe,
            canonical,
        );
        self.error(d);
    }

    // ---- text mode -------------------------------------------------------

    fn lex_text_run(&mut self, open: usize) {
        let part_start = self.pos;
        let mut buf = String::new();
        loop {
            let Some(c) = self.peek() else {
                self.flush_part(part_start, buf);
                self.unterminated(open);
                return;
            };
            match c {
                '\n' | '\r' if c == '\n' || self.peek_nth(1) == Some('\n') => {
                    self.flush_part(part_start, buf);
                    self.unterminated(open);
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
                    self.modes.push(Mode::Interp { depth: 0 });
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
                    // Inside text the character is kept as its escape.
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
            self.bump();
            if self.peek() == Some('{') {
                self.bump();
                let hex_start = self.pos;
                self.eat_while(|c| c.is_ascii_hexdigit());
                let hex = &self.src[hex_start..self.pos];
                if self.peek() == Some('}') && (1..=6).contains(&hex.len()) {
                    self.bump();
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
            }
            self.error(Diagnostic::error(
                "E0004",
                Span::new(start, self.pos),
                "a Unicode escape is `\\u{HEX}` with one to six hex digits",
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
        let shown = self.src[start..self.pos].to_string();
        self.error(Diagnostic::error(
            "E0004",
            Span::new(start, self.pos),
            format!(
                "unknown escape `{shown}`; escapes are \\n \\t \\r \\\\ \\\" \\{{ \\}} \\u{{HEX}}"
            ),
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
    if trimmed.is_empty() {
        if s.is_empty() {
            String::new()
        } else {
            "0".into()
        }
    } else {
        trimmed.to_string()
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

fn is_valid_upper(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && s.chars().all(|c| c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<(TokenKind, String)> {
        let l = lex(src);
        l.tokens
            .iter()
            .map(|t| (t.kind, src[t.span.range()].to_string()))
            .collect()
    }

    fn codes(src: &str) -> Vec<&'static str> {
        lex(src).diagnostics.iter().map(|d| d.code).collect()
    }

    #[test]
    fn contextual_words_are_names() {
        for w in ["result", "old", "len", "matching"] {
            assert_eq!(kinds(w)[0].0, TokenKind::Lower, "{w}");
        }
    }

    #[test]
    fn durations_and_methods() {
        let k = kinds("800ms 5min 5.min");
        assert_eq!(k[0].0, TokenKind::Duration(DurationUnit::Ms));
        assert_eq!(k[1].0, TokenKind::Duration(DurationUnit::Min));
        assert_eq!(k[2].0, TokenKind::Int);
        assert_eq!(k[3].0, TokenKind::Punct(Punct::Dot));
        assert_eq!(k[4].0, TokenKind::Lower);
    }

    #[test]
    fn ranges_do_not_become_floats() {
        let k = kinds("1..10 0..=9");
        assert_eq!(k[0].0, TokenKind::Int);
        assert_eq!(k[1].0, TokenKind::Punct(Punct::DotDot));
        assert_eq!(k[4].0, TokenKind::Punct(Punct::DotDotEq));
    }

    #[test]
    fn number_errors() {
        assert_eq!(codes("007"), ["E0005"]);
        assert_eq!(codes("1__000"), ["E0005"]);
        assert_eq!(codes("1e9"), ["E0005"]);
        assert_eq!(codes("5m"), ["E0006"]);
        assert_eq!(codes("5kg"), ["E0006"]);
        assert_eq!(codes("0x"), ["E0005"]);
        assert!(codes("0 0xFF 0b1010 1_000 3.14 1.0e9 1.5e-3").is_empty());
    }

    #[test]
    fn identifier_shapes() {
        assert_eq!(codes("fooBar"), ["E0002"]);
        assert_eq!(codes("Foo_Bar"), ["E0002"]);
        assert!(codes("foo_bar FooBar _x HTTPServer Self self").is_empty());
        let d = &lex("userId").diagnostics[0];
        assert_eq!(d.fixes[0].edits[0].replace, "user_id");
    }

    #[test]
    fn interpolation_nests() {
        let k: Vec<_> = kinds(r#""a {f("b {x}")} c""#)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        use TokenKind::*;
        assert_eq!(
            k,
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
        let l = lex(r#""\u{1F600}\{\}""#);
        assert!(l.diagnostics.is_empty());
        assert_eq!(l.tokens[1].value.as_deref(), Some("😀{}"));
    }

    #[test]
    fn foreign_idioms() {
        assert_eq!(codes("x += 1"), ["E0022"]);
        assert_eq!(codes("x++"), ["E0022"]);
        assert_eq!(codes("x--\n"), ["E0022"]);
        assert!(codes("a - -b").is_empty());
        assert_eq!(codes("&x"), ["E0037"]);
    }

    #[test]
    fn tabs_and_carriage_returns() {
        assert_eq!(codes("\tx"), ["E0001"]);
        assert_eq!(codes("x\r\ny"), ["E0001"]);

        assert_eq!(codes("// a\tb"), ["E0001"]);
    }

    #[test]
    fn every_byte_is_covered() {
        let src = "module a\n/// doc\nfn f() -> Int { 1 } // tail\n";
        let l = lex(src);
        assert!(l.diagnostics.is_empty());
        let mut covered = vec![false; src.len()];
        for t in &l.tokens {
            for i in t.span.range() {
                covered[i] = true;
            }
        }
        for (i, c) in src.char_indices() {
            assert!(covered[i] || c == ' ', "byte {i} ({c:?}) not covered");
        }
    }
}
