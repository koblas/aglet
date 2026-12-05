//! JSON text (RFC 8259) for `std.json` (DOC-SPEC 13, "Time and JSON";
//! design note 038): a reader to a small tree, and the string escaper the
//! writers share. The reader is iterative, so deep input cannot exhaust
//! the host stack, and it stops past [`MAX_DEPTH`] levels of nesting
//! (decision JS-9), so the tree's drop and every walk over it recurse at
//! most that deep.

use std::collections::HashSet;

/// The deepest nesting the reader accepts.
pub(crate) const MAX_DEPTH: usize = 1_000;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    /// The number's text as written, so an integer keeps every digit.
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    /// Members in the order written; no key twice (decision JS-5).
    Obj(Vec<(String, Json)>),
}

/// Why text is not JSON: what is wrong, and the byte offset.
#[derive(Debug, PartialEq)]
pub(crate) struct ParseError {
    pub(crate) message: String,
    pub(crate) at: usize,
}

impl ParseError {
    /// The message with its place: `… at line L, column C`, the column
    /// counted in scalars from 1 (decision JS-8).
    pub(crate) fn describe(&self, text: &str) -> String {
        let before = text.get(..self.at).unwrap_or(text);
        let line = before.matches('\n').count() + 1;
        let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        format!("{} at line {line}, column {col}", self.message)
    }
}

enum Frame {
    Arr(Vec<Json>),
    /// The members so far, their keys, and the key of the value being read.
    Obj(Vec<(String, Json)>, HashSet<String>, String),
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn err<T>(&self, message: &str) -> Result<T, ParseError> {
        Err(ParseError {
            message: message.to_string(),
            at: self.at,
        })
    }

    fn ws(&mut self) {
        while self
            .b
            .get(self.at)
            .is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r'))
        {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }

    fn word(&mut self, w: &str, v: Json) -> Result<Json, ParseError> {
        if self.b.get(self.at..self.at + w.len()) == Some(w.as_bytes()) {
            self.at += w.len();
            Ok(v)
        } else {
            self.err("expected a value")
        }
    }

    fn digits(&mut self) -> usize {
        let s = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        self.at - s
    }

    fn number(&mut self) -> Result<Json, ParseError> {
        let begin = self.at;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        match self.peek() {
            Some(b'0') => self.at += 1,
            Some(c) if c.is_ascii_digit() => {
                self.digits();
            }
            _ => return self.err("expected a digit"),
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if self.digits() == 0 {
                return self.err("expected a digit after `.`");
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if self.digits() == 0 {
                return self.err("expected a digit in the exponent");
            }
        }
        // Every byte read is ASCII, so the range is text.
        let text = self.b.get(begin..self.at).unwrap_or_default();
        Ok(Json::Num(String::from_utf8_lossy(text).into_owned()))
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        let Some(s) = self.b.get(self.at..self.at + 4) else {
            return self.err("expected four hex digits");
        };
        let mut n = 0;
        for &c in s {
            let Some(d) = char::from(c).to_digit(16) else {
                return self.err("expected four hex digits");
            };
            n = n * 16 + d;
        }
        self.at += 4;
        Ok(n)
    }

    fn string(&mut self) -> Result<String, ParseError> {
        // The opening quote.
        self.at += 1;
        let mut out = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return self.err("unterminated string");
            };
            self.at += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let Some(e) = self.peek() else {
                        return self.err("unterminated string");
                    };
                    self.at += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.escape()?,
                        _ => return self.err("an unknown escape"),
                    };
                    let mut buf = [0; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                c if c < 0x20 => return self.err("a control character in a string"),
                c => out.push(c),
            }
        }
        match String::from_utf8(out) {
            Ok(s) => Ok(s),
            Err(_) => self.err("text that is not UTF-8"),
        }
    }

    /// The scalar of a `\u` escape, the reader past the `u`; a surrogate
    /// pair takes two escapes.
    fn escape(&mut self) -> Result<char, ParseError> {
        let hi = self.hex4()?;
        let code = if (0xD800..0xDC00).contains(&hi) {
            if self.b.get(self.at..self.at + 2) != Some(b"\\u") {
                return self.err("a lone surrogate");
            }
            self.at += 2;
            let lo = self.hex4()?;
            if !(0xDC00..0xE000).contains(&lo) {
                return self.err("a lone surrogate");
            }
            0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
        } else {
            hi
        };
        match char::from_u32(code) {
            Some(ch) => Ok(ch),
            None => self.err("a lone surrogate"),
        }
    }

    fn parse(&mut self) -> Result<Json, ParseError> {
        let mut stack: Vec<Frame> = Vec::new();
        loop {
            self.ws();
            // A value starts here.
            let mut value = match self.peek() {
                Some(b'{') => {
                    if stack.len() >= MAX_DEPTH {
                        return self.err("nested too deeply");
                    }
                    self.at += 1;
                    self.ws();
                    if self.peek() == Some(b'}') {
                        self.at += 1;
                        Json::Obj(Vec::new())
                    } else {
                        let key = self.key()?;
                        stack.push(Frame::Obj(Vec::new(), HashSet::new(), key));
                        continue;
                    }
                }
                Some(b'[') => {
                    if stack.len() >= MAX_DEPTH {
                        return self.err("nested too deeply");
                    }
                    self.at += 1;
                    self.ws();
                    if self.peek() == Some(b']') {
                        self.at += 1;
                        Json::Arr(Vec::new())
                    } else {
                        stack.push(Frame::Arr(Vec::new()));
                        continue;
                    }
                }
                Some(b'"') => Json::Str(self.string()?),
                Some(b't') => self.word("true", Json::Bool(true))?,
                Some(b'f') => self.word("false", Json::Bool(false))?,
                Some(b'n') => self.word("null", Json::Null)?,
                Some(b'-' | b'0'..=b'9') => self.number()?,
                Some(_) => return self.err("expected a value"),
                None => return self.err("unexpected end of text"),
            };
            // Close every container the value completes.
            loop {
                self.ws();
                match stack.pop() {
                    None => return Ok(value),
                    Some(Frame::Arr(mut items)) => {
                        items.push(value);
                        match self.peek() {
                            Some(b',') => {
                                self.at += 1;
                                stack.push(Frame::Arr(items));
                                break;
                            }
                            Some(b']') => {
                                self.at += 1;
                                value = Json::Arr(items);
                            }
                            _ => return self.err("expected `,` or `]`"),
                        }
                    }
                    Some(Frame::Obj(mut members, mut keys, key)) => {
                        keys.insert(key.clone());
                        members.push((key, value));
                        match self.peek() {
                            Some(b',') => {
                                self.at += 1;
                                self.ws();
                                let start = self.at;
                                let key = self.key()?;
                                if keys.contains(&key) {
                                    self.at = start;
                                    let mut quoted = String::new();
                                    write_str(&key, &mut quoted);
                                    return self.err(&format!("duplicate key {quoted}"));
                                }
                                stack.push(Frame::Obj(members, keys, key));
                                break;
                            }
                            Some(b'}') => {
                                self.at += 1;
                                value = Json::Obj(members);
                            }
                            _ => return self.err("expected `,` or `}`"),
                        }
                    }
                }
            }
        }
    }

    /// `"key" :`, the reader on the first byte of the key.
    fn key(&mut self) -> Result<String, ParseError> {
        if self.peek() != Some(b'"') {
            return self.err("expected a string key");
        }
        let k = self.string()?;
        self.ws();
        if self.peek() != Some(b':') {
            return self.err("expected `:`");
        }
        self.at += 1;
        Ok(k)
    }
}

/// Reads one JSON value; only whitespace may follow it.
pub(crate) fn parse(text: &str) -> Result<Json, ParseError> {
    let mut r = Reader {
        b: text.as_bytes(),
        at: 0,
    };
    let v = r.parse()?;
    r.ws();
    if r.at != r.b.len() {
        return r.err("text after the value");
    }
    Ok(v)
}

/// Appends `s` as a JSON string: `"` and `\` escaped, control characters
/// as `\n`, `\r`, `\t` or `\u00XX`, everything else as it is.
pub(crate) fn write_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(t: &str) -> String {
        match parse(t) {
            Ok(v) => format!("ok {v:?}"),
            Err(e) => e.describe(t),
        }
    }

    #[test]
    fn reads_every_form() {
        let v = parse(" {\"a\": [1, -2.5e3, \"s\\n\", true, null], \"b\": {}} ");
        assert_eq!(
            v,
            Ok(Json::Obj(vec![
                (
                    "a".into(),
                    Json::Arr(vec![
                        Json::Num("1".into()),
                        Json::Num("-2.5e3".into()),
                        Json::Str("s\n".into()),
                        Json::Bool(true),
                        Json::Null,
                    ])
                ),
                ("b".into(), Json::Obj(Vec::new())),
            ]))
        );
        assert_eq!(
            parse("\"\\u00e9\\ud83d\\ude00\""),
            Ok(Json::Str("é😀".into()))
        );
        assert_eq!(parse("[]"), Ok(Json::Arr(Vec::new())));
    }

    #[test]
    fn rejects_what_is_not_json() {
        assert_eq!(err("{\"a\": }"), "expected a value at line 1, column 7");
        assert_eq!(err("[1] x"), "text after the value at line 1, column 5");
        assert_eq!(err("01"), "text after the value at line 1, column 2");
        assert_eq!(err("\"\\ud800\""), "a lone surrogate at line 1, column 8");
        assert_eq!(
            err("\"\\u+0e9\""),
            "expected four hex digits at line 1, column 4"
        );
        assert_eq!(err(""), "unexpected end of text at line 1, column 1");
        assert_eq!(err("[\n é x"), "expected a value at line 2, column 2");
        assert_eq!(
            err("{\"a\":1, \"a\":2}"),
            "duplicate key \"a\" at line 1, column 9"
        );
    }

    #[test]
    fn deep_nesting_stops_cleanly() {
        let deep = "[".repeat(MAX_DEPTH + 1);
        assert_eq!(
            parse(&deep).map_err(|e| e.message).err().as_deref(),
            Some("nested too deeply")
        );
        let ok = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse(&ok).is_ok());
    }
}
