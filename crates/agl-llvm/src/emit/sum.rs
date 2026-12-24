//! The `Option` and `Result` members (DOC-SPEC 13; design 713), as
//! `agl-interp`'s natives compute them. A member that takes a function
//! calls it at its own site, where `agl-interp`'s `call_value` opens the
//! frame.

use super::{Fn, R, V, no};
use agl_ir::{Loc, ValTy};

impl Fn<'_, '_> {
    /// The tag of sum `v`.
    pub(super) fn tag(&mut self, v: &V) -> R<String> {
        let l = self.lty(&v.ty)?;
        let t = self.t();
        self.line(&format!("{t} = extractvalue {l} {}, 0", v.op));
        Ok(t)
    }

    /// The one field of variant `variant` of sum `v`.
    pub(super) fn payload(&mut self, v: &V, variant: usize) -> R<V> {
        let ValTy::Named { ty: decl, .. } = &v.ty else {
            return no("a payload of a value that is no sum", None);
        };
        let decl = *decl;
        let fs = self.m.fields(&v.ty, Some(variant))?;
        let Some(ft) = fs.first().cloned() else {
            return no("a payload of a variant with no field", None);
        };
        let sl = self.m.strukt(&fs, Some(decl), 0)?.0;
        let l = self.lty(&v.ty)?;
        let p = self.spill(v)?;
        let pay = self.t();
        self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
        let fp = self.t();
        self.line(&format!(
            "{fp} = getelementptr {sl}, ptr {pay}, i32 0, i32 0"
        ));
        let at = if self.m.boxed(decl, &ft) {
            self.unbox(&fp)
        } else {
            fp
        };
        self.load(ft, &at)
    }

    /// As [`Fn::payload`], moved out of `v`, which the caller owns and does
    /// not use again: a payload in a box takes its own counts, and the box
    /// goes with `v`.
    pub(super) fn payload_moved(&mut self, v: &V, variant: usize) -> R<V> {
        let p = self.payload(v, variant)?;
        if let ValTy::Named { ty, .. } = &v.ty
            && self.m.boxed(*ty, &p.ty)
        {
            self.retain(&p)?;
            self.release(v)?;
        }
        Ok(p)
    }

    /// `arm(0)` when `v`'s tag is 0, else `arm(1)`; joined as `out`.
    fn by_tag(
        &mut self,
        v: &V,
        out: &ValTy,
        mut arm: impl FnMut(&mut Self, usize) -> R<V>,
    ) -> R<V> {
        let tag = self.tag(v)?;
        let first = self.t();
        self.line(&format!("{first} = icmp eq i32 {tag}, 0"));
        let (a, b, end) = (self.label("tag0"), self.label("tag1"), self.label("tagend"));
        let ol = self.lty(out)?;
        let slot = self.alloca(&ol);
        self.line(&format!("br i1 {first}, label %{a}, label %{b}"));
        for (k, lbl) in [(0, &a), (1, &b)] {
            self.start(lbl);
            let r = arm(self, k)?;
            if matches!(r.ty, ValTy::Never) {
                continue;
            }
            let r = self.coerce(r, out, None)?;
            self.line(&format!("store {ol} {}, ptr {slot}", r.op));
            self.br(&end);
        }
        self.start(&end);
        self.load(out.clone(), &slot)
    }

    /// `v`, a `Result`, as type `out` with variant 1 and the same error,
    /// retained (BK-15), and return trace.
    fn err_again(&mut self, v: &V, out: &ValTy) -> R<V> {
        let e = self.payload(v, 1)?;
        self.retain(&e)?;
        let r = self.build(out, Some(1), &[e])?;
        let (vl, ol) = (self.lty(&v.ty)?, self.lty(out)?);
        let tr = self.t();
        self.line(&format!("{tr} = extractvalue {vl} {}, 2", v.op));
        let w = self.t();
        self.line(&format!("{w} = insertvalue {ol} {}, %trace {tr}, 2", r.op));
        Ok(V {
            op: w,
            ty: out.clone(),
        })
    }

    fn named(&self, ty: u32, args: Vec<ValTy>) -> ValTy {
        ValTy::Named { ty, args }
    }

    /// The `Option` and `Result` members.
    pub(super) fn sum_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let Some(x) = vals.first().cloned() else {
            return refuse();
        };
        let ValTy::Named { args, .. } = &x.ty else {
            return refuse();
        };
        let args = args.clone();
        let arg = vals.get(1).cloned();
        let fn_ret = |f: &Option<V>| match f.as_ref().map(|f| &f.ty) {
            Some(ValTy::Fn(_, r)) => Some((**r).clone()),
            _ => None,
        };
        let (option, result) = (self.m.prog.prelude.option, self.m.prog.prelude.result);
        let bool_of = |me: &mut Self, want: usize| -> R<V> {
            let tag = me.tag(&x)?;
            let r = me.t();
            me.line(&format!("{r} = icmp eq i32 {tag}, {want}"));
            Ok(V {
                op: r,
                ty: ValTy::Bool,
            })
        };
        let first = args.first().cloned().unwrap_or(ValTy::Unit);
        match (owner, name) {
            ("Option", "is_some") | ("Result", "is_ok") => bool_of(self, 0),
            ("Option", "is_none") | ("Result", "is_err") => bool_of(self, 1),
            ("Option" | "Result", "or") => {
                let Some(d) = arg else { return refuse() };
                self.by_tag(&x, &first, |me, k| {
                    if k == 0 {
                        me.payload(&x, 0)
                    } else {
                        Ok(d.clone())
                    }
                })
            }
            ("Option", "map") => {
                let (Some(f), Some(r)) = (arg.clone(), fn_ret(&arg)) else {
                    return refuse();
                };
                let out = self.named(option, vec![r]);
                self.by_tag(&x, &out.clone(), |me, k| {
                    if k == 1 {
                        return me.build(&out, Some(1), &[]);
                    }
                    let p = me.payload(&x, 0)?;
                    let y = me.apply(&f, &[p], loc)?;
                    if matches!(y.ty, ValTy::Never) {
                        return Ok(y);
                    }
                    me.build(&out, Some(0), &[y])
                })
            }
            ("Option", "and_then") => {
                let (Some(f), Some(out)) = (arg.clone(), fn_ret(&arg)) else {
                    return refuse();
                };
                self.by_tag(&x, &out.clone(), |me, k| {
                    if k == 1 {
                        return me.build(&out, Some(1), &[]);
                    }
                    let p = me.payload(&x, 0)?;
                    me.apply(&f, &[p], loc)
                })
            }
            ("Option", "ok_or") => {
                let Some(e) = arg else { return refuse() };
                let out = self.named(result, vec![first, e.ty.clone()]);
                // Both arms store a value they did not allocate (BK-15).
                self.by_tag(&x, &out.clone(), |me, k| {
                    if k == 1 {
                        me.retain(&e)?;
                        return me.build(&out, Some(1), std::slice::from_ref(&e));
                    }
                    let p = me.payload(&x, 0)?;
                    me.retain(&p)?;
                    me.build(&out, Some(0), &[p])
                })
            }
            ("Result", "ok") => {
                let out = self.named(option, vec![first]);
                self.by_tag(&x, &out.clone(), |me, k| {
                    if k == 1 {
                        return me.build(&out, Some(1), &[]);
                    }
                    let p = me.payload(&x, 0)?;
                    me.retain(&p)?;
                    me.build(&out, Some(0), &[p])
                })
            }
            ("Result", "map") => {
                let (Some(f), Some(r)) = (arg.clone(), fn_ret(&arg)) else {
                    return refuse();
                };
                let err = args.get(1).cloned().unwrap_or(ValTy::Unit);
                let out = self.named(result, vec![r, err]);
                self.by_tag(&x, &out.clone(), |me, k| {
                    if k == 1 {
                        return me.err_again(&x, &out);
                    }
                    let p = me.payload(&x, 0)?;
                    let y = me.apply(&f, &[p], loc)?;
                    if matches!(y.ty, ValTy::Never) {
                        return Ok(y);
                    }
                    me.build(&out, Some(0), &[y])
                })
            }
            ("Result", "and_then") => {
                let (Some(f), Some(out)) = (arg.clone(), fn_ret(&arg)) else {
                    return refuse();
                };
                self.by_tag(&x, &out.clone(), |me, k| {
                    if k == 1 {
                        return me.err_again(&x, &out);
                    }
                    let p = me.payload(&x, 0)?;
                    me.apply(&f, &[p], loc)
                })
            }
            ("Result", "map_err") => {
                let (Some(f), Some(r)) = (arg.clone(), fn_ret(&arg)) else {
                    return refuse();
                };
                let out = self.named(result, vec![first, r]);
                let (xl, ol) = (self.lty(&x.ty)?, self.lty(&out)?);
                self.by_tag(&x, &out.clone(), |me, k| {
                    if k == 0 {
                        let p = me.payload(&x, 0)?;
                        me.retain(&p)?;
                        return me.build(&out, Some(0), &[p]);
                    }
                    let e = me.payload(&x, 1)?;
                    let y = me.apply(&f, &[e], loc)?;
                    if matches!(y.ty, ValTy::Never) {
                        return Ok(y);
                    }
                    let r = me.build(&out, Some(1), &[y])?;
                    let tr = me.t();
                    me.line(&format!("{tr} = extractvalue {xl} {}, 2", x.op));
                    let w = me.t();
                    me.line(&format!("{w} = insertvalue {ol} {}, %trace {tr}, 2", r.op));
                    Ok(V {
                        op: w,
                        ty: out.clone(),
                    })
                })
            }
            _ => refuse(),
        }
    }
}
