//! Run-time values (design note 028): acyclic trees (INV-6) whose shared
//! parts are reference counted. A write goes through `Rc::make_mut`, so a
//! copy never sees a change made through another.

use agl_ir::{FloatTy, IntTy, Program, Shape, TypeId};
use std::cmp::Ordering;
use std::fmt::Write;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub(crate) enum Value {
    Unit,
    Bool(bool),
    Int(i128, IntTy),
    Float(f64, FloatTy),
    Str(Rc<str>),
    Tuple(Rc<Vec<Value>>),
    List(Rc<Vec<Value>>),
    Data(Rc<Data>),
    /// The test handle `t`.
    Test,
}

/// A record, newtype or variant value.
#[derive(Clone, Debug)]
pub(crate) struct Data {
    pub(crate) ty: TypeId,
    pub(crate) variant: Option<u32>,
    pub(crate) fields: Vec<Value>,
}

/// Dropping a value walks it with a worklist: a value nested a million
/// deep would otherwise overflow the host stack in the default drop.
impl Drop for Value {
    fn drop(&mut self) {
        let mut work = Vec::new();
        take_children(self, &mut work);
        while let Some(mut v) = work.pop() {
            take_children(&mut v, &mut work);
        }
    }
}

/// Moves the children of `v` onto `work` when `v` holds the only
/// reference to them; a shared child is left for its last owner.
fn take_children(v: &mut Value, work: &mut Vec<Value>) {
    match v {
        Value::Tuple(items) | Value::List(items) => {
            if let Some(items) = Rc::get_mut(items) {
                work.append(items);
            }
        }
        Value::Data(d) => {
            if let Some(d) = Rc::get_mut(d) {
                work.append(&mut d.fields);
            }
        }
        _ => {}
    }
}

impl Value {
    pub(crate) fn data(ty: TypeId, variant: Option<u32>, fields: Vec<Value>) -> Value {
        Value::Data(Rc::new(Data {
            ty,
            variant,
            fields,
        }))
    }
}

/// The name a value of `d` is matched and printed by: its variant's, or
/// its type's.
pub(crate) fn data_name<'p>(prog: &'p Program, d: &Data) -> &'p str {
    let Some(info) = prog.types.get(d.ty as usize) else {
        return "?";
    };
    match (&info.shape, d.variant) {
        (Shape::Sum(vs), Some(v)) => vs.get(v as usize).map_or("?", |v| v.name.as_str()),
        _ => info.name.as_str(),
    }
}

/// The field names of `d`, in declaration order.
pub(crate) fn field_names<'p>(prog: &'p Program, d: &Data) -> &'p [String] {
    const VALUE: &[String] = &[];
    let Some(info) = prog.types.get(d.ty as usize) else {
        return VALUE;
    };
    match (&info.shape, d.variant) {
        (Shape::Record(fs), _) => fs,
        (Shape::Sum(vs), Some(v)) => vs.get(v as usize).map_or(VALUE, |v| v.fields.as_slice()),
        _ => VALUE,
    }
}

/// The index of field `name` in `d`. A newtype's one field is `value`.
pub(crate) fn field_index(prog: &Program, d: &Data, name: &str) -> Option<usize> {
    let newtype = prog
        .types
        .get(d.ty as usize)
        .is_some_and(|i| matches!(i.shape, Shape::Newtype));
    if newtype {
        return (name == "value").then_some(0);
    }
    field_names(prog, d).iter().position(|f| f == name)
}

/// Data equality (DOC-SPEC 4): structural, with floats compared by the
/// total order, so NaN equals NaN and `-0.0` equals `0.0`. It walks with a
/// worklist, so a deep value cannot exhaust the host stack.
pub(crate) fn equal(a: &Value, b: &Value) -> bool {
    let mut work = vec![(a, b)];
    while let Some((a, b)) = work.pop() {
        let same = match (a, b) {
            (Value::Unit, Value::Unit) | (Value::Test, Value::Test) => true,
            (Value::Bool(x), Value::Bool(y)) => x == y,
            (Value::Int(x, _), Value::Int(y, _)) => x == y,
            (Value::Float(x, _), Value::Float(y, _)) => float_cmp(*x, *y) == Ordering::Equal,
            (Value::Str(x), Value::Str(y)) => x == y,
            (Value::Tuple(x), Value::Tuple(y)) | (Value::List(x), Value::List(y)) => {
                if Rc::ptr_eq(x, y) {
                    true
                } else if x.len() == y.len() {
                    work.extend(x.iter().zip(y.iter()));
                    true
                } else {
                    false
                }
            }
            (Value::Data(x), Value::Data(y)) => {
                if Rc::ptr_eq(x, y) {
                    true
                } else if x.ty == y.ty && x.variant == y.variant && x.fields.len() == y.fields.len()
                {
                    work.extend(x.fields.iter().zip(&y.fields));
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if !same {
            return false;
        }
    }
    true
}

/// The total order on floats (DOC-SPEC 4): NaN equals itself and sorts
/// last, and `-0.0` equals `0.0`.
pub(crate) fn float_cmp(x: f64, y: f64) -> Ordering {
    match (x.is_nan(), y.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
    }
}

/// A value in `string.debug`'s literal syntax (DOC-SPEC 13, "Text
/// formats"): strings quoted, `Name(field: value)`, `(a, b)`, `[a, b]`.
///
/// The text stops near [`DEBUG_CAP`] bytes and ends with `…` when cut. Each
/// level of nesting writes at least one byte, so the cap also bounds the
/// recursion.
pub(crate) fn debug(prog: &Program, v: &Value) -> String {
    let mut out = String::new();
    write_debug(prog, v, &mut out);
    if out.len() > DEBUG_CAP {
        let mut end = DEBUG_CAP;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push('…');
    }
    out
}

/// How much of a value a failure report shows.
const DEBUG_CAP: usize = 1000;

fn write_debug(prog: &Program, v: &Value, out: &mut String) {
    if out.len() > DEBUG_CAP {
        return;
    }
    match v {
        Value::Unit => out.push_str("()"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n, _) => {
            let _ = write!(out, "{n}");
        }
        Value::Float(f, ty) => out.push_str(&float_text(*f, *ty)),
        Value::Str(s) => quote(s, out),
        Value::Tuple(items) => {
            out.push('(');
            list(prog, items, out);
            out.push(')');
        }
        Value::List(items) => {
            out.push('[');
            list(prog, items, out);
            out.push(']');
        }
        Value::Data(d) => {
            out.push_str(data_name(prog, d));
            if d.fields.is_empty() {
                return;
            }
            out.push('(');
            let names = field_names(prog, d);
            if d.fields.len() == 1 {
                write_debug_all(prog, &d.fields, out);
            } else {
                for (i, f) in d.fields.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if let Some(n) = names.get(i) {
                        out.push_str(n);
                        out.push_str(": ");
                    }
                    write_debug(prog, f, out);
                }
            }
            out.push(')');
        }
        Value::Test => out.push_str("Test"),
    }
}

fn write_debug_all(prog: &Program, items: &[Value], out: &mut String) {
    for v in items {
        write_debug(prog, v, out);
    }
}

fn list(prog: &Program, items: &[Value], out: &mut String) {
    for (i, v) in items.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write_debug(prog, v, out);
    }
}

/// A string literal with the escapes of DOC-SPEC 1.
fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:X}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The shortest text that reads back as the same value, with `.0` on an
/// integral value (DOC-SPEC 13).
pub(crate) fn float_text(f: f64, ty: FloatTy) -> String {
    // Rounded to binary32 when it was made, so the cast is exact.
    #[allow(clippy::cast_possible_truncation)]
    let (plain, exp) = match ty {
        FloatTy::Float32 => (format!("{}", f as f32), format!("{:e}", f as f32)),
        FloatTy::Float => (format!("{f}"), format!("{f:e}")),
    };
    if !f.is_finite() {
        return plain;
    }
    // Plain digits between 1e-5 and 1e17; an exponent outside, as `1.0e300`.
    let e: i32 = exp
        .split_once('e')
        .and_then(|(_, e)| e.parse().ok())
        .unwrap_or(0);
    let s = if (-5..17).contains(&e) { plain } else { exp };
    let (mantissa, exponent) = match s.split_once('e') {
        Some((m, x)) => (m.to_string(), Some(x.to_string())),
        None => (s, None),
    };
    let mantissa = if mantissa.contains('.') {
        mantissa
    } else {
        format!("{mantissa}.0")
    };
    match exponent {
        Some(x) => format!("{mantissa}e{x}"),
        None => mantissa,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_keep_a_point_and_compare_totally() {
        assert_eq!(float_text(3.0, FloatTy::Float), "3.0");
        assert_eq!(float_text(0.1, FloatTy::Float), "0.1");
        assert_eq!(float_text(1.0e300, FloatTy::Float), "1.0e300");
        assert_eq!(float_text(f64::NEG_INFINITY, FloatTy::Float), "-inf");
        assert_eq!(float_text(2.5e-7, FloatTy::Float), "2.5e-7");
        assert_eq!(float_text(123456.0, FloatTy::Float), "123456.0");
        assert_eq!(float_text(f64::NAN, FloatTy::Float), "NaN");
        assert_eq!(float_text(0.1_f32.into(), FloatTy::Float32), "0.1");
        assert!(equal(
            &Value::Float(f64::NAN, FloatTy::Float),
            &Value::Float(f64::NAN, FloatTy::Float)
        ));
        assert!(equal(
            &Value::Float(-0.0, FloatTy::Float),
            &Value::Float(0.0, FloatTy::Float)
        ));
    }

    #[test]
    fn deep_values_drop_compare_and_print() {
        let deep = || {
            let mut v = Value::Unit;
            for _ in 0..1_000_000 {
                v = Value::Tuple(Rc::new(vec![v]));
            }
            v
        };
        let (a, b) = (deep(), deep());
        assert!(equal(&a, &b));
        let prog = Program::default();
        let text = debug(&prog, &a);
        assert!(text.ends_with('…'));
        assert!(text.len() <= DEBUG_CAP + '…'.len_utf8());
    }

    #[test]
    fn strings_print_with_escapes() {
        let mut out = String::new();
        quote("a\"b\\{\n\u{1}", &mut out);
        assert_eq!(out, r#""a\"b\\\{\n\u{1}""#);
    }
}
