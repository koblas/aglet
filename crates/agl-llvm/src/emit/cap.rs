//! The real `Io`'s `Env`, `Clock` and `Log`, and the `std.time` members
//! `agl build` compiles (DOC-SPEC 13; design 712): each capability
//! operation an `agl-rt` call (`cap.rs`) on the `Io` token, which is never
//! read. `Instant` and `Duration` are `i64` nanoseconds from 1970 UTC,
//! compared, ordered and laid out as an `Int`; their arithmetic is inline
//! and checked, and RFC 3339 text both ways is an `agl-rt` call (`time.rs`,
//! design 762).

use super::{Fn, R, V, no, record_names};
use agl_ir::{FloatTy, IntTy, Loc, Shape, ValTy};

const INT: ValTy = ValTy::Int(IntTy::Int);
const NS_PER_MS: i64 = 1_000_000;
const NS_PER_SEC: i64 = 1_000_000_000;

/// `env.Os`'s variants by runtime code: a variant's index here is the
/// `i32` that `agl_rt_platform` gives and `testing.platform` passes. The
/// runtime writes the same numbering separately (`agl-rt`'s
/// `cap.rs`, `platform_codes`); the two must agree.
pub(super) const OS_CODES: [&str; 3] = ["Linux", "MacOs", "Windows"];

/// `env.Arch`'s variants by runtime code, as [`OS_CODES`].
pub(super) const ARCH_CODES: [&str; 2] = ["X64", "Arm64"];

impl Fn<'_, '_> {
    /// `owner.name` of `Env`, `Clock`, `Log`, `time`, `Instant` or
    /// `Duration` on the evaluated arguments `vals`, receiver first.
    pub(super) fn cap_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let arg = |k: usize| -> R<V> {
            match vals.get(k) {
                Some(v) => Ok(v.clone()),
                None => refuse(),
            }
        };
        match (owner, name) {
            ("Log", _) => {
                let (level, with) = match name {
                    "debug" | "info" | "warn" | "error" => (name, false),
                    "debug_with" => ("debug", true),
                    "info_with" => ("info", true),
                    "warn_with" => ("warn", true),
                    "error_with" => ("error", true),
                    _ => return refuse(),
                };
                self.log(level, with, vals, loc)
            }
            ("Env", "get") => {
                let n = arg(1)?;
                if n.ty != ValTy::Str {
                    return refuse();
                }
                let pn = self.spill(&n)?;
                let out = self.take("%str");
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_env_get(ptr {out}, ptr {pn})"
                ));
                let v = self.load(ValTy::Str, &out)?;
                self.give("%str".into(), out);
                self.option(ValTy::Str, &ok, &v)
            }
            ("Env", "platform") => self.platform(loc),
            ("Clock", "now") => {
                let t = self.t();
                self.line(&format!("{t} = call i64 @agl_rt_clock_now()"));
                Ok(V {
                    op: t,
                    ty: ValTy::Instant,
                })
            }
            ("Clock", "sleep") => {
                let d = arg(1)?;
                if d.ty != ValTy::Duration {
                    return refuse();
                }
                // A switch point through the clock's scope (design 711).
                let io = arg(0)?;
                let st = self.t();
                self.line(&format!(
                    "{st} = call i32 @agl_rt_sleep(ptr {}, i64 {})",
                    io.op, d.op
                ));
                let past = self.t();
                self.line(&format!("{past} = icmp eq i32 {st}, 2"));
                let (ovf, fits) = (self.label("ovf"), self.label("fits"));
                self.line(&format!("br i1 {past}, label %{ovf}, label %{fits}"));
                self.start(&ovf);
                self.trap("Overflow", "the clock would pass the last `Instant`", loc)?;
                self.start(&fits);
                let c = self.t();
                self.line(&format!("{c} = icmp eq i32 {st}, 1"));
                self.io_result(&c)
            }
            ("time", "ns") => {
                let n = arg(0)?;
                if n.ty != INT {
                    return refuse();
                }
                Ok(V {
                    op: n.op,
                    ty: ValTy::Duration,
                })
            }
            ("time", "us" | "ms" | "seconds" | "minutes" | "hours") => {
                let n = arg(0)?;
                if n.ty != INT {
                    return refuse();
                }
                let unit = match name {
                    "us" => 1_000,
                    "ms" => NS_PER_MS,
                    "seconds" => NS_PER_SEC,
                    "minutes" => 60 * NS_PER_SEC,
                    _ => 3_600 * NS_PER_SEC,
                };
                let unit = unit.to_string();
                self.checked("mul", &n.op, &unit, ValTy::Duration, loc)
            }
            ("time", "parse_rfc3339") => {
                let s = arg(0)?;
                if s.ty != ValTy::Str {
                    return refuse();
                }
                let ps = self.spill(&s)?;
                let out = self.take("i64");
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_parse_rfc3339(ptr {out}, ptr {ps})"
                ));
                let v = self.load(ValTy::Instant, &out)?;
                self.give("i64".into(), out);
                self.option(ValTy::Instant, &ok, &v)
            }
            ("Instant", "since") => {
                let (a, b) = (arg(0)?, arg(1)?);
                if a.ty != ValTy::Instant || b.ty != ValTy::Instant {
                    return refuse();
                }
                self.checked("sub", &a.op, &b.op, ValTy::Duration, loc)
            }
            ("Instant", "plus" | "minus") => {
                let (a, d) = (arg(0)?, arg(1)?);
                if a.ty != ValTy::Instant || d.ty != ValTy::Duration {
                    return refuse();
                }
                let op = if name == "plus" { "add" } else { "sub" };
                self.checked(op, &a.op, &d.op, ValTy::Instant, loc)
            }
            ("Instant", "to_rfc3339") => {
                let a = arg(0)?;
                if a.ty != ValTy::Instant {
                    return refuse();
                }
                let args = format!("i64 {}", a.op);
                self.text_call("agl_rt_to_rfc3339", &args, ValTy::Str)
            }
            ("Duration", "to_ms") => {
                let d = arg(0)?;
                if d.ty != ValTy::Duration {
                    return refuse();
                }
                let t = self.t();
                self.line(&format!("{t} = sdiv i64 {}, {NS_PER_MS}", d.op));
                Ok(V { op: t, ty: INT })
            }
            ("Duration", "to_seconds") => {
                let d = arg(0)?;
                if d.ty != ValTy::Duration {
                    return refuse();
                }
                let (f, t) = (self.t(), self.t());
                self.line(&format!("{f} = sitofp i64 {} to double", d.op));
                let sec = super::float::float_const(1e9, FloatTy::Float);
                self.line(&format!("{t} = fdiv double {f}, {sec}"));
                Ok(V {
                    op: t,
                    ty: ValTy::Float(FloatTy::Float),
                })
            }
            ("Duration", "times") => {
                let (d, n) = (arg(0)?, arg(1)?);
                if d.ty != ValTy::Duration || n.ty != INT {
                    return refuse();
                }
                self.checked("mul", &d.op, &n.op, ValTy::Duration, loc)
            }
            _ => refuse(),
        }
    }

    /// The `Ok(())` of a `Result<(), Cancelled>`, as the real `Io`'s
    /// operations that cannot be cancelled here return.
    pub(super) fn io_ok(&mut self) -> R<V> {
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![
                ValTy::Unit,
                ValTy::Named {
                    ty: self.m.prog.prelude.cancelled,
                    args: Vec::new(),
                },
            ],
        };
        self.build(&res, Some(0), &[V::unit()])
    }

    /// The `ty` (`Duration` or `Instant`) `a op b` (`add`, `sub` or `mul`
    /// on `i64`s), trapping `Overflow` past `Int`'s range as `agl run` does.
    pub(super) fn checked(&mut self, op: &str, a: &str, b: &str, ty: ValTy, loc: Loc) -> R<V> {
        let pair = self.t();
        self.line(&format!(
            "{pair} = call {{ i64, i1 }} @llvm.s{op}.with.overflow.i64(i64 {a}, i64 {b})"
        ));
        self.m.intrinsic(&format!("s{op}"), 64);
        let bad = self.t();
        self.line(&format!("{bad} = extractvalue {{ i64, i1 }} {pair}, 1"));
        let (ovf, fits) = (self.label("ovf"), self.label("fits"));
        self.line(&format!("br i1 {bad}, label %{ovf}, label %{fits}"));
        self.start(&ovf);
        let what = self.m.show_ty(&ty);
        self.trap(
            "Overflow",
            &format!("the result does not fit `{what}`"),
            loc,
        )?;
        self.start(&fits);
        let t = self.t();
        self.line(&format!("{t} = extractvalue {{ i64, i1 }} {pair}, 0"));
        Ok(V { op: t, ty })
    }

    /// `Log` at `level` with the message `vals[1]` and, `with`, the field
    /// pairs `vals[2]`.
    fn log(&mut self, level: &str, with: bool, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`Log.{level}` with these arguments"), Some(loc));
        let Some(m) = vals.get(1).filter(|m| m.ty == ValTy::Str) else {
            return refuse();
        };
        let pm = self.spill(m)?;
        let (list, esize) = if with {
            let pair = ValTy::Tuple(vec![ValTy::Str, ValTy::Str]);
            let Some(l) = vals
                .get(2)
                .filter(|l| matches!(&l.ty, ValTy::List(e) if **e == pair))
            else {
                return refuse();
            };
            let op = l.op.clone();
            (op, self.esize(&pair)?)
        } else {
            ("null".into(), "0".into())
        };
        let lv = self.m.cstr(level);
        self.line(&format!(
            "call void @agl_rt_log(ptr {lv}, ptr {pm}, ptr {list}, i64 {esize})"
        ));
        Ok(V::unit())
    }

    /// `Env.platform`: the `env.Platform` of the host the runtime reports.
    fn platform(&mut self, loc: Loc) -> R<V> {
        let std_ty = |m: &Self, name: &str| -> R<ValTy> {
            match m.m.prog.std_type(name) {
                Some(ty) => Ok(ValTy::Named {
                    ty,
                    args: Vec::new(),
                }),
                None => no(format!("`{name}`"), Some(loc)),
            }
        };
        let (os_ty, arch_ty) = (std_ty(self, "env.Os")?, std_ty(self, "env.Arch")?);
        let plat = std_ty(self, "env.Platform")?;
        let (po, pa) = (self.take("i32"), self.take("i32"));
        self.line(&format!("call void @agl_rt_platform(ptr {po}, ptr {pa})"));
        let os = self.load(ValTy::Int(IntTy::Int32), &po)?;
        let arch = self.load(ValTy::Int(IntTy::Int32), &pa)?;
        self.give("i32".into(), po);
        self.give("i32".into(), pa);
        let os = self.variant_of(&os_ty, &os.op, &OS_CODES, loc)?;
        let arch = self.variant_of(&arch_ty, &arch.op, &ARCH_CODES, loc)?;
        let ValTy::Named { ty, .. } = &plat else {
            return no("`env.Platform`", Some(loc));
        };
        let Some(names) = record_names(self.m.type_info(*ty)?) else {
            return no("`env.Platform`", Some(loc));
        };
        let mut fields = Vec::new();
        for n in names.iter() {
            fields.push(match n.as_str() {
                "os" => os.clone(),
                "arch" => arch.clone(),
                _ => return no(format!("the field `{n}` of `env.Platform`"), Some(loc)),
            });
        }
        self.build(&plat, None, &fields)
    }

    /// The variant of fieldless sum `t` whose name is `names[code]`, for
    /// the `i32` operand `code`.
    fn variant_of(&mut self, t: &ValTy, code: &str, names: &[&str], loc: Loc) -> R<V> {
        let ValTy::Named { ty, .. } = t else {
            return no("this platform type", Some(loc));
        };
        let Shape::Sum(vs) = &self.m.type_info(*ty)?.shape else {
            return no("this platform type", Some(loc));
        };
        let at: Vec<Option<usize>> = names
            .iter()
            .map(|n| vs.iter().position(|v| v.name == *n))
            .collect();
        let l = self.lty(t)?;
        let mut out: Option<V> = None;
        for (k, vi) in at.into_iter().enumerate() {
            let Some(vi) = vi else {
                return no(
                    format!("the variant `{}`", names.get(k).unwrap_or(&"?")),
                    Some(loc),
                );
            };
            let v = self.build(t, Some(vi), &[])?;
            out = Some(match out {
                None => v,
                Some(prev) => {
                    let (is, r) = (self.t(), self.t());
                    self.line(&format!("{is} = icmp eq i32 {code}, {k}"));
                    self.line(&format!(
                        "{r} = select i1 {is}, {l} {}, {l} {}",
                        v.op, prev.op
                    ));
                    V {
                        op: r,
                        ty: t.clone(),
                    }
                }
            });
        }
        match out {
            Some(v) => Ok(v),
            None => no("this platform type", Some(loc)),
        }
    }
}
