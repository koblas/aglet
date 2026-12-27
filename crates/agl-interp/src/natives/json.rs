//! `std.json` and `http.json` (DOC-SPEC 13, "Time and JSON"; design note
//! 038). `encode` and `decode` run the codec lowering made for the call's
//! type argument ([`Interp::codec`]). `encode` writes straight from the
//! value with a work stack; `decode` walks the text's tree, which the
//! reader keeps at most [`jsontext::MAX_DEPTH`] deep. A decode failure is
//! an `Err(json.Error)`, never a trap.

use super::text::{from_base64, to_base64};
use super::{Entry, arg, text};
use crate::counted::Counted;
use crate::eval::{Eval, Interp, Stop, fail, internal, refine_holds};
use crate::jsontext::{self, Json};
use crate::value::{Text, Value, debug_within, float_text, sort_texts};
use crate::world;
use agl_ir::{Codec, CodecId, FloatTy, Holds, IntTy, Loc, Program, Shape};
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) const ENTRIES: &[Entry] = &[
    Entry(&["json"], "parse", |i, _, a, loc| {
        let t = text(a, 0)?.clone();
        let r = match read(i, t.str(), loc)? {
            Ok(j) => value_of(i, &j, loc)?,
            Err(e) => Err(e),
        };
        finish(i, r)
    }),
    Entry(&["json"], "encode", |i, _, a, loc| {
        let c = codec(i)?;
        let out = encode(i, c, arg(a, 0)?, loc)?;
        Ok(Value::string(&out))
    }),
    Entry(&["json"], "decode", |i, _, a, loc| {
        let c = codec(i)?;
        let t = text(a, 0)?.clone();
        let r = match read(i, t.str(), loc)? {
            Ok(j) => decode(i, c, &j, loc)?,
            Err(e) => Err(e),
        };
        finish(i, r)
    }),
    Entry(&["http"], "json", |i, _, a, loc| {
        let c = codec(i)?;
        let body = encode(i, c, arg(a, 1)?, loc)?;
        let Some(ty) = i.prog().std_type("http.Response") else {
            return internal("no `http.Response`");
        };
        let header = Value::Tuple(Arc::new(vec![
            Value::string("content-type"),
            Value::string("application/json"),
        ]));
        let fields = [
            ("status", arg(a, 0)?.clone()),
            ("headers", Value::list(vec![header])),
            ("body", Value::Bytes(Text::new(body.into_bytes()))),
        ];
        record(i.prog(), ty, &fields)
    }),
];

/// The running native's codec. Lowering made the call not built when any
/// part of its codec is.
fn codec(i: &Interp<'_>) -> Eval<CodecId> {
    match i.codec {
        Some(c) => Ok(c),
        None => internal("a JSON call with no codec"),
    }
}

/// The text's tree. The tree takes up to a [`Json`] per byte of text, so
/// that much heap must be free before it is built.
fn read(i: &Interp<'_>, text: &str, loc: Loc) -> Eval<Result<Json, DecodeError>> {
    i.reserve(text.len(), std::mem::size_of::<Json>(), loc)?;
    Ok(jsontext::parse(text).map_err(|e| DecodeError::new(e.describe(text))))
}

/// `Ok(v)`, or `Err` of the `json.Error` the failure gives.
fn finish(i: &Interp<'_>, r: Decoded) -> Eval<Value> {
    match r {
        Ok(v) => Ok(i.result(Ok(v))),
        Err(e) => {
            let e = e.into_value(i)?;
            Ok(i.result(Err(e)))
        }
    }
}

fn node(prog: &Program, c: CodecId) -> Eval<&Codec> {
    match prog.codecs.get(c as usize) {
        Some(n) => Ok(n),
        None => internal("an unknown codec"),
    }
}

fn mismatch<T>() -> Eval<T> {
    internal("a value that does not match its codec")
}

/// The field names of record type `ty`, or of variant `v` of sum `ty`.
fn names(prog: &Program, ty: u32, v: Option<u32>) -> Eval<&[String]> {
    match (prog.types.get(ty as usize).map(|t| &t.shape), v) {
        (Some(Shape::Record(fs)), None) => Ok(fs),
        (Some(Shape::Sum(vs)), Some(v)) => match vs.get(v as usize) {
            Some(v) => Ok(&v.fields),
            None => internal("an unknown variant"),
        },
        _ => internal("a codec of a type with no fields"),
    }
}

/// A record of type `ty` from its fields by name.
fn record(prog: &Program, ty: u32, fields: &[(&str, Value)]) -> Eval<Value> {
    let mut out = Vec::new();
    for n in names(prog, ty, None)? {
        match fields.iter().find(|(f, _)| f == n) {
            Some((_, v)) => out.push(v.clone()),
            None => return internal("a std record built with a field missing"),
        }
    }
    Ok(Value::data(ty, None, out))
}

// ---- encode ----

enum Piece<'v> {
    Value(&'v Value, CodecId),
    Text(&'static str),
    /// An object's key, quoted.
    Key(&'v str),
    /// Where an entry of a table starts, or its key or itself ends.
    Mark,
    /// This many entries of a table are written ([`sort_texts`]).
    Sort(usize),
}

/// Pushes one member of an object made of a `Map`, to pop in order.
fn push_member<'v>(work: &mut Vec<Piece<'v>>, k: &'v str, v: Piece<'v>) {
    work.extend([Piece::Mark, v, Piece::Text(":")]);
    work.extend([Piece::Mark, Piece::Key(k), Piece::Mark]);
}

/// `value` as compact JSON (DOC-SPEC 13, "Text formats").
fn encode(i: &Interp<'_>, c: CodecId, value: &Value, loc: Loc) -> Eval<String> {
    let prog = i.prog();
    let mut out = String::new();
    let mut checked = 1024;
    let mut work = vec![Piece::Value(value, c)];
    let mut marks = Vec::new();
    while let Some(p) = work.pop() {
        // The text and the work stack both grow with the value.
        let held = out
            .len()
            .saturating_add(work.capacity().saturating_mul(size_of::<Piece>()));
        if held >= checked {
            i.reserve(held, 1, loc)?;
            checked = held.saturating_mul(2);
        }
        let (v, c) = match p {
            Piece::Text(t) => {
                out.push_str(t);
                continue;
            }
            Piece::Key(k) => {
                jsontext::write_str(k, &mut out);
                continue;
            }
            Piece::Mark => {
                marks.push(out.len());
                continue;
            }
            Piece::Sort(n) => {
                sort_texts(&mut out, &mut marks, n, ",");
                continue;
            }
            Piece::Value(v, c) => (v, c),
        };
        match (node(prog, c)?, v) {
            (Codec::Unit, Value::Unit) => out.push_str("[]"),
            (Codec::Bool, Value::Bool(b)) => out.push_str(if *b { "true" } else { "false" }),
            (Codec::Int(_), Value::Int(n, _)) | (Codec::Duration, Value::Duration(n)) => {
                out.push_str(&n.to_string());
            }
            (Codec::Float(_), Value::Float(f, ty)) => write_float(*f, *ty, &mut out),
            (Codec::Str, Value::Str(t)) => jsontext::write_str(t.str(), &mut out),
            (Codec::Char, Value::Char(c)) => {
                jsontext::write_str(c.encode_utf8(&mut [0; 4]), &mut out);
            }
            (Codec::Bytes, Value::Bytes(t)) => jsontext::write_str(&to_base64(t.bytes()), &mut out),
            (Codec::Instant, Value::Instant(n)) => {
                jsontext::write_str(&world::to_rfc3339(*n), &mut out);
            }
            (Codec::List(x), Value::List(xs)) => {
                array(&mut work, &mut out, xs.iter().map(|v| Piece::Value(v, *x)));
            }
            (Codec::Set(x), Value::Set(xs)) => {
                out.push('[');
                work.push(Piece::Text("]"));
                work.push(Piece::Sort(xs.len()));
                for v in xs.iter() {
                    work.extend([Piece::Mark, Piece::Mark, Piece::Value(v, *x), Piece::Mark]);
                }
            }
            (Codec::Tuple(cs), Value::Tuple(xs)) if cs.len() == xs.len() => {
                array(
                    &mut work,
                    &mut out,
                    xs.iter().zip(cs).map(|(v, c)| Piece::Value(v, *c)),
                );
            }
            (
                Codec::Map {
                    key, value, object, ..
                },
                Value::Map(es),
            ) => {
                if *object {
                    out.push('{');
                    work.push(Piece::Text("}"));
                    work.push(Piece::Sort(es.len()));
                    for (k, v) in es.iter() {
                        let Some(k) = key_text(prog, *key, k) else {
                            return mismatch();
                        };
                        push_member(&mut work, k, Piece::Value(v, *value));
                    }
                } else {
                    out.push('[');
                    work.push(Piece::Text("]"));
                    work.push(Piece::Sort(es.len()));
                    for (k, v) in es.iter() {
                        work.extend([Piece::Mark, Piece::Text("]"), Piece::Value(v, *value)]);
                        work.extend([Piece::Text(","), Piece::Mark, Piece::Value(k, *key)]);
                        work.extend([Piece::Text("["), Piece::Mark]);
                    }
                }
            }
            (Codec::Option { some, wrap }, Value::Data(d)) if d.ty == prog.prelude.option => {
                match (d.variant, d.fields.first()) {
                    (Some(0), Some(x)) if *wrap => {
                        out.push('[');
                        work.push(Piece::Text("]"));
                        work.push(Piece::Value(x, *some));
                    }
                    (Some(0), Some(x)) => work.push(Piece::Value(x, *some)),
                    (Some(1), None) => out.push_str("null"),
                    _ => return mismatch(),
                }
            }
            (Codec::Newtype { inner, .. }, Value::Data(d)) => match d.fields.first() {
                Some(x) => work.push(Piece::Value(x, *inner)),
                None => return mismatch(),
            },
            (Codec::Refine { base, .. }, v) => work.push(Piece::Value(v, *base)),
            (Codec::Value, Value::Data(d)) => {
                let name = match prog.types.get(d.ty as usize).map(|t| &t.shape) {
                    Some(Shape::Sum(vs)) => d
                        .variant
                        .and_then(|v| vs.get(v as usize))
                        .map(|v| v.name.as_str()),
                    _ => None,
                };
                match (name, d.fields.first()) {
                    (Some("Null"), None) => out.push_str("null"),
                    (Some("Boolean"), Some(Value::Bool(b))) => {
                        out.push_str(if *b { "true" } else { "false" });
                    }
                    (Some("Number"), Some(Value::Float(f, ty))) => write_float(*f, *ty, &mut out),
                    (Some("Text"), Some(Value::Str(t))) => jsontext::write_str(t.str(), &mut out),
                    (Some("Array"), Some(Value::List(xs))) => {
                        array(&mut work, &mut out, xs.iter().map(|v| Piece::Value(v, c)));
                    }
                    (Some("Object"), Some(Value::Map(es))) => {
                        out.push('{');
                        work.push(Piece::Text("}"));
                        work.push(Piece::Sort(es.len()));
                        for (k, v) in es.iter() {
                            let Value::Str(k) = k else {
                                return mismatch();
                            };
                            push_member(&mut work, k.str(), Piece::Value(v, c));
                        }
                    }
                    _ => return mismatch(),
                }
            }
            (Codec::Record { ty, fields, .. }, Value::Data(d)) if d.ty == *ty => {
                let ns = names(prog, *ty, None)?;
                if ns.len() != fields.len() || d.fields.len() != fields.len() {
                    return mismatch();
                }
                let members = ns
                    .iter()
                    .zip(d.fields.iter().zip(fields))
                    .map(|(n, (v, c))| (n.as_str(), Piece::Value(v, *c)))
                    .collect();
                object_of(&mut work, &mut out, members);
            }
            (Codec::Sum { ty, variants, .. }, Value::Data(d)) if d.ty == *ty => {
                let (Some(v), Some(Shape::Sum(vs))) =
                    (d.variant, prog.types.get(*ty as usize).map(|t| &t.shape))
                else {
                    return mismatch();
                };
                let (Some(info), Some(cs)) = (vs.get(v as usize), variants.get(v as usize)) else {
                    return mismatch();
                };
                if info.fields.len() != cs.len() || d.fields.len() != cs.len() {
                    return mismatch();
                }
                out.push_str("{\"tag\":");
                jsontext::write_str(&info.name, &mut out);
                work.push(Piece::Text("}"));
                for ((n, v), c) in info.fields.iter().zip(&d.fields).zip(cs).rev() {
                    work.push(Piece::Value(v, *c));
                    work.push(Piece::Text(":"));
                    work.push(Piece::Key(n));
                    work.push(Piece::Text(","));
                }
            }
            _ => return mismatch(),
        }
    }
    i.reserve(out.len(), 1, loc)?;
    Ok(out)
}

/// `f` as a JSON number, or as `"NaN"`, `"Infinity"` or `"-Infinity"`
/// (DOC-SPEC 13, the numeric types; decision JS-4).
fn write_float(f: f64, ty: FloatTy, out: &mut String) {
    match f {
        _ if f.is_nan() => out.push_str("\"NaN\""),
        f64::INFINITY => out.push_str("\"Infinity\""),
        f64::NEG_INFINITY => out.push_str("\"-Infinity\""),
        f => out.push_str(&float_text(f, ty)),
    }
}

/// The text of object key `k`, a `String` under newtypes and refinements
/// (decision JS-10).
fn key_text<'v>(prog: &Program, c: CodecId, k: &'v Value) -> Option<&'v str> {
    let (mut c, mut k) = (c, k);
    for _ in 0..prog.codecs.len() {
        match (prog.codecs.get(c as usize)?, k) {
            (Codec::Str, Value::Str(s)) => return Some(s.str()),
            (Codec::Refine { base, .. }, _) => c = *base,
            (Codec::Newtype { inner, .. }, Value::Data(d)) => {
                c = *inner;
                k = d.fields.first()?;
            }
            _ => return None,
        }
    }
    None
}

/// Opens an array of `items`, closing it after them.
fn array<'v>(
    work: &mut Vec<Piece<'v>>,
    out: &mut String,
    items: impl DoubleEndedIterator<Item = Piece<'v>> + ExactSizeIterator,
) {
    out.push('[');
    work.push(Piece::Text("]"));
    for (n, p) in items.enumerate().rev() {
        work.push(p);
        if n > 0 {
            work.push(Piece::Text(","));
        }
    }
}

/// Opens an object of `members`, closing it after them.
fn object_of<'v>(work: &mut Vec<Piece<'v>>, out: &mut String, members: Vec<(&'v str, Piece<'v>)>) {
    out.push('{');
    work.push(Piece::Text("}"));
    for (n, (k, p)) in members.into_iter().enumerate().rev() {
        work.push(p);
        work.push(Piece::Text(":"));
        work.push(Piece::Key(k));
        if n > 0 {
            work.push(Piece::Text(","));
        }
    }
}

// ---- decode ----

/// One step of a JSON Pointer (RFC 6901).
enum Seg {
    Key(String),
    Index(usize),
}

/// Why a text does not decode (decision JS-8): what, and where, the path
/// innermost first while it is built.
pub(crate) struct DecodeError {
    message: String,
    path: Vec<Seg>,
}

impl DecodeError {
    fn new(message: String) -> DecodeError {
        DecodeError {
            message,
            path: Vec::new(),
        }
    }

    fn at(mut self, s: Seg) -> DecodeError {
        self.path.push(s);
        self
    }

    /// The `json.Error` value.
    fn into_value(self, i: &Interp<'_>) -> Eval<Value> {
        let mut path = String::new();
        for s in self.path.iter().rev() {
            path.push('/');
            match s {
                Seg::Key(k) => path.push_str(&k.replace('~', "~0").replace('/', "~1")),
                Seg::Index(n) => path.push_str(&n.to_string()),
            }
        }
        let Some(ty) = i.prog().std_type("json.Error") else {
            return internal("no `json.Error`");
        };
        record(
            i.prog(),
            ty,
            &[
                ("message", Value::string(&self.message)),
                ("path", Value::string(&path)),
            ],
        )
    }
}

type Decoded = Result<Value, DecodeError>;

/// What `j` is, for a message: an array with its length.
fn kind(j: &Json) -> String {
    match j {
        Json::Null => "null".into(),
        Json::Bool(_) => "a boolean".into(),
        Json::Num(_) => "a number".into(),
        Json::Str(_) => "a string".into(),
        Json::Arr(xs) if xs.is_empty() => "an empty array".into(),
        Json::Arr(xs) if xs.len() == 1 => "an array of 1 item".into(),
        Json::Arr(xs) => format!("an array of {} items", xs.len()),
        Json::Obj(_) => "an object".into(),
    }
}

fn wrong_kind(what: &str, j: &Json) -> DecodeError {
    DecodeError::new(format!("expected {what}, found {}", kind(j)))
}

fn expected(what: &str, j: &Json) -> Decoded {
    Err(wrong_kind(what, j))
}

/// Number text for a message, cut to 40 characters.
fn shown(text: &str) -> String {
    match text.char_indices().nth(40) {
        Some((at, _)) => format!("{}…", text.get(..at).unwrap_or(text)),
        None => text.to_string(),
    }
}

/// The value of JSON number text when it is a whole number (decision
/// JS-7): `Err(())` when it is not whole, `Ok(None)` when it is past 39
/// digits. Exact: no detour through a float.
pub(crate) fn whole(text: &str) -> Result<Option<i128>, ()> {
    let (neg, rest) = match text.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, text),
    };
    let (mant, exp) = match rest.find(['e', 'E']) {
        Some(at) => (
            rest.get(..at).unwrap_or(""),
            rest.get(at + 1..).unwrap_or(""),
        ),
        None => (rest, "0"),
    };
    let (int, frac) = mant.split_once('.').unwrap_or((mant, ""));
    // The exponent saturates: past ±10^18 only its sign matters.
    let (eneg, edigits) = match exp.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, exp.strip_prefix('+').unwrap_or(exp)),
    };
    let mut e: i64 = 0;
    for c in edigits.bytes() {
        e = e.saturating_mul(10).saturating_add(i64::from(c - b'0'));
    }
    if eneg {
        e = -e;
    }
    let digits: Vec<u8> = int.bytes().chain(frac.bytes()).collect();
    let start = digits
        .iter()
        .position(|&d| d != b'0')
        .unwrap_or(digits.len());
    let mut sig = digits.get(start..).unwrap_or_default();
    let mut scale = e.saturating_sub(i64::try_from(frac.len()).unwrap_or(i64::MAX));
    while let Some((&b'0', head)) = sig.split_last() {
        sig = head;
        scale = scale.saturating_add(1);
    }
    if sig.is_empty() {
        return Ok(Some(0));
    }
    if scale < 0 {
        return Err(());
    }
    if i64::try_from(sig.len())
        .unwrap_or(i64::MAX)
        .saturating_add(scale)
        > 39
    {
        return Ok(None);
    }
    let mut n: i128 = 0;
    for &d in sig {
        n = match n
            .checked_mul(10)
            .and_then(|n| n.checked_add(i128::from(d - b'0')))
        {
            Some(n) => n,
            None => return Ok(None),
        };
    }
    for _ in 0..scale {
        n = match n.checked_mul(10) {
            Some(n) => n,
            None => return Ok(None),
        };
    }
    Ok(Some(if neg { -n } else { n }))
}

/// A whole number of type `ty` (its name for the message), in `range`.
fn int_of(text: &str, name: &str, range: (i128, i128)) -> Result<i128, DecodeError> {
    match whole(text) {
        Err(()) => Err(DecodeError::new(format!(
            "{} is not a whole number",
            shown(text)
        ))),
        Ok(Some(n)) if n >= range.0 && n <= range.1 => Ok(n),
        Ok(_) => Err(DecodeError::new(format!(
            "{} is out of range for `{name}`",
            shown(text)
        ))),
    }
}

fn float_of(text: &str, ty: FloatTy) -> Result<f64, DecodeError> {
    let (f, name) = match ty {
        FloatTy::Float => (text.parse::<f64>().ok(), "Float"),
        FloatTy::Float32 => (text.parse::<f32>().ok().map(f64::from), "Float32"),
    };
    match f {
        Some(f) if f.is_finite() => Ok(f),
        _ => Err(DecodeError::new(format!(
            "{} is out of range for `{name}`",
            shown(text)
        ))),
    }
}

/// `json` as a value of codec `c`.
fn decode(i: &mut Interp<'_>, c: CodecId, json: &Json, loc: Loc) -> Eval<Decoded> {
    let prog = i.prog();
    let v = match (node(prog, c)?, json) {
        (Codec::Value, j) => return value_of(i, j, loc),
        (Codec::Unit, Json::Arr(xs)) if xs.is_empty() => Value::Unit,
        (Codec::Unit, j) => return Ok(expected("an empty array", j)),
        (Codec::Bool, Json::Bool(b)) => Value::Bool(*b),
        (Codec::Bool, j) => return Ok(expected("a boolean", j)),
        (Codec::Char, Json::Str(s)) => {
            let mut cs = s.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) => Value::Char(c),
                _ => {
                    return Ok(Err(DecodeError::new(
                        "expected a string of one character".into(),
                    )));
                }
            }
        }
        (Codec::Char, j) => return Ok(expected("a string of one character", j)),
        (Codec::Int(ty), Json::Num(t)) => match int_of(t, ty.name(), ty.range()) {
            Ok(n) => Value::Int(n, *ty),
            Err(e) => return Ok(Err(e)),
        },
        (Codec::Int(_), j) => return Ok(expected("a number", j)),
        (Codec::Duration, Json::Num(t)) => match int_of(t, "Duration", IntTy::Int.range()) {
            Ok(n) => Value::Duration(n),
            Err(e) => return Ok(Err(e)),
        },
        (Codec::Duration, j) => return Ok(expected("a number", j)),
        (Codec::Float(ty), Json::Num(t)) => match float_of(t, *ty) {
            Ok(f) => Value::Float(f, *ty),
            Err(e) => return Ok(Err(e)),
        },
        (Codec::Float(ty), Json::Str(s)) => match s.as_str() {
            "NaN" => Value::Float(f64::NAN, *ty),
            "Infinity" => Value::Float(f64::INFINITY, *ty),
            "-Infinity" => Value::Float(f64::NEG_INFINITY, *ty),
            _ => {
                return Ok(Err(DecodeError::new(
                    "expected a number, or \"NaN\", \"Infinity\" or \"-Infinity\"".into(),
                )));
            }
        },
        (Codec::Float(_), j) => return Ok(expected("a number", j)),
        (Codec::Str, Json::Str(s)) => {
            i.reserve(s.len(), 1, loc)?;
            Value::string(s)
        }
        (Codec::Str, j) => return Ok(expected("a string", j)),
        (Codec::Bytes, Json::Str(s)) => match from_base64(s) {
            Some(b) => Value::Bytes(Text::new(b)),
            None => return Ok(Err(DecodeError::new("expected base64 text".into()))),
        },
        (Codec::Bytes, j) => return Ok(expected("a string", j)),
        (Codec::Instant, Json::Str(s)) => {
            match world::parse_rfc3339(s).filter(|n| i64::try_from(*n).is_ok()) {
                Some(n) => Value::Instant(n),
                None => return Ok(Err(DecodeError::new("expected RFC 3339 text".into()))),
            }
        }
        (Codec::Instant, j) => return Ok(expected("a string", j)),
        (Codec::List(x), Json::Arr(js)) => {
            let x = *x;
            match items(i, js.iter().map(|j| (x, j)), loc)? {
                Ok(xs) => Value::list(xs),
                Err(e) => return Ok(Err(e)),
            }
        }
        (Codec::Tuple(cs), Json::Arr(js)) if cs.len() == js.len() => {
            match items(i, cs.iter().copied().zip(js), loc)? {
                Ok(xs) => Value::Tuple(Arc::new(xs)),
                Err(e) => return Ok(Err(e)),
            }
        }
        (Codec::Tuple(cs), j) => {
            return Ok(expected(&format!("an array of {} items", cs.len()), j));
        }
        (Codec::List(_) | Codec::Set(_), j) if !matches!(j, Json::Arr(_)) => {
            return Ok(expected("an array", j));
        }
        (Codec::Set(item), Json::Arr(js)) => {
            let item = *item;
            let xs = match items(i, js.iter().map(|j| (item, j)), loc)? {
                Ok(xs) => xs,
                Err(e) => return Ok(Err(e)),
            };
            match i.keys().distinct(xs) {
                Ok(xs) => Value::Set(Counted::new(xs)),
                Err(at) => {
                    return Ok(Err(
                        DecodeError::new("duplicate item".into()).at(Seg::Index(at))
                    ));
                }
            }
        }
        (Codec::Map { key, value, object }, j) => {
            let (key, value, object) = (*key, *value, *object);
            match map(i, key, value, object, j, loc)? {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            }
        }
        (Codec::Option { some, wrap }, j) => {
            let (some, wrap) = (*some, *wrap);
            let none = i.option(None);
            match (j, wrap) {
                (Json::Null, _) => none,
                (Json::Arr(xs), true) if xs.len() == 1 => match xs.first() {
                    Some(x) => match decode(i, some, x, loc)? {
                        Ok(v) => i.option(Some(v)),
                        Err(e) => return Ok(Err(e.at(Seg::Index(0)))),
                    },
                    None => return mismatch(),
                },
                (j, true) => return Ok(expected("null or an array of 1 item", j)),
                (j, false) => match decode(i, some, j, loc)? {
                    Ok(v) => i.option(Some(v)),
                    Err(e) => return Ok(Err(e)),
                },
            }
        }
        (Codec::Newtype { ty, targs, inner }, j) => {
            let (ty, targs, inner) = (*ty, *targs, *inner);
            match decode(i, inner, j, loc)? {
                Ok(v) => Value::built(ty, targs, None, vec![v]),
                Err(e) => return Ok(Err(e)),
            }
        }
        (Codec::Refine { name, base, check }, j) => {
            let v = match decode(i, *base, j, loc)? {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            };
            if !refine_holds(check, &v) {
                let shown = debug_within(i.prog(), &v, 60).unwrap_or_else(|| "the value".into());
                return Ok(Err(DecodeError::new(format!("{shown} is not a {name}"))));
            }
            v
        }
        (
            Codec::Record {
                ty,
                targs,
                fields,
                holds,
            },
            Json::Obj(ms),
        ) => {
            let ns = names(prog, *ty, None)?;
            let fs = match members(i, ns, fields, ms, loc)? {
                Ok(fs) => fs,
                Err(e) => return Ok(Err(e)),
            };
            if let Some(h) = holds
                && !i.holds(h, &fs, loc)?
            {
                return Ok(Err(false_invariant(prog, h, ns, &fs)));
            }
            Value::built(*ty, *targs, None, fs)
        }
        (
            Codec::Sum {
                ty,
                targs,
                variants,
            },
            Json::Obj(ms),
        ) => {
            let (ty, targs) = (*ty, *targs);
            let Some(Shape::Sum(vs)) = prog.types.get(ty as usize).map(|t| &t.shape) else {
                return mismatch();
            };
            let tag = ms.iter().find(|(k, _)| k == "tag").map(|(_, j)| j);
            let name = match tag {
                Some(Json::Str(s)) => s,
                Some(j) => return Ok(Err(wrong_kind("a string", j).at(Seg::Key("tag".into())))),
                None => return Ok(Err(DecodeError::new("missing field \"tag\"".into()))),
            };
            let Some(v) = vs.iter().position(|v| &v.name == name) else {
                let mut q = String::new();
                jsontext::write_str(name, &mut q);
                return Ok(Err(
                    DecodeError::new(format!("unknown tag {q}")).at(Seg::Key("tag".into()))
                ));
            };
            let (Some(info), Some(cs)) = (vs.get(v), variants.get(v)) else {
                return mismatch();
            };
            let variant = u32::try_from(v).unwrap_or(u32::MAX);
            match members(i, &info.fields, cs, ms, loc)? {
                Ok(fs) => Value::built(ty, targs, Some(variant), fs),
                Err(e) => return Ok(Err(e)),
            }
        }
        (Codec::Record { .. } | Codec::Sum { .. }, j) => return Ok(expected("an object", j)),
        (Codec::Unsupported(why), _) => {
            return fail(Stop::Unsupported(why.clone()), loc);
        }
        // `Json` excludes error unions (E0253).
        (Codec::Union(_), _) => return internal("a JSON codec of an error union"),
        (Codec::TreeSet { .. } | Codec::TreeMap { .. }, _) => {
            return internal("a JSON codec of a sorted type");
        }
        (Codec::List(_) | Codec::Set(_), _) => return mismatch(),
    };
    Ok(Ok(v))
}

/// The error of a decoded record with fields `names`, whose values `fields`
/// make its invariant `h` false (design 937).
fn false_invariant(prog: &Program, h: &Holds, names: &[String], fields: &[Value]) -> DecodeError {
    let shown: Vec<String> = (names.iter().zip(fields))
        .map(|(n, v)| {
            let v = debug_within(prog, v, 60).unwrap_or_else(|| "the value".into());
            format!("{n} = {v}")
        })
        .collect();
    let mut message = shown.join(", ");
    message.push_str(&h.broken());
    DecodeError::new(message)
}

/// Each `(codec, json)` decoded in order, the path naming the index.
fn items<'j>(
    i: &mut Interp<'_>,
    js: impl Iterator<Item = (CodecId, &'j Json)>,
    loc: Loc,
) -> Eval<Result<Vec<Value>, DecodeError>> {
    let mut out = Vec::new();
    for (n, (c, j)) in js.enumerate() {
        i.room_for_one(&out, loc)?;
        match decode(i, c, j, loc)? {
            Ok(v) => out.push(v),
            Err(e) => return Ok(Err(e.at(Seg::Index(n)))),
        }
    }
    Ok(Ok(out))
}

/// The fields `names` of an object, each by its codec, in declaration
/// order. A missing `Option` field is `None`; other members are ignored
/// (decision JS-6).
fn members(
    i: &mut Interp<'_>,
    names: &[String],
    codecs: &[CodecId],
    ms: &[(String, Json)],
    loc: Loc,
) -> Eval<Fields> {
    let by_key: HashMap<&str, &Json> = ms.iter().map(|(k, j)| (k.as_str(), j)).collect();
    let mut out = Vec::with_capacity(names.len());
    for (n, &c) in names.iter().zip(codecs) {
        match by_key.get(n.as_str()) {
            Some(j) => match decode(i, c, j, loc)? {
                Ok(v) => out.push(v),
                Err(e) => return Ok(Err(e.at(Seg::Key(n.clone())))),
            },
            None if matches!(node(i.prog(), c)?, Codec::Option { .. }) => {
                out.push(i.option(None));
            }
            None => {
                let mut q = String::new();
                jsontext::write_str(n, &mut q);
                return Ok(Err(DecodeError::new(format!("missing field {q}"))));
            }
        }
    }
    Ok(Ok(out))
}

type Fields = Result<Vec<Value>, DecodeError>;

/// A `Map` from an object (`object`) or an array of pairs.
fn map(
    i: &mut Interp<'_>,
    key: CodecId,
    value: CodecId,
    object: bool,
    j: &Json,
    loc: Loc,
) -> Eval<Decoded> {
    let mut es: Vec<(Value, Value)> = Vec::new();
    match (object, j) {
        (true, Json::Obj(ms)) => {
            for (k, vj) in ms {
                i.room_for_one(&es, loc)?;
                let seg = || Seg::Key(k.clone());
                let kv = match decode(i, key, &Json::Str(k.clone()), loc)? {
                    Ok(v) => v,
                    Err(e) => return Ok(Err(e.at(seg()))),
                };
                match decode(i, value, vj, loc)? {
                    Ok(v) => es.push((kv, v)),
                    Err(e) => return Ok(Err(e.at(seg()))),
                }
            }
        }
        (false, Json::Arr(ps)) => {
            for (n, p) in ps.iter().enumerate() {
                i.room_for_one(&es, loc)?;
                let (Json::Arr(kv), 2) = (p, pair_len(p)) else {
                    return Ok(expected("an array of 2 items", p).map_err(|e| e.at(Seg::Index(n))));
                };
                let (Some(kj), Some(vj)) = (kv.first(), kv.get(1)) else {
                    return mismatch();
                };
                let kv = match decode(i, key, kj, loc)? {
                    Ok(v) => v,
                    Err(e) => return Ok(Err(e.at(Seg::Index(0)).at(Seg::Index(n)))),
                };
                match decode(i, value, vj, loc)? {
                    Ok(v) => es.push((kv, v)),
                    Err(e) => return Ok(Err(e.at(Seg::Index(1)).at(Seg::Index(n)))),
                }
            }
        }
        (true, j) => return Ok(expected("an object", j)),
        (false, j) => return Ok(expected("an array of pairs", j)),
    }
    match i.keys().distinct(es) {
        Ok(es) => Ok(Ok(Value::Map(Counted::new(es)))),
        // Two keys are equal: the path of the later (decision JS-5).
        Err(at) => {
            let seg = match j {
                Json::Obj(ms) => match ms.get(at) {
                    Some((k, _)) => Seg::Key(k.clone()),
                    None => Seg::Index(at),
                },
                _ => Seg::Index(at),
            };
            Ok(Err(DecodeError::new("duplicate key".into()).at(seg)))
        }
    }
}

/// The length of `p` when it is an array, else 0.
fn pair_len(p: &Json) -> usize {
    match p {
        Json::Arr(xs) => xs.len(),
        _ => 0,
    }
}

// ---- parse ----

/// `json` as a `json.Value`: numbers as `Float`, objects as `Map`s.
fn value_of(i: &mut Interp<'_>, json: &Json, loc: Loc) -> Eval<Decoded> {
    let Some(ty) = i.prog().std_type("json.Value") else {
        return internal("no `json.Value`");
    };
    let prog = i.prog();
    let variant = |name: &str| -> Eval<u32> {
        match prog.types.get(ty as usize).map(|t| &t.shape) {
            Some(Shape::Sum(vs)) => match vs.iter().position(|v| v.name == name) {
                Some(n) => Ok(u32::try_from(n).unwrap_or(u32::MAX)),
                None => internal("a `json.Value` variant missing"),
            },
            _ => internal("`json.Value` is no sum"),
        }
    };
    let (name, fields) = match json {
        Json::Null => ("Null", Vec::new()),
        Json::Bool(b) => ("Boolean", vec![Value::Bool(*b)]),
        Json::Num(t) => match float_of(t, FloatTy::Float) {
            Ok(f) => ("Number", vec![Value::Float(f, FloatTy::Float)]),
            Err(e) => return Ok(Err(e)),
        },
        Json::Str(s) => {
            i.reserve(s.len(), 1, loc)?;
            ("Text", vec![Value::string(s)])
        }
        Json::Arr(js) => {
            let mut out = Vec::new();
            for (n, j) in js.iter().enumerate() {
                i.room_for_one(&out, loc)?;
                match value_of(i, j, loc)? {
                    Ok(v) => out.push(v),
                    Err(e) => return Ok(Err(e.at(Seg::Index(n)))),
                }
            }
            ("Array", vec![Value::list(out)])
        }
        Json::Obj(ms) => {
            let mut out = Vec::new();
            for (k, j) in ms {
                i.room_for_one(&out, loc)?;
                match value_of(i, j, loc)? {
                    Ok(v) => out.push((Value::string(k), v)),
                    Err(e) => return Ok(Err(e.at(Seg::Key(k.clone())))),
                }
            }
            let es = i.keys().table(out);
            ("Object", vec![Value::Map(Counted::new(es))])
        }
    };
    let v = variant(name)?;
    Ok(Ok(Value::data(ty, Some(v), fields)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_numbers_come_from_the_text() {
        assert_eq!(whole("9007199254740993"), Ok(Some(9_007_199_254_740_993)));
        assert_eq!(whole("-0"), Ok(Some(0)));
        assert_eq!(whole("1e2"), Ok(Some(100)));
        assert_eq!(whole("100.0"), Ok(Some(100)));
        assert_eq!(whole("12300e-2"), Ok(Some(123)));
        assert_eq!(whole("0e999999999999999999999"), Ok(Some(0)));
        assert_eq!(whole("1.5"), Err(()));
        assert_eq!(whole("1e-99999999999999999999"), Err(()));
        assert_eq!(whole("1e999999999999999999999"), Ok(None));
        assert_eq!(whole("1e39"), Ok(None));
        assert_eq!(whole("1e38"), Ok(Some(10i128.pow(38))));
    }
}
