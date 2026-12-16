//! The simulated `Io`'s `Rand` and `std.rand`'s `Secure` (DOC-SPEC 13;
//! design 736-build-sim-rand): each draw an `agl-rt` call (`rand.rs`) on
//! the world's SplitMix64 stream. A `rand.Secure` is the `Rand` it was
//! built from, the `Io` token, which is never read. Only a simulated
//! `main` compiles them; under the real `Io` every member is refused
//! (BK-4, AR-6).

use super::{Fn, R, V, no};
use agl_ir::{FloatTy, IntTy, Loc, ValTy};

const INT: ValTy = ValTy::Int(IntTy::Int);

impl Fn<'_, '_> {
    /// `owner.name` of `Rand` or `rand.Secure` on the evaluated arguments
    /// `vals`, receiver first.
    pub(super) fn rand_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        if self.m.opts.simulate.is_none() {
            return refuse();
        }
        let arg = |k: usize, ty: &ValTy| -> R<V> {
            match vals.get(k) {
                Some(v) if v.ty == *ty => Ok(v.clone()),
                _ => refuse(),
            }
        };
        match (owner, name) {
            ("Secure", "from") => arg(0, &ValTy::Io),
            ("Rand" | "Secure", "bytes") => {
                let n = arg(1, &INT)?;
                self.rand_text("bytes", Some(&n), ValTy::Bytes)
            }
            ("Secure", "hex" | "token") => {
                let n = arg(1, &INT)?;
                self.rand_text(name, Some(&n), ValTy::Str)
            }
            ("Secure", "uuid") => self.rand_text("uuid", None, ValTy::Str),
            ("Secure", "float") => {
                self.rand_decl("declare double @agl_rt_rand_float()");
                let t = self.t();
                self.line(&format!("{t} = call double @agl_rt_rand_float()"));
                Ok(V {
                    op: t,
                    ty: ValTy::Float(FloatTy::Float),
                })
            }
            ("Secure", "bool") => {
                self.rand_decl("declare i1 @agl_rt_rand_bool()");
                let t = self.t();
                self.line(&format!("{t} = call i1 @agl_rt_rand_bool()"));
                Ok(V {
                    op: t,
                    ty: ValTy::Bool,
                })
            }
            ("Secure", "int") => {
                let (low, high) = (arg(1, &INT)?, arg(2, &INT)?);
                self.rand_int(&low, &high, loc)
            }
            ("Secure", "pick" | "shuffle") => {
                let xs = match vals.get(1) {
                    Some(v) if matches!(v.ty, ValTy::List(_)) => v.clone(),
                    _ => return refuse(),
                };
                let ValTy::List(e) = &xs.ty else {
                    return refuse();
                };
                let e = (**e).clone();
                if name == "pick" {
                    self.rand_pick(&xs, &e)
                } else {
                    self.rand_shuffle(&xs, &e)
                }
            }
            _ => refuse(),
        }
    }

    fn rand_decl(&mut self, line: &str) {
        self.m.intrinsics.insert(format!("{line}\n"));
    }

    /// A new `ty` (`String` or `Bytes`) from `agl_rt_rand_{what}`, given
    /// the count `n` when there is one.
    fn rand_text(&mut self, what: &str, n: Option<&V>, ty: ValTy) -> R<V> {
        let (params, args) = match n {
            Some(n) => (", i64", format!("i64 {}", n.op)),
            None => ("", String::new()),
        };
        self.rand_decl(&format!("declare void @agl_rt_rand_{what}(ptr{params})"));
        self.text_call(&format!("agl_rt_rand_{what}"), &args, ty)
    }

    /// `int(low, high)`; `Contract` when `low > high` (decision SM-15),
    /// with `agl run`'s text.
    fn rand_int(&mut self, low: &V, high: &V, loc: Loc) -> R<V> {
        self.rand_decl("declare i1 @agl_rt_rand_int(i64, i64, ptr)");
        let out = self.alloca("i64");
        let ok = self.t();
        self.line(&format!(
            "{ok} = call i1 @agl_rt_rand_int(i64 {}, i64 {}, ptr {out})",
            low.op, high.op
        ));
        let (bad, got) = (self.label("rbad"), self.label("rok"));
        self.line(&format!("br i1 {ok}, label %{got}, label %{bad}"));
        self.start(&bad);
        let mut msg = self.lit(b"`low <= high` is false; low = ");
        let shown = self.show(low, Some(loc))?;
        msg = self.concat(&msg, &shown)?;
        let sep = self.lit(b", high = ");
        msg = self.concat(&msg, &sep)?;
        let shown = self.show(high, Some(loc))?;
        msg = self.concat(&msg, &shown)?;
        let kind = self.m.cstr("Contract");
        let at = self.m.loc(loc);
        let p = self.spill(&msg)?;
        self.line(&format!(
            "call void @agl_rt_trap(ptr {kind}, ptr {p}, i32 {at})"
        ));
        self.release_at(&p, &ValTy::Str)?;
        self.raise()?;
        self.start(&got);
        self.load(INT, &out)
    }

    /// `pick(items)`: `Some` of the drawn element, retained; `None`, with
    /// no draw, for an empty list (decision RN-4).
    fn rand_pick(&mut self, xs: &V, e: &ValTy) -> R<V> {
        self.rand_decl("declare i64 @agl_rt_rand_index(i64)");
        let n = self.list_len(&xs.op);
        let i = self.t();
        self.line(&format!("{i} = call i64 @agl_rt_rand_index(i64 {n})"));
        let ok = self.t();
        self.line(&format!("{ok} = icmp sge i64 {i}, 0"));
        self.opt_elem(&xs.op, e, &ok, &i)
    }

    /// `shuffle(items)`: a shuffled copy, its elements retained as a
    /// list copy's are (decision RN-4).
    fn rand_shuffle(&mut self, xs: &V, e: &ValTy) -> R<V> {
        self.rand_decl("declare void @agl_rt_rand_shuffle(ptr, i64)");
        let n = self.list_len(&xs.op);
        let out = self.new_list(e, &n)?;
        self.copy_elems(&xs.op, "0", &out, "0", &n, e)?;
        self.set_len(&out, &n);
        let es = self.esize(e)?;
        self.line(&format!(
            "call void @agl_rt_rand_shuffle(ptr {out}, i64 {es})"
        ));
        Ok(V {
            op: out,
            ty: xs.ty.clone(),
        })
    }
}
