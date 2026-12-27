//! `Char` members, `String.chars` and `string.from_chars` (DOC-SPEC 13,
//! "Numbers and text"; design 1005). The classes are Rust's.

use super::{Entry, arg, int_arg, list, text, wrong};
use crate::eval::{Eval, Interp};
use crate::value::Value;
use agl_ir::Loc;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(&["String"], "chars", |_, _, a, _| {
        let s = text(a, 0)?.str();
        Ok(Value::list(s.chars().map(Value::Char).collect()))
    }),
    Entry(&["string"], "from_chars", from_chars),
    Entry(&["Char"], "of", |i, _, a, _| {
        let (n, _) = int_arg(a, 0)?;
        let c = u32::try_from(n).ok().and_then(char::from_u32);
        Ok(i.option(c.map(Value::Char)))
    }),
    Entry(&["Char"], "is_alphabetic", |_, _, a, _| {
        is(a, char::is_alphabetic)
    }),
    Entry(&["Char"], "is_numeric", |_, _, a, _| {
        is(a, char::is_numeric)
    }),
    Entry(&["Char"], "is_alphanumeric", |_, _, a, _| {
        is(a, char::is_alphanumeric)
    }),
    Entry(&["Char"], "is_whitespace", |_, _, a, _| {
        is(a, char::is_whitespace)
    }),
    Entry(&["Char"], "is_uppercase", |_, _, a, _| {
        is(a, char::is_uppercase)
    }),
    Entry(&["Char"], "is_lowercase", |_, _, a, _| {
        is(a, char::is_lowercase)
    }),
    Entry(&["Char"], "is_ascii_digit", |_, _, a, _| {
        is(a, |c| c.is_ascii_digit())
    }),
    Entry(&["Char"], "is_ascii_alphabetic", |_, _, a, _| {
        is(a, |c| c.is_ascii_alphabetic())
    }),
    Entry(&["Char"], "is_ascii_alphanumeric", |_, _, a, _| {
        is(a, |c| c.is_ascii_alphanumeric())
    }),
    Entry(&["Char"], "to_digit", |i, _, a, _| {
        let c = char_arg(a, 0)?;
        let (radix, _) = int_arg(a, 1)?;
        // Rust's `to_digit` panics on a radix outside these.
        let digit = u32::try_from(radix)
            .ok()
            .filter(|r| (2..=36).contains(r))
            .and_then(|r| c.to_digit(r));
        Ok(i.option(digit.map(|d| Value::int(d as usize))))
    }),
    Entry(&["Char"], "upper", |_, _, a, _| {
        Ok(Value::string(
            &char_arg(a, 0)?.to_uppercase().collect::<String>(),
        ))
    }),
    Entry(&["Char"], "lower", |_, _, a, _| {
        Ok(Value::string(
            &char_arg(a, 0)?.to_lowercase().collect::<String>(),
        ))
    }),
];

fn char_arg(args: &[Value], i: usize) -> Eval<char> {
    match arg(args, i)? {
        Value::Char(c) => Ok(*c),
        _ => wrong(),
    }
}

/// Whether the receiver is of a class.
fn is(args: &[Value], class: impl Fn(char) -> bool) -> Eval<Value> {
    Ok(Value::Bool(class(char_arg(args, 0)?)))
}

fn from_chars(i: &mut Interp<'_>, _: &str, args: &mut [Value], loc: Loc) -> Eval<Value> {
    let mut out = String::new();
    for c in list(args, 0)?.iter() {
        match c {
            Value::Char(c) => out.push(*c),
            _ => return wrong(),
        }
    }
    i.reserve(out.len(), 1, loc)?;
    Ok(Value::string(&out))
}
