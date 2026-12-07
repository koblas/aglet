//! Number members (DOC-SPEC 4 and 13, "Numbers and text") and `std.math`.

use super::{Entry, INTS, float, int_arg, natural};
use crate::eval::{self, Eval, Interp, internal, trap};
use crate::value::{Value, float_cmp};
use agl_ir::{FloatTy, IntTy, Loc};
use std::cmp::Ordering;

pub(super) const ENTRIES: &[Entry] = &[
    Entry(INTS, "abs", abs),
    Entry(INTS, "min", int_min),
    Entry(INTS, "max", int_max),
    Entry(INTS, "clamp", clamp),
    Entry(&["Int"], "pow", int_pow),
    Entry(&["Int"], "checked_div", checked_div),
    Entry(&["Int"], "checked_rem", checked_rem),
    Entry(&["Int"], "parse", int_parse),
    Entry(INTS, "to_float", to_float),
    Entry(INTS, "checked_add", |i, _, a, _| {
        checked(i, a, i128::checked_add)
    }),
    Entry(INTS, "checked_sub", |i, _, a, _| {
        checked(i, a, i128::checked_sub)
    }),
    Entry(INTS, "checked_mul", |i, _, a, _| {
        checked(i, a, i128::checked_mul)
    }),
    Entry(INTS, "wrapping_add", |_, _, a, _| {
        wrapping(a, i128::wrapping_add)
    }),
    Entry(INTS, "wrapping_sub", |_, _, a, _| {
        wrapping(a, i128::wrapping_sub)
    }),
    Entry(INTS, "wrapping_mul", |_, _, a, _| {
        wrapping(a, i128::wrapping_mul)
    }),
    Entry(INTS, "bit_and", |_, _, a, _| wrapping(a, |x, y| x & y)),
    Entry(INTS, "bit_or", |_, _, a, _| wrapping(a, |x, y| x | y)),
    Entry(INTS, "bit_xor", |_, _, a, _| wrapping(a, |x, y| x ^ y)),
    Entry(INTS, "bit_not", bit_not),
    Entry(INTS, "shift_left", shift_left),
    Entry(INTS, "shift_right", shift_right),
    Entry(INTS, "to_int", to_int),
    Entry(INTS, "of", int_of),
    Entry(INTS, "truncate", truncate),
    Entry(&["Float"], "abs", |_, _, a, _| unary(a, f64::abs)),
    Entry(&["Float"], "min", |_, _, a, _| {
        float_pick(a, Ordering::Less)
    }),
    Entry(&["Float"], "max", |_, _, a, _| {
        float_pick(a, Ordering::Greater)
    }),
    Entry(&["Float"], "sqrt", |_, _, a, _| unary(a, f64::sqrt)),
    Entry(&["Float"], "pow", float_pow),
    Entry(&["Float"], "is_nan", |_, _, a, _| {
        Ok(Value::Bool(float(a, 0)?.0.is_nan()))
    }),
    Entry(&["Float"], "is_finite", |_, _, a, _| {
        Ok(Value::Bool(float(a, 0)?.0.is_finite()))
    }),
    Entry(&["Float"], "round", |i, _, a, _| {
        to_int_by(i, a, f64::round)
    }),
    Entry(&["Float"], "floor", |i, _, a, _| {
        to_int_by(i, a, f64::floor)
    }),
    Entry(&["Float"], "trunc", |i, _, a, _| {
        to_int_by(i, a, f64::trunc)
    }),
    Entry(&["Float"], "parse", float_parse),
    Entry(&["Float32"], "to_float", |_, _, a, _| {
        Ok(Value::Float(float(a, 0)?.0, FloatTy::Float))
    }),
    Entry(&["Float32"], "nearest", |_, _, a, _| {
        Ok(eval::float(float(a, 0)?.0, FloatTy::Float32))
    }),
    Entry(&["math"], "pi", |_, _, _, _| Ok(fl(std::f64::consts::PI))),
    Entry(&["math"], "e", |_, _, _, _| Ok(fl(std::f64::consts::E))),
    Entry(&["math"], "inf", |_, _, _, _| Ok(fl(f64::INFINITY))),
    Entry(&["math"], "nan", |_, _, _, _| Ok(fl(f64::NAN))),
    Entry(&["math"], "sin", |_, _, a, _| unary(a, f64::sin)),
    Entry(&["math"], "cos", |_, _, a, _| unary(a, f64::cos)),
    Entry(&["math"], "tan", |_, _, a, _| unary(a, f64::tan)),
    Entry(&["math"], "asin", |_, _, a, _| unary(a, f64::asin)),
    Entry(&["math"], "acos", |_, _, a, _| unary(a, f64::acos)),
    Entry(&["math"], "atan", |_, _, a, _| unary(a, f64::atan)),
    Entry(&["math"], "exp", |_, _, a, _| unary(a, f64::exp)),
    Entry(&["math"], "ln", |_, _, a, _| unary(a, f64::ln)),
    Entry(&["math"], "log2", |_, _, a, _| unary(a, f64::log2)),
    Entry(&["math"], "log10", |_, _, a, _| unary(a, f64::log10)),
    Entry(&["math"], "atan2", |_, _, a, _| binary(a, f64::atan2)),
    Entry(&["math"], "hypot", |_, _, a, _| binary(a, f64::hypot)),
    Entry(&["math"], "gcd", gcd),
    Entry(&["math"], "lcm", lcm),
];

fn fl(f: f64) -> Value {
    Value::Float(f, FloatTy::Float)
}

// ---- integers ----

fn width(ty: IntTy) -> u32 {
    match ty {
        IntTy::Int8 | IntTy::UInt8 => 8,
        IntTy::Int16 | IntTy::UInt16 => 16,
        IntTy::Int32 | IntTy::UInt32 => 32,
        IntTy::Int | IntTy::UInt64 => 64,
    }
}

fn signed(ty: IntTy) -> bool {
    ty.range().0 < 0
}

/// `n` reduced to `ty`'s width in two's complement.
fn wrap(n: i128, ty: IntTy) -> i128 {
    let bits = width(ty);
    let modulus = 1i128 << bits;
    let m = n.rem_euclid(modulus);
    if signed(ty) && m >= modulus / 2 {
        m - modulus
    } else {
        m
    }
}

fn in_range(n: i128, ty: IntTy) -> bool {
    let (lo, hi) = ty.range();
    lo <= n && n <= hi
}

fn int_ty(owner: &str) -> Option<IntTy> {
    Some(match owner {
        "Int" => IntTy::Int,
        "Int8" => IntTy::Int8,
        "Int16" => IntTy::Int16,
        "Int32" => IntTy::Int32,
        "UInt8" => IntTy::UInt8,
        "UInt16" => IntTy::UInt16,
        "UInt32" => IntTy::UInt32,
        "UInt64" => IntTy::UInt64,
        _ => return None,
    })
}

/// Traps `Overflow`: listed in `agl-check`'s `std_may_overflow`.
fn abs(_: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let (n, ty) = int_arg(a, 0)?;
    eval::fit_int(n.checked_abs(), ty, loc)
}

fn int_min(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let ((x, ty), (y, _)) = (int_arg(a, 0)?, int_arg(a, 1)?);
    Ok(Value::Int(x.min(y), ty))
}

fn int_max(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let ((x, ty), (y, _)) = (int_arg(a, 0)?, int_arg(a, 1)?);
    Ok(Value::Int(x.max(y), ty))
}

/// `max(low, min(self, high))`: total even when `low > high` (SR-8).
fn clamp(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let ((x, ty), (low, _), (high, _)) = (int_arg(a, 0)?, int_arg(a, 1)?, int_arg(a, 2)?);
    Ok(Value::Int(low.max(x.min(high)), ty))
}

/// Traps `Overflow`: listed in `agl-check`'s `std_may_overflow`.
fn int_pow(_: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let (x, ty) = int_arg(a, 0)?;
    let e = natural(a, 1, loc)?;
    let r = match u32::try_from(e) {
        Ok(e) => x.checked_pow(e),
        // Only 0, 1 and -1 have a power this large that fits.
        Err(_) => match x {
            0 | 1 => Some(x),
            -1 => Some(if e.is_multiple_of(2) { 1 } else { -1 }),
            _ => None,
        },
    };
    eval::fit_int(r, ty, loc)
}

/// `None` for a zero divisor and for `MIN / -1` (DOC-SPEC 13).
fn checked_div(i: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let ((x, ty), (y, _)) = (int_arg(a, 0)?, int_arg(a, 1)?);
    let r = x.checked_div(y).filter(|r| in_range(*r, ty));
    Ok(i.option(r.map(|r| Value::Int(r, ty))))
}

/// `None` for a zero divisor; `MIN % -1` is 0, as the `%` operator's
/// (SR-9).
fn checked_rem(i: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let ((x, ty), (y, _)) = (int_arg(a, 0)?, int_arg(a, 1)?);
    Ok(i.option(x.checked_rem(y).map(|r| Value::Int(r, ty))))
}

fn to_float(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    #[allow(clippy::cast_precision_loss)]
    let f = int_arg(a, 0)?.0 as f64;
    Ok(fl(f))
}

/// `Int.parse` (SR-1): an optional `-`, then ASCII digits only, and the
/// value in range.
fn int_parse(i: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let s = super::text(a, 0)?.str();
    let digits = s.strip_prefix('-').unwrap_or(s);
    let ok = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    let n = s
        .parse::<i128>()
        .ok()
        .filter(|n| ok && in_range(*n, IntTy::Int));
    Ok(i.option(n.map(|n| Value::Int(n, IntTy::Int))))
}

fn checked(i: &mut Interp<'_>, a: &[Value], op: fn(i128, i128) -> Option<i128>) -> Eval<Value> {
    let ((x, ty), (y, _)) = (int_arg(a, 0)?, int_arg(a, 1)?);
    let r = op(x, y).filter(|r| in_range(*r, ty));
    Ok(i.option(r.map(|r| Value::Int(r, ty))))
}

fn wrapping(a: &[Value], op: fn(i128, i128) -> i128) -> Eval<Value> {
    let ((x, ty), (y, _)) = (int_arg(a, 0)?, int_arg(a, 1)?);
    Ok(Value::Int(wrap(op(x, y), ty), ty))
}

fn bit_not(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let (x, ty) = int_arg(a, 0)?;
    Ok(Value::Int(wrap(!x, ty), ty))
}

/// Bits shifted past the width are dropped; a count at or above the
/// width gives 0 (DOC-SPEC 4).
fn shift_left(_: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let (x, ty) = int_arg(a, 0)?;
    let count = natural(a, 1, loc)?;
    let r = match u32::try_from(count) {
        Ok(c) if c < width(ty) => wrap(x.wrapping_shl(c), ty),
        _ => 0,
    };
    Ok(Value::Int(r, ty))
}

/// Arithmetic on signed types, logical on unsigned ones (DOC-SPEC 4).
fn shift_right(_: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let (x, ty) = int_arg(a, 0)?;
    let count = natural(a, 1, loc)?;
    let r = match u32::try_from(count) {
        Ok(c) if c < width(ty) => x >> c,
        _ if x < 0 => -1,
        _ => 0,
    };
    Ok(Value::Int(r, ty))
}

fn to_int(i: &mut Interp<'_>, owner: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let (x, _) = int_arg(a, 0)?;
    let v = Value::Int(x, IntTy::Int);
    // Only `UInt64` has values `Int` cannot hold.
    if owner == "UInt64" {
        return Ok(i.option(in_range(x, IntTy::Int).then_some(v)));
    }
    Ok(v)
}

fn int_of(i: &mut Interp<'_>, owner: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let Some(ty) = int_ty(owner) else {
        return internal("an integer member of a type that is no integer");
    };
    let (x, _) = int_arg(a, 0)?;
    Ok(i.option(in_range(x, ty).then_some(Value::Int(x, ty))))
}

fn truncate(_: &mut Interp<'_>, owner: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let Some(ty) = int_ty(owner) else {
        return internal("an integer member of a type that is no integer");
    };
    let (x, _) = int_arg(a, 0)?;
    Ok(Value::Int(wrap(x, ty), ty))
}

// ---- floats ----

fn unary(a: &[Value], op: fn(f64) -> f64) -> Eval<Value> {
    let (x, ty) = float(a, 0)?;
    Ok(eval::float(op(x), ty))
}

fn binary(a: &[Value], op: fn(f64, f64) -> f64) -> Eval<Value> {
    let ((x, ty), (y, _)) = (float(a, 0)?, float(a, 1)?);
    Ok(eval::float(op(x, y), ty))
}

/// `min` and `max` by the total order: NaN is above every number (SR-3).
fn float_pick(a: &[Value], want: Ordering) -> Eval<Value> {
    let ((x, ty), (y, _)) = (float(a, 0)?, float(a, 1)?);
    Ok(Value::Float(
        if float_cmp(y, x) == want { y } else { x },
        ty,
    ))
}

fn float_pow(_: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    binary(a, f64::powf)
}

/// `round`, `floor` and `trunc`: `None` for NaN, the infinities and a
/// result outside `Int` (SR-2). `round` goes half away from zero.
fn to_int_by(i: &mut Interp<'_>, a: &[Value], op: fn(f64) -> f64) -> Eval<Value> {
    let (x, _) = float(a, 0)?;
    let r = op(x);
    // -2^63 ≤ r < 2^63: exactly the `Int` values a float can hold.
    let limit = 9_223_372_036_854_775_808.0_f64;
    let fits = r.is_finite() && r >= -limit && r < limit;
    #[allow(clippy::cast_possible_truncation)]
    let v = fits.then(|| Value::Int(r as i128, IntTy::Int));
    Ok(i.option(v))
}

/// `Float.parse` (SR-1): `-?d+(.d+)?([eE][+-]?d+)?`, or `Show`'s `NaN`,
/// `inf` and `-inf`, so that `Show`'s text reads back. Past the range it
/// rounds to an infinity.
fn float_parse(i: &mut Interp<'_>, _: &str, a: &mut [Value], _: Loc) -> Eval<Value> {
    let s = super::text(a, 0)?.str();
    let v = match s {
        "NaN" => Some(f64::NAN),
        "inf" => Some(f64::INFINITY),
        "-inf" => Some(f64::NEG_INFINITY),
        _ if float_syntax(s) => s.parse::<f64>().ok(),
        _ => None,
    };
    Ok(i.option(v.map(fl)))
}

fn float_syntax(s: &str) -> bool {
    let b = s.as_bytes();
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

// ---- std.math ----

fn gcd_of(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// `gcd(0, 0)` is 0; a result `Int` cannot hold traps (SR-10). Traps
/// `Overflow`: listed in `agl-check`'s `std_may_overflow`.
fn gcd(_: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let ((x, _), (y, _)) = (int_arg(a, 0)?, int_arg(a, 1)?);
    eval::fit_int(Some(gcd_of(x, y)), IntTy::Int, loc)
}

/// Traps on overflow (DOC-SPEC 13); 0 when either is 0. Traps `Overflow`:
/// listed in `agl-check`'s `std_may_overflow`.
fn lcm(_: &mut Interp<'_>, _: &str, a: &mut [Value], loc: Loc) -> Eval<Value> {
    let ((x, _), (y, _)) = (int_arg(a, 0)?, int_arg(a, 1)?);
    let g = gcd_of(x, y);
    let r = if g == 0 {
        Some(0)
    } else {
        (x / g).checked_mul(y).map(i128::abs)
    };
    match r {
        Some(r) if in_range(r, IntTy::Int) => Ok(Value::Int(r, IntTy::Int)),
        _ => trap("Overflow", "`lcm` does not fit `Int`", loc),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_reduces_to_the_width() {
        assert_eq!(wrap(128, IntTy::Int8), -128);
        assert_eq!(wrap(-1, IntTy::UInt8), 255);
        assert_eq!(
            wrap(i128::from(u64::MAX) * 3, IntTy::UInt64),
            i128::from(u64::MAX) - 2
        );
        assert_eq!(wrap(1 << 63, IntTy::Int), i128::from(i64::MIN));
    }

    #[test]
    fn float_syntax_is_strict() {
        for ok in ["1", "-1.5", "2e10", "2.5E-3", "0.0"] {
            assert!(float_syntax(ok), "{ok}");
        }
        for bad in ["", "-", "1.", ".5", "+1", "inf", "NaN", "1e", "1_0", " 1"] {
            assert!(!float_syntax(bad), "{bad}");
        }
    }
}
