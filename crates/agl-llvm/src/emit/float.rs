//! `Float` and `Float32` (DOC-SPEC 4; design 713): plain IEEE arithmetic
//! that never traps, the total order (NaN equals itself and sorts last,
//! `-0.0 == 0.0`), the members as `agl-interp`'s natives compute them,
//! and `Show` through the runtime's port of `float_text`.

use super::{Fn, R, V, no};
use agl_ir::{BinOp, FloatTy, IntTy, Loc, Num, ValTy};

/// The LLVM type of a float.
pub(super) fn flty(t: FloatTy) -> &'static str {
    match t {
        FloatTy::Float => "double",
        FloatTy::Float32 => "float",
    }
}

/// Constant `f` of type `t`, exact: LLVM reads a float constant as the
/// hex of its `double` bits, which a `float` must hold exactly.
pub(super) fn float_const(f: f64, t: FloatTy) -> String {
    let f = match t {
        FloatTy::Float => f,
        // reason: rounding to binary32 is what a `Float32` literal means.
        #[allow(clippy::cast_possible_truncation)]
        FloatTy::Float32 => f64::from(f as f32),
    };
    format!("0x{:016X}", f.to_bits())
}

/// The C library functions `math` calls, by member name. Each call to one,
/// and to `pow`, is `nobuiltin`: clang's optimiser would put another
/// function in its place (`exp2` for `8.0.pow(x)`), or work out a constant
/// one itself, and the last digit could differ from `agl run`'s (BK-119).
fn libm(name: &str) -> Option<(&'static str, usize)> {
    Some(match name {
        "sin" => ("sin", 1),
        "cos" => ("cos", 1),
        "tan" => ("tan", 1),
        "asin" => ("asin", 1),
        "acos" => ("acos", 1),
        "atan" => ("atan", 1),
        "exp" => ("exp", 1),
        "ln" => ("log", 1),
        "log2" => ("log2", 1),
        "log10" => ("log10", 1),
        "atan2" => ("atan2", 2),
        "hypot" => ("hypot", 2),
        _ => return None,
    })
}

impl Fn<'_, '_> {
    fn declare(&mut self, line: String) {
        self.m.intrinsics.insert(line);
    }

    fn fcmp(&mut self, cond: &str, l: &str, a: &str, b: &str) -> String {
        let t = self.t();
        self.line(&format!("{t} = fcmp {cond} {l} {a}, {b}"));
        t
    }

    fn i1(&mut self, op: &str, a: &str, b: &str) -> String {
        let t = self.t();
        self.line(&format!("{t} = {op} i1 {a}, {b}"));
        t
    }

    /// `a == b` in the total order.
    pub(super) fn float_eq(&mut self, l: &str, a: &str, b: &str) -> String {
        let oeq = self.fcmp("oeq", l, a, b);
        let an = self.fcmp("uno", l, a, a);
        let bn = self.fcmp("uno", l, b, b);
        let both = self.i1("and", &an, &bn);
        self.i1("or", &oeq, &both)
    }

    /// `x`, but one value for the two zeros and one for every NaN: bits that
    /// are the same exactly when [`Fn::float_eq`] holds.
    pub(super) fn float_one(&mut self, l: &str, x: &str) -> String {
        let zero = self.fcmp("oeq", l, x, "0.0");
        let nan = self.fcmp("uno", l, x, x);
        let (y, z) = (self.t(), self.t());
        self.line(&format!("{y} = select i1 {zero}, {l} 0.0, {l} {x}"));
        self.line(&format!(
            "{z} = select i1 {nan}, {l} 0x7FF8000000000000, {l} {y}"
        ));
        z
    }

    /// `a < b` in the total order.
    pub(super) fn float_lt(&mut self, l: &str, a: &str, b: &str) -> String {
        let olt = self.fcmp("olt", l, a, b);
        let ao = self.fcmp("ord", l, a, a);
        let bn = self.fcmp("uno", l, b, b);
        let last = self.i1("and", &ao, &bn);
        self.i1("or", &olt, &last)
    }

    /// `a op b` on floats of type `t`.
    pub(super) fn float_binary(&mut self, op: BinOp, t: FloatTy, a: &str, b: &str) -> R<V> {
        let l = flty(t);
        let arith = |o: &str| Some(o.to_string());
        let inst = match op {
            BinOp::Add => arith("fadd"),
            BinOp::Sub => arith("fsub"),
            BinOp::Mul => arith("fmul"),
            BinOp::Div => arith("fdiv"),
            BinOp::Rem => arith("frem"),
            _ => None,
        };
        if let Some(i) = inst {
            let r = self.t();
            self.line(&format!("{r} = {i} {l} {a}, {b}"));
            return Ok(V {
                op: r,
                ty: ValTy::Float(t),
            });
        }
        let op = match op {
            BinOp::Eq => self.float_eq(l, a, b),
            BinOp::Ne => {
                let e = self.float_eq(l, a, b);
                self.i1("xor", &e, "true")
            }
            BinOp::Lt => self.float_lt(l, a, b),
            BinOp::Gt => self.float_lt(l, b, a),
            BinOp::Le | BinOp::Ge => {
                let lt = if op == BinOp::Le {
                    self.float_lt(l, a, b)
                } else {
                    self.float_lt(l, b, a)
                };
                let e = self.float_eq(l, a, b);
                self.i1("or", &lt, &e)
            }
            _ => return no("this operator on a `Float`", None),
        };
        Ok(V {
            op,
            ty: ValTy::Bool,
        })
    }

    /// `-v`.
    pub(super) fn float_neg(&mut self, v: &V, t: FloatTy) -> V {
        let r = self.t();
        self.line(&format!("{r} = fneg {} {}", flty(t), v.op));
        V {
            op: r,
            ty: ValTy::Float(t),
        }
    }

    /// `T(v)` for a float `T`, the lossless conversions DOC-SPEC 4 admits:
    /// a float to its own type, `Float32` to `Float` (exact, as
    /// `agl-interp`'s `Widen`).
    pub(super) fn widen_float(&mut self, v: V, to: Num, loc: Loc) -> R<V> {
        match (&v.ty, to) {
            (ValTy::Float(from), Num::Float(to)) if *from == to => Ok(v),
            (ValTy::Float(FloatTy::Float32), Num::Float(FloatTy::Float)) => {
                let op = self.as_double(&v, FloatTy::Float32);
                Ok(V {
                    op,
                    ty: ValTy::Float(FloatTy::Float),
                })
            }
            _ => no("this conversion", Some(loc)),
        }
    }

    /// `v` widened to `double` for a runtime call.
    fn as_double(&mut self, v: &V, t: FloatTy) -> String {
        match t {
            FloatTy::Float => v.op.clone(),
            FloatTy::Float32 => {
                let r = self.t();
                self.line(&format!("{r} = fpext float {} to double", v.op));
                r
            }
        }
    }

    /// The `Show` text of `v`, or with `debug` its `string.debug` text.
    pub(super) fn float_text(&mut self, v: &V, t: FloatTy, debug: bool) -> R<V> {
        let d = self.as_double(v, t);
        let is32 = i32::from(t == FloatTy::Float32);
        let f = if debug { "debug_float" } else { "show_float" };
        self.text_call(
            &format!("agl_rt_{f}"),
            &format!("double {d}, i32 {is32}"),
            ValTy::Str,
        )
    }

    /// `Int.to_float` and its kin: `x` exactly or to the nearest.
    pub(super) fn int_to_float(&mut self, x: &V, it: IntTy) -> V {
        let w = super::bits(it);
        let how = if super::signed(it) {
            "sitofp"
        } else {
            "uitofp"
        };
        let r = self.t();
        self.line(&format!("{r} = {how} i{w} {} to double", x.op));
        V {
            op: r,
            ty: ValTy::Float(FloatTy::Float),
        }
    }

    /// The `Float`, `Float32` and `math` members.
    pub(super) fn float_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let float = |t: FloatTy, op: String| V {
            op,
            ty: ValTy::Float(t),
        };
        let x = vals.first().cloned();
        let ft = match x.as_ref().map(|v| &v.ty) {
            Some(ValTy::Float(t)) => *t,
            _ => FloatTy::Float,
        };
        let l = flty(ft);
        let sfx = if ft == FloatTy::Float { "f64" } else { "f32" };
        match (owner, name) {
            ("math", "pi") => Ok(float(ft, float_const(std::f64::consts::PI, ft))),
            ("math", "e") => Ok(float(ft, float_const(std::f64::consts::E, ft))),
            ("math", "inf") => Ok(float(ft, float_const(f64::INFINITY, ft))),
            ("math", "nan") => Ok(float(ft, float_const(f64::NAN, ft))),
            ("math", m) if libm(m).is_some() => {
                let Some((c, n)) = libm(m) else {
                    return refuse();
                };
                let mut ops = Vec::new();
                for k in 0..n {
                    let Some(v) = vals.get(k) else {
                        return refuse();
                    };
                    ops.push(format!("double {}", v.op));
                }
                let ps = vec!["double"; n].join(", ");
                self.declare(format!("declare double @{c}({ps})\n"));
                let r = self.t();
                self.line(&format!(
                    "{r} = call double @{c}({}) nobuiltin",
                    ops.join(", ")
                ));
                Ok(float(FloatTy::Float, r))
            }
            ("Float", "abs" | "sqrt") => {
                let Some(x) = x else { return refuse() };
                let i = if name == "abs" { "fabs" } else { "sqrt" };
                self.declare(format!("declare {l} @llvm.{i}.{sfx}({l})\n"));
                let r = self.t();
                self.line(&format!("{r} = call {l} @llvm.{i}.{sfx}({l} {})", x.op));
                Ok(float(ft, r))
            }
            ("Float", "pow") => {
                let (Some(x), Some(y)) = (x, vals.get(1)) else {
                    return refuse();
                };
                self.declare("declare double @pow(double, double)\n".into());
                let r = self.t();
                self.line(&format!(
                    "{r} = call double @pow(double {}, double {}) nobuiltin",
                    x.op, y.op
                ));
                Ok(float(FloatTy::Float, r))
            }
            ("Float", "min" | "max") => {
                let (Some(x), Some(y)) = (x, vals.get(1)) else {
                    return refuse();
                };
                // `float_pick`: the argument when it is strictly past
                // `self` in the wanted direction, else `self`.
                let past = if name == "min" {
                    self.float_lt(l, &y.op, &x.op)
                } else {
                    self.float_lt(l, &x.op, &y.op)
                };
                let r = self.t();
                self.line(&format!(
                    "{r} = select i1 {past}, {l} {}, {l} {}",
                    y.op, x.op
                ));
                Ok(float(ft, r))
            }
            ("Float", "is_nan") => {
                let Some(x) = x else { return refuse() };
                let r = self.fcmp("uno", l, &x.op, &x.op);
                Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                })
            }
            ("Float", "is_finite") => {
                let Some(x) = x else { return refuse() };
                self.declare(format!("declare {l} @llvm.fabs.{sfx}({l})\n"));
                let a = self.t();
                self.line(&format!("{a} = call {l} @llvm.fabs.{sfx}({l} {})", x.op));
                let inf = float_const(f64::INFINITY, ft);
                let r = self.fcmp("olt", l, &a, &inf);
                Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                })
            }
            ("Float", "round" | "floor" | "trunc") => {
                let Some(x) = x else { return refuse() };
                self.declare(format!("declare {l} @llvm.{name}.{sfx}({l})\n"));
                let r = self.t();
                self.line(&format!("{r} = call {l} @llvm.{name}.{sfx}({l} {})", x.op));
                // -2^63 <= r < 2^63: exactly the `Int` values a float
                // holds; NaN fails both.
                let lo = self.fcmp("oge", l, &r, &float_const(-9_223_372_036_854_775_808.0, ft));
                let hi = self.fcmp("olt", l, &r, &float_const(9_223_372_036_854_775_808.0, ft));
                let fits = self.i1("and", &lo, &hi);
                let safe = self.t();
                self.line(&format!(
                    "{safe} = select i1 {fits}, {l} {r}, {l} {}",
                    float_const(0.0, ft)
                ));
                let n = self.t();
                self.line(&format!("{n} = fptosi {l} {safe} to i64"));
                let v = V {
                    op: n,
                    ty: ValTy::Int(IntTy::Int),
                };
                self.option(ValTy::Int(IntTy::Int), &fits, &v)
            }
            ("Float", "parse") => {
                let Some(s) = x else { return refuse() };
                let p = self.spill(&s)?;
                let out = self.alloca("double");
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_parse_float(ptr {p}, ptr {out})"
                ));
                let v = self.load(ValTy::Float(FloatTy::Float), &out)?;
                self.option(ValTy::Float(FloatTy::Float), &ok, &v)
            }
            ("Float32", "to_float") => {
                let Some(x) = x else { return refuse() };
                let r = self.t();
                self.line(&format!("{r} = fpext float {} to double", x.op));
                Ok(float(FloatTy::Float, r))
            }
            ("Float32", "nearest") => {
                let Some(x) = x else { return refuse() };
                let r = self.t();
                self.line(&format!("{r} = fptrunc double {} to float", x.op));
                Ok(float(FloatTy::Float32, r))
            }
            _ => refuse(),
        }
    }
}
