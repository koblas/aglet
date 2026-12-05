//! `String` and `Bytes` members, `std.string` and `std.bytes` (DOC-SPEC
//! 13, "Numbers and text"). `slice`, `trim`, `split`, `lines`, `to_bytes`
//! and `to_string` return views of the source buffer (DOC-SPEC 10).

use super::{Entry, arg, bytes, list, natural, size, text};
use crate::eval::{Eval, Interp, internal};
use crate::value::{self, Text, Value};
use agl_ir::Loc;
use std::fmt::Write as _;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["String", "Bytes"], "len", len),
    Entry(&["String"], "is_empty", |_, _, a, _| {
        Ok(Value::Bool(text(a, 0)?.bytes().is_empty()))
    }),
    Entry(&["String"], "contains", |_, _, a, _| {
        Ok(Value::Bool(text(a, 0)?.str().contains(text(a, 1)?.str())))
    }),
    Entry(&["String"], "starts_with", |_, _, a, _| {
        Ok(Value::Bool(
            text(a, 0)?.str().starts_with(text(a, 1)?.str()),
        ))
    }),
    Entry(&["String"], "ends_with", |_, _, a, _| {
        Ok(Value::Bool(text(a, 0)?.str().ends_with(text(a, 1)?.str())))
    }),
    Entry(&["String"], "find", find),
    Entry(&["String", "Bytes"], "slice", slice),
    Entry(&["String", "Bytes"], "compact", compact),
    Entry(&["String"], "split", split),
    Entry(&["String"], "lines", lines),
    Entry(&["String"], "trim", trim),
    Entry(&["String"], "upper", |_, _, a, _| {
        Ok(Value::string(&text(a, 0)?.str().to_uppercase()))
    }),
    Entry(&["String"], "lower", |_, _, a, _| {
        Ok(Value::string(&text(a, 0)?.str().to_lowercase()))
    }),
    Entry(&["String"], "replace", replace),
    Entry(&["String"], "scalars", |_, _, a, _| {
        let s = text(a, 0)?.str();
        Ok(Value::list(
            s.chars().map(|c| Value::int(c as usize)).collect(),
        ))
    }),
    Entry(&["String"], "to_bytes", |_, _, a, _| {
        Ok(Value::Bytes(text(a, 0)?.clone()))
    }),
    Entry(&["Bytes"], "get", |i, _, a, loc| {
        let n = natural(a, 1, loc)?;
        let b = bytes(a, 0)?
            .bytes()
            .get(n)
            .map(|b| Value::int(usize::from(*b)));
        Ok(i.option(b))
    }),
    Entry(&["Bytes"], "empty", |_, _, _, _| {
        Ok(Value::Bytes(Text::new(Vec::new())))
    }),
    Entry(&["Bytes"], "zeroed", |i, _, a, loc| {
        let n = size(i, a, 0, 1, loc)?;
        Ok(Value::Bytes(Text::new(vec![0; n])))
    }),
    Entry(&["Bytes"], "to_string", |i, _, a, _| {
        let b = bytes(a, 0)?;
        let v = std::str::from_utf8(b.bytes())
            .ok()
            .map(|_| Value::Str(b.clone()));
        Ok(i.option(v))
    }),
    Entry(&["string"], "concat", |i, _, a, loc| {
        join_text(i, a, None, loc)
    }),
    Entry(&["string"], "join", |i, _, a, loc| {
        let sep = text(a, 1)?.clone();
        join_text(i, a, Some(&sep), loc)
    }),
    Entry(&["string"], "debug", |i, _, a, loc| {
        // A value shared many times over can print far larger than it is.
        match value::debug_within(i.program(), arg(a, 0)?, i.heap_left()) {
            Some(s) => Ok(Value::string(&s)),
            None => i.out_of_memory(loc),
        }
    }),
    Entry(&["bytes"], "concat", |i, _, a, loc| {
        join_bytes(i, a, None, loc)
    }),
    Entry(&["bytes"], "join", |i, _, a, loc| {
        let sep = bytes(a, 1)?.clone();
        join_bytes(i, a, Some(&sep), loc)
    }),
    Entry(&["bytes"], "to_hex", |_, _, a, _| {
        let mut s = String::new();
        for b in bytes(a, 0)?.bytes() {
            let _ = write!(s, "{b:02x}");
        }
        Ok(Value::string(&s))
    }),
    Entry(&["bytes"], "from_hex", |i, _, a, _| {
        let v = from_hex(text(a, 0)?.str()).map(|b| Value::Bytes(Text::new(b)));
        Ok(i.option(v))
    }),
    Entry(&["bytes"], "to_base64", |_, _, a, _| {
        Ok(Value::string(&to_base64(bytes(a, 0)?.bytes())))
    }),
    Entry(&["bytes"], "from_base64", |i, _, a, _| {
        let v = from_base64(text(a, 0)?.str()).map(|b| Value::Bytes(Text::new(b)));
        Ok(i.option(v))
    }),
];

/// Scalar values in a `String`, bytes in `Bytes`.
fn len(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    Ok(Value::int(match arg(a, 0)? {
        Value::Str(t) if t.is_ascii() => t.bytes().len(),
        Value::Str(t) => t.str().chars().count(),
        Value::Bytes(t) => t.bytes().len(),
        _ => return internal("`len` of a value that is no String or Bytes"),
    }))
}

/// The byte offset of scalar `n` of `s`, or its length past the end.
fn byte_at(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)
}

/// The scalar index of the first occurrence of `part`.
fn find(i: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let s = text(a, 0)?.str();
    let at = s
        .find(text(a, 1)?.str())
        .map(|b| Value::int(s.get(..b).map_or(0, |p| p.chars().count())));
    Ok(i.option(at))
}

/// Clamped to the value; `to` below `from` gives an empty one (SR-4). A
/// view of the same buffer.
fn slice(_: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let (from, to) = (natural(a, 1, loc)?, natural(a, 2, loc)?);
    match arg(a, 0)? {
        Value::Str(t) if t.is_ascii() => Ok(Value::Str(t.view(from, to))),
        Value::Str(t) => {
            let s = t.str();
            let start = byte_at(s, from);
            let end = byte_at(s, to.max(from));
            Ok(Value::Str(t.view(start, end)))
        }
        Value::Bytes(t) => Ok(Value::Bytes(t.view(from, to))),
        _ => internal("`slice` of a value that is no String or Bytes"),
    }
}

fn compact(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    match arg(a, 0)? {
        Value::Str(t) => Ok(Value::Str(t.compact())),
        Value::Bytes(t) => Ok(Value::Bytes(t.compact())),
        _ => internal("`compact` of a value that is no String or Bytes"),
    }
}

/// Keeps empty pieces (DOC-SPEC 13). The empty string occurs nowhere, so
/// an empty separator gives the text whole (SR-5).
fn split(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let t = text(a, 0)?;
    let (s, sep) = (t.str(), text(a, 1)?.str());
    let mut out = Vec::new();
    if sep.is_empty() {
        return Ok(Value::list(vec![Value::Str(t.clone())]));
    }
    let mut start = 0;
    for (i, _) in s.match_indices(sep) {
        out.push(Value::Str(t.view(start, i)));
        start = i + sep.len();
    }
    out.push(Value::Str(t.view(start, s.len())));
    Ok(Value::list(out))
}

/// Split at `\n`, a `\r` before it dropped, and no empty piece after a
/// final newline (SR-6).
fn lines(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let t = text(a, 0)?;
    let mut out = Vec::new();
    let mut start = 0;
    for piece in t.str().split_inclusive('\n') {
        let mut body = piece;
        if let Some(b) = body.strip_suffix('\n') {
            body = b.strip_suffix('\r').unwrap_or(b);
        }
        out.push(Value::Str(t.view(start, start + body.len())));
        start += piece.len();
    }
    Ok(Value::list(out))
}

/// Unicode white space off both ends (SR-6), as a view.
fn trim(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let t = text(a, 0)?;
    let s = t.str();
    let start = s.len() - s.trim_start().len();
    let end = s.trim_end().len().max(start);
    Ok(Value::Str(t.view(start, end)))
}

/// Every occurrence (DOC-SPEC 13); an empty `from` occurs nowhere (SR-5).
fn replace(i: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let t = text(a, 0)?;
    let (from, to) = (text(a, 1)?.str(), text(a, 2)?.str());
    if from.is_empty() {
        return Ok(Value::Str(t.clone()));
    }
    // The result's length, checked against the heap before it is made.
    let n = t.str().matches(from).count();
    let len = n
        .checked_mul(to.len())
        .and_then(|grown| grown.checked_add(t.str().len()));
    match len {
        Some(len) => i.reserve(len, 1, loc)?,
        None => return i.out_of_memory(loc),
    }
    Ok(Value::string(&t.str().replace(from, to)))
}

/// The bytes `parts` joined with `sep` make, checked against the heap
/// before they are made: a list may hold one large text many times.
fn joined_len(i: &Interp<'_>, parts: &[Value], sep: Option<&Text>, loc: Loc) -> Eval<()> {
    let mut total: usize = 0;
    for (k, p) in parts.iter().enumerate() {
        let len = match p {
            Value::Str(t) | Value::Bytes(t) => t.bytes().len(),
            _ => 0,
        };
        let gap = if k > 0 {
            sep.map_or(0, |s| s.bytes().len())
        } else {
            0
        };
        match total.checked_add(len).and_then(|t| t.checked_add(gap)) {
            Some(t) => total = t,
            None => return i.out_of_memory(loc),
        }
    }
    i.reserve(total, 1, loc)
}

fn join_text(i: &Interp<'_>, a: &[Value], sep: Option<&Text>, loc: Loc) -> Eval<Value> {
    joined_len(i, list(a, 0)?, sep, loc)?;
    let mut out = String::new();
    for (i, p) in list(a, 0)?.iter().enumerate() {
        if let (true, Some(s)) = (i > 0, sep) {
            out.push_str(s.str());
        }
        match p {
            Value::Str(t) => out.push_str(t.str()),
            _ => return internal("a `List<String>` holding a value that is no String"),
        }
    }
    Ok(Value::string(&out))
}

fn join_bytes(i: &Interp<'_>, a: &[Value], sep: Option<&Text>, loc: Loc) -> Eval<Value> {
    joined_len(i, list(a, 0)?, sep, loc)?;
    let mut out = Vec::new();
    for (i, p) in list(a, 0)?.iter().enumerate() {
        if let (true, Some(s)) = (i > 0, sep) {
            out.extend_from_slice(s.bytes());
        }
        match p {
            Value::Bytes(t) => out.extend_from_slice(t.bytes()),
            _ => return internal("a `List<Bytes>` holding a value that is no Bytes"),
        }
    }
    Ok(Value::Bytes(Text::new(out)))
}

/// Either case; `None` on an odd length or a bad digit (DOC-SPEC 13).
fn from_hex(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(2) {
        return None;
    }
    b.chunks(2)
        .map(|pair| {
            let hi = char::from(*pair.first()?).to_digit(16)?;
            let lo = char::from(*pair.get(1)?).to_digit(16)?;
            u8::try_from(hi * 16 + lo).ok()
        })
        .collect()
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The standard alphabet, padded (DOC-SPEC 13).
pub(super) fn to_base64(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (b(0) << 16) | (b(1) << 8) | b(2);
        for k in 0..4 {
            if k <= chunk.len() {
                let idx = (n >> (18 - 6 * k)) & 63;
                out.push(B64.get(idx as usize).map_or('=', |c| char::from(*c)));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Padded standard base64 only: a length that is a multiple of 4, padding
/// only at the end, unused bits zero (SR-11).
pub(super) fn from_base64(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::new();
    let groups = b.len() / 4;
    for (g, quad) in b.chunks(4).enumerate() {
        let pad = quad.iter().rev().take_while(|c| **c == b'=').count();
        if pad > 2 || (pad > 0 && g + 1 != groups) {
            return None;
        }
        let mut n: u32 = 0;
        for (k, c) in quad.iter().enumerate() {
            let v = if k >= 4 - pad {
                0
            } else {
                u32::try_from(B64.iter().position(|x| x == c)?).ok()?
            };
            n = (n << 6) | v;
        }
        let [_, x, y, z] = n.to_be_bytes();
        let unused = match pad {
            1 => n & 0xff,
            2 => n & 0xffff,
            _ => 0,
        };
        if unused != 0 {
            return None;
        }
        out.extend_from_slice([x, y, z].get(..3 - pad).unwrap_or_default());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_and_is_strict() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            let s = to_base64(data);
            assert_eq!(from_base64(&s).as_deref(), Some(data), "{s}");
        }
        assert_eq!(to_base64(b"fo"), "Zm8=");
        for bad in ["Zm8", "Zm9=Zm8=", "Zm=8", "Zm9=", "Z===", "Zm8*"] {
            assert_eq!(from_base64(bad), None, "{bad}");
        }
    }

    #[test]
    fn hex_takes_either_case() {
        assert_eq!(from_hex("0aFf"), Some(vec![10, 255]));
        assert_eq!(from_hex("0"), None);
        assert_eq!(from_hex("zz"), None);
    }
}
