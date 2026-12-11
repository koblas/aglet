//! Per-type helpers the runtime and the emitted code call through a
//! pointer (design 713): `retain` (BK-15's count rule), structural `eq`
//! (`agl-interp`'s value equality) and `cmp` (the order a std member
//! sorts by: the built-in total order, or a package `cmp`).
//!
//! Helper `k` is `@h<k>`, queued on first use and emitted once:
//! - retain: `void (ptr value)`, adds an owner to each counted buffer the
//!   value holds directly (a list's elements are its own).
//! - eq: `i1 (ptr a, ptr b)`.
//! - cmp: `i32 (ptr ctx, ptr a, ptr b)`, negative, zero or positive. For a
//!   package `cmp`, `ctx` is the location index of the member that
//!   orders, its frame's call site, as `agl-interp`'s `order` opens it.
//!   A cmp reads only the value at the start of what `a` and `b` point
//!   to, so it also orders `(key, item)` pairs by their key.

use super::{Fn, Module, R, V, closure::FN_LTY, has_param, no};
use agl_ir::{OrdBy, Shape, ValTy};
use std::fmt::Write as _;

/// The fields of a value, each a pointer and its type, per variant; and
/// where the tag is, for a sum or union.
type Parts = (Option<String>, Vec<Vec<(String, ValTy)>>);

/// What a helper computes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Helper {
    Retain,
    Eq,
    Cmp(OrdBy),
}

impl Module<'_> {
    /// The name `@h<k>` of helper `kind` for type `t`, queued on first use.
    pub(super) fn helper(&mut self, kind: Helper, t: &ValTy) -> String {
        let key = (kind, t.clone());
        let k = match self.helpers.iter().position(|h| *h == key) {
            Some(k) => k,
            None => {
                self.helpers.push(key);
                self.helper_queue.push(self.helpers.len() - 1);
                self.helpers.len() - 1
            }
        };
        format!("@h{k}")
    }

    /// Whether a value of type `t` holds a counted buffer outside a box.
    pub(super) fn counted(&self, t: &ValTy) -> bool {
        let mut seen: Vec<ValTy> = Vec::new();
        let mut todo = vec![t.clone()];
        while let Some(t) = todo.pop() {
            match &t {
                ValTy::List(_) | ValTy::Map(..) | ValTy::Set(_) | ValTy::Seq(_) | ValTy::Fn(..) => {
                    return true;
                }
                ValTy::Tuple(ts) | ValTy::Union(ts) => todo.extend(ts.iter().cloned()),
                ValTy::Named { ty, .. } => {
                    if seen.contains(&t) || seen.len() > super::MAX_DEPTH {
                        continue;
                    }
                    seen.push(t.clone());
                    let Some(info) = self.prog.types.get(*ty as usize) else {
                        continue;
                    };
                    for v in 0..info.field_tys.len() {
                        let Ok(fs) = self.fields(&t, Some(v)) else {
                            continue;
                        };
                        for f in fs {
                            if !self.boxed(*ty, &f) {
                                todo.push(f);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }
}

impl Fn<'_, '_> {
    /// Adds an owner to the buffer at pointer `p` (its count word).
    pub(super) fn inc(&mut self, p: &str) {
        let c = self.t();
        self.line(&format!("{c} = load i64, ptr {p}"));
        let n = self.t();
        self.line(&format!("{n} = add i64 {c}, 1"));
        self.line(&format!("store i64 {n}, ptr {p}"));
    }

    /// Drops an owner from the buffer at pointer `p`; never frees (BK-15).
    pub(super) fn dec(&mut self, p: &str) {
        let c = self.t();
        self.line(&format!("{c} = load i64, ptr {p}"));
        let n = self.t();
        self.line(&format!("{n} = sub i64 {c}, 1"));
        self.line(&format!("store i64 {n}, ptr {p}"));
    }

    /// Retains value `v`: an owning position took a value it did not
    /// allocate (BK-15).
    pub(super) fn retain(&mut self, v: &V) -> R<()> {
        match &v.ty {
            ValTy::List(_) | ValTy::Map(..) | ValTy::Set(_) => {
                let p = v.op.clone();
                self.inc(&p);
            }
            t if self.m.counted(t) => {
                let t = t.clone();
                let p = self.spill(v)?;
                self.retain_at(&p, &t)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// The retain helper of `t` as a call operand, `null` when a value of
    /// `t` holds no count.
    pub(super) fn retain_fn(&mut self, t: &ValTy) -> String {
        if self.m.counted(t) {
            self.m.helper(Helper::Retain, t)
        } else {
            "null".into()
        }
    }

    /// Retains the value of type `t` at pointer `p`.
    fn retain_at(&mut self, p: &str, t: &ValTy) -> R<()> {
        if !self.m.counted(t) {
            return Ok(());
        }
        match t {
            ValTy::List(_) | ValTy::Map(..) | ValTy::Set(_) => {
                let b = self.t();
                self.line(&format!("{b} = load ptr, ptr {p}"));
                self.inc(&b);
            }
            ValTy::Fn(..) | ValTy::Seq(_) => {
                let env = self.t();
                self.line(&format!(
                    "{env} = getelementptr {FN_LTY}, ptr {p}, i32 0, i32 1"
                ));
                let e = self.t();
                self.line(&format!("{e} = load ptr, ptr {env}"));
                let null = self.t();
                self.line(&format!("{null} = icmp eq ptr {e}, null"));
                let (yes, done) = (self.label("env"), self.label("envdone"));
                self.line(&format!("br i1 {null}, label %{done}, label %{yes}"));
                self.start(&yes);
                self.inc(&e);
                self.br(&done);
                self.start(&done);
            }
            _ => {
                let h = self.m.helper(Helper::Retain, t);
                self.line(&format!("call void {h}(ptr {p})"));
            }
        }
        Ok(())
    }
}

/// Whether `t` is itself a counted buffer or a function value, retained
/// without looking at fields.
fn direct(t: &ValTy) -> bool {
    matches!(
        t,
        ValTy::List(_) | ValTy::Map(..) | ValTy::Set(_) | ValTy::Seq(_) | ValTy::Fn(..)
    )
}

impl Fn<'_, '_> {
    /// The pointers to the fields of the value of type `t` at `p`, each
    /// with its type, for each variant (one for a record or tuple), after
    /// following a box; and where the variant's tag is, for a sum.
    fn parts(&mut self, p: &str, t: &ValTy) -> R<Parts> {
        let l = self.lty(t)?;
        match t {
            ValTy::Tuple(ts) => {
                let mut out = Vec::new();
                for (i, ft) in ts.iter().enumerate() {
                    let fp = self.t();
                    self.line(&format!(
                        "{fp} = getelementptr {l}, ptr {p}, i32 0, i32 {i}"
                    ));
                    out.push((fp, ft.clone()));
                }
                Ok((None, vec![out]))
            }
            ValTy::Union(ms) => {
                let pay = self.t();
                self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
                let vs = ms.iter().map(|m| vec![(pay.clone(), m.clone())]).collect();
                Ok((Some(p.to_string()), vs))
            }
            ValTy::Named { ty: decl, .. } => {
                let decl = *decl;
                let info = self.m.type_info(decl)?;
                let (sum, n) = match &info.shape {
                    Shape::Record(_) => (false, 1),
                    Shape::Sum(vs) => (true, vs.len()),
                    _ => return no(format!("a value of type `{}`", info.name), None),
                };
                let mut out = Vec::new();
                for v in 0..n {
                    let fs = self.m.fields(t, sum.then_some(v))?;
                    let (sl, base) = if sum {
                        let pay = self.t();
                        self.line(&format!("{pay} = getelementptr {l}, ptr {p}, i32 0, i32 1"));
                        (self.m.strukt(&fs, Some(decl), 0)?.0, pay)
                    } else {
                        (l.clone(), p.to_string())
                    };
                    let mut fps = Vec::new();
                    for (i, ft) in fs.iter().enumerate() {
                        let fp = self.t();
                        self.line(&format!(
                            "{fp} = getelementptr {sl}, ptr {base}, i32 0, i32 {i}"
                        ));
                        let at = if self.m.boxed(decl, ft) {
                            let b = self.t();
                            self.line(&format!("{b} = load ptr, ptr {fp}"));
                            b
                        } else {
                            fp
                        };
                        fps.push((at, ft.clone()));
                    }
                    out.push(fps);
                }
                Ok((sum.then(|| p.to_string()), out))
            }
            other => no(format!("a value of type `{}`", self.m.show_ty(other)), None),
        }
    }

    /// Runs `each` on the fields of the variant the value at `p` holds.
    fn by_variant(
        &mut self,
        p: &str,
        t: &ValTy,
        mut each: impl FnMut(&mut Self, &[(String, ValTy)]) -> R<()>,
    ) -> R<()> {
        let (tag, vs) = self.parts(p, t)?;
        let Some(tp) = tag else {
            if let Some(fs) = vs.first() {
                each(self, fs)?;
            }
            return Ok(());
        };
        let tag = self.t();
        self.line(&format!("{tag} = load i32, ptr {tp}"));
        let end = self.label("vend");
        for (i, fs) in vs.iter().enumerate() {
            let (this, next) = (self.label("var"), self.label("vnext"));
            let is = self.t();
            self.line(&format!("{is} = icmp eq i32 {tag}, {i}"));
            self.line(&format!("br i1 {is}, label %{this}, label %{next}"));
            self.start(&this);
            each(self, fs)?;
            self.br(&end);
            self.start(&next);
        }
        self.br(&end);
        self.start(&end);
        Ok(())
    }

    /// `a == b` for values of type `t` at pointers `a` and `b`, as an `i1`.
    pub(super) fn eq_at(&mut self, a: &str, b: &str, t: &ValTy) -> R<String> {
        let t = t.clone();
        let l = self.lty(&t)?;
        let load2 = |me: &mut Self| {
            let (x, y) = (me.t(), me.t());
            me.line(&format!("{x} = load {l}, ptr {a}"));
            me.line(&format!("{y} = load {l}, ptr {b}"));
            (x, y)
        };
        Ok(match &t {
            ValTy::Unit | ValTy::Never => "true".into(),
            ValTy::Int(_) | ValTy::Bool => {
                let (x, y) = load2(self);
                let r = self.t();
                self.line(&format!("{r} = icmp eq {l} {x}, {y}"));
                r
            }
            ValTy::Float(_) => {
                let (x, y) = load2(self);
                self.float_eq(&l, &x, &y)
            }
            ValTy::Str | ValTy::Bytes => {
                let r = self.t();
                self.line(&format!("{r} = call i1 @agl_rt_str_eq(ptr {a}, ptr {b})"));
                r
            }
            _ => {
                let h = self.m.helper(Helper::Eq, &t);
                let r = self.t();
                self.line(&format!("{r} = call i1 {h}(ptr {a}, ptr {b})"));
                r
            }
        })
    }

    /// `a == b` for values `a` and `b` of one type.
    pub(super) fn eq_values(&mut self, a: &V, b: &V) -> R<String> {
        let (pa, pb) = (self.spill(a)?, self.spill(b)?);
        self.eq_at(&pa, &pb, &a.ty)
    }

    /// The body of eq helper for `t`: `%a`, `%b` to `%r`, an `i1` slot.
    fn eq_body(&mut self, t: &ValTy) -> R<()> {
        self.line("store i1 false, ptr %r");
        let done = self.label("eqdone");
        match t {
            ValTy::List(e) => {
                let (la, lb) = (self.t(), self.t());
                self.line(&format!("{la} = load ptr, ptr %a"));
                self.line(&format!("{lb} = load ptr, ptr %b"));
                let (na, nb) = (self.list_len(&la), self.list_len(&lb));
                let same = self.t();
                self.line(&format!("{same} = icmp eq i64 {na}, {nb}"));
                let go = self.label("eqitems");
                self.line(&format!("br i1 {same}, label %{go}, label %{done}"));
                self.start(&go);
                let e = (**e).clone();
                let lb2 = lb.clone();
                self.each(&la, &e, None, |me, _, i, _| {
                    let pa = me.elem_ptr_of(&la, &e, i)?;
                    let pb = me.elem_ptr_of(&lb2, &e, i)?;
                    let q = me.eq_at(&pa, &pb, &e)?;
                    let more = me.label("eqmore");
                    me.line(&format!("br i1 {q}, label %{more}, label %{done}"));
                    me.start(&more);
                    Ok(())
                })?;
                self.line("store i1 true, ptr %r");
                self.br(&done);
            }
            ValTy::Map(..) | ValTy::Set(_) => {
                // Entries compared in key order, by the eq of a tuple of
                // their parts (a one-item tuple has its item's layout).
                let e = match t {
                    ValTy::Map(k, v) => ValTy::Tuple(vec![(**k).clone(), (**v).clone()]),
                    ValTy::Set(x) => ValTy::Tuple(vec![(**x).clone()]),
                    _ => return no("a tree that is no Map or Set", None),
                };
                let h = self.m.helper(Helper::Eq, &e);
                let (ta, tb) = (self.t(), self.t());
                self.line(&format!("{ta} = load ptr, ptr %a"));
                self.line(&format!("{tb} = load ptr, ptr %b"));
                let q = self.t();
                self.line(&format!(
                    "{q} = call i1 @agl_rt_tree_eq(ptr {ta}, ptr {tb}, ptr {h})"
                ));
                self.line(&format!("store i1 {q}, ptr %r"));
                self.br(&done);
            }
            _ => {
                let (tag_a, va) = self.parts("%a", t)?;
                let (tag_b, vb) = self.parts("%b", t)?;
                if let (Some(ta), Some(tb)) = (tag_a, tag_b) {
                    let (x, y) = (self.t(), self.t());
                    self.line(&format!("{x} = load i32, ptr {ta}"));
                    self.line(&format!("{y} = load i32, ptr {tb}"));
                    let same = self.t();
                    self.line(&format!("{same} = icmp eq i32 {x}, {y}"));
                    for (i, (fa, fb)) in va.iter().zip(&vb).enumerate() {
                        let (this, next) = (self.label("eqv"), self.label("eqnext"));
                        let is = self.t();
                        self.line(&format!("{is} = icmp eq i32 {x}, {i}"));
                        let both = self.t();
                        self.line(&format!("{both} = and i1 {is}, {same}"));
                        self.line(&format!("br i1 {both}, label %{this}, label %{next}"));
                        self.start(&this);
                        self.eq_fields(fa, fb, &done)?;
                        self.start(&next);
                    }
                    self.br(&done);
                } else if let (Some(fa), Some(fb)) = (va.first(), vb.first()) {
                    self.eq_fields(fa, fb, &done)?;
                } else {
                    self.br(&done);
                }
            }
        }
        self.start(&done);
        Ok(())
    }

    /// Compares field by field; all equal stores true in `%r`. Ends the
    /// block, branching to `done`.
    fn eq_fields(&mut self, fa: &[(String, ValTy)], fb: &[(String, ValTy)], done: &str) -> R<()> {
        for ((pa, t), (pb, _)) in fa.iter().zip(fb) {
            let q = self.eq_at(pa, pb, t)?;
            let more = self.label("eqf");
            self.line(&format!("br i1 {q}, label %{more}, label %{done}"));
            self.start(&more);
        }
        self.line("store i1 true, ptr %r");
        self.br(done);
        Ok(())
    }

    /// The body of a cmp helper for `t` ordered by `ord`: `%a`, `%b` to
    /// `%r`, an `i32` slot.
    fn cmp_body(&mut self, t: &ValTy, ord: OrdBy) -> R<()> {
        let l = self.lty(t)?;
        if let OrdBy::Func(f) = ord {
            let callee = self.m.func(f)?;
            let contracted = callee.contract.is_some();
            let rt = callee.types.as_ref().map(|ts| ts.ret.clone());
            let Some(rt) = rt else {
                return no(
                    format!("`{}`, which lowering does not type", callee.name),
                    None,
                );
            };
            let rl = self.lty(&rt)?;
            let (x, y) = (self.t(), self.t());
            self.line(&format!("{x} = load {l}, ptr %a"));
            self.line(&format!("{y} = load {l}, ptr %b"));
            let site = self.t();
            self.line(&format!("{site} = ptrtoint ptr %ctx to i32"));
            let extra = if contracted {
                format!(", i32 {site}, i64 0")
            } else {
                String::new()
            };
            self.line(&format!("call void @agl_rt_push(i32 {site})"));
            let o = self.t();
            self.line(&format!("{o} = call {rl} @f{f}({l} {x}, {l} {y}{extra})"));
            self.line("call void @agl_rt_pop()");
            // `Less`, `Equal`, `Greater` are variants 0, 1 and 2.
            let tag = self.t();
            self.line(&format!("{tag} = extractvalue {rl} {o}, 0"));
            let r = self.t();
            self.line(&format!("{r} = sub i32 {tag}, 1"));
            self.line(&format!("store i32 {r}, ptr %r"));
            return Ok(());
        }
        let (lt, gt) = match t {
            ValTy::Int(i) => {
                let (x, y) = (self.t(), self.t());
                self.line(&format!("{x} = load {l}, ptr %a"));
                self.line(&format!("{y} = load {l}, ptr %b"));
                let s = if super::signed(*i) { "s" } else { "u" };
                let (lt, gt) = (self.t(), self.t());
                self.line(&format!("{lt} = icmp {s}lt {l} {x}, {y}"));
                self.line(&format!("{gt} = icmp {s}gt {l} {x}, {y}"));
                (lt, gt)
            }
            ValTy::Float(_) => {
                let (x, y) = (self.t(), self.t());
                self.line(&format!("{x} = load {l}, ptr %a"));
                self.line(&format!("{y} = load {l}, ptr %b"));
                let lt = self.float_lt(&l, &x, &y);
                let gt = self.float_lt(&l, &y, &x);
                (lt, gt)
            }
            ValTy::Str | ValTy::Bytes => {
                let c = self.t();
                self.line(&format!("{c} = call i32 @agl_rt_str_cmp(ptr %a, ptr %b)"));
                self.line(&format!("store i32 {c}, ptr %r"));
                return Ok(());
            }
            other => return no(format!("an order of `{}`", self.m.show_ty(other)), None),
        };
        let a = self.t();
        self.line(&format!("{a} = select i1 {gt}, i32 1, i32 0"));
        let r = self.t();
        self.line(&format!("{r} = select i1 {lt}, i32 -1, i32 {a}"));
        self.line(&format!("store i32 {r}, ptr %r"));
        Ok(())
    }

    /// Helper `k`'s definition.
    pub(super) fn helper_def(m: &mut Module<'_>, k: usize) -> R<String> {
        let Some((kind, t)) = m.helpers.get(k).cloned() else {
            return no("a helper that does not exist", None);
        };
        if has_param(&t) {
            return no("a helper of a generic type", None);
        }
        let Some(main) = m.prog.main else {
            return no("a program with no `main`", None);
        };
        let f = m.func(main.func)?;
        let mut me = Fn::blank(m, main.func, f, Vec::new(), ValTy::Unit);
        let (sig, slot, ret) = match kind {
            Helper::Retain if direct(&t) => {
                me.retain_at("%p", &t)?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::Retain => {
                me.by_variant("%p", &t, |me, fs| {
                    for (p, ft) in fs {
                        me.retain_at(p, ft)?;
                    }
                    Ok(())
                })?;
                ("void @h{k}(ptr %p)", None, "ret void".to_string())
            }
            Helper::Eq => {
                me.eq_body(&t)?;
                ("i1 @h{k}(ptr %a, ptr %b)", Some("i1"), String::new())
            }
            Helper::Cmp(ord) => {
                me.cmp_body(&t, ord)?;
                (
                    "i32 @h{k}(ptr %ctx, ptr %a, ptr %b)",
                    Some("i32"),
                    String::new(),
                )
            }
        };
        let mut out = String::new();
        let sig = sig.replace("{k}", &k.to_string());
        let _ = writeln!(out, "define private {sig} #0 {{\nentry:");
        if let Some(sl) = slot {
            let _ = writeln!(out, "  %r = alloca {sl}");
            me.line(&format!("%rv = load {sl}, ptr %r"));
            me.line(&format!("ret {sl} %rv"));
        } else {
            me.line(&ret);
        }
        out.push_str(&me.allocas);
        out.push_str(&me.body);
        out.push_str("}\n\n");
        Ok(out)
    }
}
