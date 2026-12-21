//! `Float` and `Float32` text (DOC-SPEC 4, DOC-SPEC 13 "Text formats";
//! design 713): ports of `agl-interp`'s `float_text`, `float_debug` and
//! `Float.parse` onto `core::fmt`, so a compiled program writes the same
//! bytes `agl run` does. Also `Int.parse`, `String.upper` and `lower`.

use core::fmt::Write;

/// A fixed buffer `core::fmt` writes into; what does not fit is dropped.
pub(crate) struct Buf {
    bytes: [u8; 512],
    len: usize,
}

impl Buf {
    pub(crate) fn new() -> Buf {
        Buf {
            bytes: [0; 512],
            len: 0,
        }
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..self.len).unwrap_or_default()
    }

    fn push(&mut self, b: &[u8]) {
        for &c in b {
            if let Some(slot) = self.bytes.get_mut(self.len) {
                *slot = c;
                self.len += 1;
            }
        }
    }
}

impl Write for Buf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.push(s.as_bytes());
        Ok(())
    }
}

/// `Show` of `f`, a `Float32` when `is32` (then `f` holds a binary32
/// value exactly): shortest round-trip digits, plain between `1e-5` and
/// `1e17`, else with an exponent, always with a `.`.
pub(crate) fn float_text(f: f64, is32: bool, out: &mut Buf) {
    let mut exp = Buf::new();
    // reason: a `Float32` was rounded to binary32 when it was made.
    #[allow(clippy::cast_possible_truncation)]
    let narrow = f as f32;
    if !f.is_finite() {
        let _ = if is32 {
            write!(out, "{narrow}")
        } else {
            write!(out, "{f}")
        };
        return;
    }
    let _ = if is32 {
        write!(exp, "{narrow:e}")
    } else {
        write!(exp, "{f:e}")
    };
    let text = exp.as_bytes();
    let at = text.iter().position(|&b| b == b'e');
    let e = at
        .and_then(|i| text.get(i + 1..))
        .and_then(|x| core::str::from_utf8(x).ok())
        .and_then(|x| x.parse::<i32>().ok())
        .unwrap_or(0);
    if (-5..17).contains(&e) {
        let mut plain = Buf::new();
        let _ = if is32 {
            write!(plain, "{narrow}")
        } else {
            write!(plain, "{f}")
        };
        out.push(plain.as_bytes());
        if !plain.as_bytes().contains(&b'.') {
            out.push(b".0");
        }
        return;
    }
    let (mantissa, x) = match at {
        Some(i) => (
            text.get(..i).unwrap_or_default(),
            text.get(i..).unwrap_or_default(),
        ),
        None => (text, &[][..]),
    };
    out.push(mantissa);
    if !mantissa.contains(&b'.') {
        out.push(b".0");
    }
    out.push(x);
}

/// `string.debug` of `f`: [`float_text`], or the expression that builds a
/// value with no literal.
pub(crate) fn float_debug(f: f64, is32: bool, out: &mut Buf) {
    if f.is_nan() {
        out.push(b"math.nan");
    } else if f == f64::INFINITY {
        out.push(b"math.inf");
    } else if f == f64::NEG_INFINITY {
        out.push(b"-math.inf");
    } else {
        float_text(f, is32, out);
    }
}

/// `Float.parse`: `NaN`, `inf`, `-inf`, or `-`? digits (`.` digits)?
/// (`e` sign? digits)?.
pub(crate) fn float_parse(s: &[u8]) -> Option<f64> {
    match s {
        b"NaN" => return Some(f64::NAN),
        b"inf" => return Some(f64::INFINITY),
        b"-inf" => return Some(f64::NEG_INFINITY),
        _ => {}
    }
    if !float_syntax(s) {
        return None;
    }
    core::str::from_utf8(s).ok()?.parse::<f64>().ok()
}

/// `Int.parse` (SR-1): an optional `-`, then one or more ASCII digits,
/// and the value in `Int`'s range; as `agl-interp`'s `int_parse`.
pub(crate) fn int_parse(s: &[u8]) -> Option<i64> {
    let digits = s.strip_prefix(b"-").unwrap_or(s);
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    core::str::from_utf8(s).ok()?.parse::<i64>().ok()
}

fn float_syntax(b: &[u8]) -> bool {
    let mut i = usize::from(b.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let start = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i > start
    };
    if !digits(&mut i) {
        return false;
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        if !digits(&mut i) {
            return false;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if !digits(&mut i) {
            return false;
        }
    }
    i == b.len()
}

/// Each scalar of `s` mapped through `case` (`char::to_uppercase` or
/// `to_lowercase`), written by `put`.
pub(crate) fn recase<I: Iterator<Item = char>>(
    s: &str,
    case: fn(char) -> I,
    put: &mut impl FnMut(&[u8]),
) {
    let mut buf = [0u8; 4];
    for c in s.chars() {
        for u in case(c) {
            put(u.encode_utf8(&mut buf).as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(f: f64, is32: bool) -> String {
        let mut b = Buf::new();
        float_text(f, is32, &mut b);
        String::from_utf8(b.as_bytes().to_vec()).unwrap()
    }

    #[test]
    fn show_matches_agl_run() {
        assert_eq!(text(3.0, false), "3.0");
        assert_eq!(text(0.1, false), "0.1");
        assert_eq!(text(1.0e300, false), "1.0e300");
        assert_eq!(text(f64::NEG_INFINITY, false), "-inf");
        assert_eq!(text(2.5e-7, false), "2.5e-7");
        assert_eq!(text(123456.0, false), "123456.0");
        assert_eq!(text(f64::NAN, false), "NaN");
        assert_eq!(text(f64::from(0.1_f32), true), "0.1");
        assert_eq!(text(1.0e16, false), "10000000000000000.0");
        assert_eq!(text(1.0e17, false), "1.0e17");
        assert_eq!(text(-0.0, false), "-0.0");
    }

    #[test]
    fn parse_takes_only_the_literal_syntax() {
        assert_eq!(float_parse(b"3.25"), Some(3.25));
        assert_eq!(float_parse(b"1e3"), Some(1000.0));
        assert_eq!(float_parse(b"abc"), None);
        assert_eq!(float_parse(b"1."), None);
        assert_eq!(float_parse(b"+1"), None);
    }

    #[test]
    fn int_parse_takes_a_sign_and_digits_in_range() {
        assert_eq!(int_parse(b"-17"), Some(-17));
        assert_eq!(int_parse(b"007"), Some(7));
        assert_eq!(int_parse(b"-9223372036854775808"), Some(i64::MIN));
        assert_eq!(int_parse(b"9223372036854775808"), None);
        assert_eq!(int_parse(b"+5"), None);
        assert_eq!(int_parse(b"-"), None);
        assert_eq!(int_parse(b""), None);
        assert_eq!(int_parse(b" 1"), None);
    }
}
