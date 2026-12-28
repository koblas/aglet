//! `List` (DOC-SPEC 15 lowering table, "List"; DOC-SPEC 13 members;
//! design 713): a pointer to `{ i64 count, i64 len, i64 cap, [0 x T] }`.
//! Writes go through `agl_rt_list_unique`/`agl_rt_list_reserve`, which
//! copy a shared buffer once (BK-15). Members that take a function are
//! loops here, calling it at the member's own site as `agl-interp`'s
//! `call_value` does; a member that builds a buffer from existing
//! elements retains each.

use super::helper::{Helper, int_order};
use super::task::{CALL_STRIP, Passes};
use super::{Fn, Loop, Module, R, V, no, record_names};
use agl_ir::walk::read_root;
use agl_ir::{Arg, Expr, IntTy, ItemRelease, Loc, OrdBy, Place, TypeId, ValTy};

const INT: ValTy = ValTy::Int(IntTy::Int);

impl Fn<'_, '_> {
    /// The LLVM type of a list buffer of `e`.
    fn buf_lty(&self, e: &ValTy) -> R<String> {
        Ok(format!("{{ i64, i64, i64, [0 x {}] }}", self.lty(e)?))
    }

    /// The size in bytes of an element of type `e`, as an operand.
    pub(super) fn esize(&mut self, e: &ValTy) -> R<String> {
        let l = self.lty(e)?;
        let p = self.t();
        self.line(&format!("{p} = getelementptr {l}, ptr null, i32 1"));
        let n = self.t();
        self.line(&format!("{n} = ptrtoint ptr {p} to i64"));
        Ok(n)
    }

    /// The length of list buffer `l`.
    pub(super) fn list_len(&mut self, l: &str) -> String {
        let p = self.t();
        self.line(&format!("{p} = getelementptr i64, ptr {l}, i32 1"));
        let n = self.t();
        self.line(&format!("{n} = load i64, ptr {p}"));
        n
    }

    pub(super) fn set_len(&mut self, l: &str, n: &str) {
        let p = self.t();
        self.line(&format!("{p} = getelementptr i64, ptr {l}, i32 1"));
        self.line(&format!("store i64 {n}, ptr {p}"));
    }

    /// A pointer to element `i` of list buffer `l` of `e`.
    pub(super) fn elem_ptr_of(&mut self, l: &str, e: &ValTy, i: &str) -> R<String> {
        let bl = self.buf_lty(e)?;
        let p = self.t();
        self.line(&format!(
            "{p} = getelementptr {bl}, ptr {l}, i32 0, i32 3, i64 {i}"
        ));
        Ok(p)
    }

    pub(super) fn elem(&mut self, l: &str, e: &ValTy, i: &str) -> R<V> {
        let p = self.elem_ptr_of(l, e, i)?;
        self.load(e.clone(), &p)
    }

    /// A new list buffer of `e` with room for `cap` elements, empty.
    pub(super) fn new_list(&mut self, e: &ValTy, cap: &str) -> R<String> {
        let es = self.esize(e)?;
        let l = self.t();
        self.line(&format!(
            "{l} = call ptr @agl_rt_list_new(i64 {cap}, i64 {es})"
        ));
        Ok(l)
    }

    /// List buffer `l` of `e`, being built, spilled to a place for
    /// [`Fn::guarded`]: the place and the list's type.
    fn building(&mut self, l: &str, e: &ValTy) -> R<(String, ValTy)> {
        let t = ValTy::List(Box::new(e.clone()));
        let p = self.spill(&V {
            op: l.to_string(),
            ty: t.clone(),
        })?;
        Ok((p, t))
    }

    /// Stores `v` as element `i` of `l`.
    pub(super) fn put(&mut self, l: &str, e: &ValTy, i: &str, v: &V) -> R<()> {
        let p = self.elem_ptr_of(l, e, i)?;
        let el = self.lty(e)?;
        self.line(&format!("store {el} {}, ptr {p}", v.op));
        Ok(())
    }

    /// A write in place stored the value at `v`, of type `t`, into the
    /// counted object `into`: when that is marked, so is what `v` holds
    /// (GT-7). A plain count's test is one load and a sign test.
    pub(super) fn mark_into(&mut self, into: &str, v: &str, t: &ValTy) {
        if !self.m.counted(t) {
            return;
        }
        let (c, m) = (self.t(), self.t());
        self.line(&format!("{c} = load i64, ptr {into}"));
        self.line(&format!("{m} = icmp slt i64 {c}, 0"));
        let (yes, done) = (self.label("marked"), self.label("unmarked"));
        self.line(&format!("br i1 {m}, label %{yes}, label %{done}"));
        self.start(&yes);
        let h = self.m.helper(Helper::Release, t);
        self.line(&format!("call void @agl_rt_mark_into(ptr {v}, ptr {h})"));
        self.br(&done);
        self.start(&done);
    }

    /// Emits a loop over the elements of `l`, calling `body` with each
    /// element, its index and the label that leaves the loop. With
    /// `loop_`, `break` and `continue` inside reach this loop, and an
    /// exit past it releases the count it holds, if any; while it owns `l`
    /// alone, each pass ends through `agl_rt_list_passed`, which releases
    /// the pass's element and reorders those to come, so the index `body`
    /// gets is then no position.
    pub(super) fn each(
        &mut self,
        l: &str,
        e: &ValTy,
        loop_: Option<Walked>,
        body: impl FnMut(&mut Self, V, &str, &str) -> R<()>,
    ) -> R<()> {
        self.each_from("0", l, e, loop_, body)
    }

    /// As [`Fn::each`], from element `from` on.
    fn each_from(
        &mut self,
        from: &str,
        l: &str,
        e: &ValTy,
        loop_: Option<Walked>,
        mut body: impl FnMut(&mut Self, V, &str, &str) -> R<()>,
    ) -> R<()> {
        let k = self.alloca("i64");
        self.line(&format!("store i64 {from}, ptr {k}"));
        let (head, inner, step, end) = (
            self.label("each"),
            self.label("ebody"),
            self.label("estep"),
            self.label("eend"),
        );
        self.br(&head);
        self.start(&head);
        let i = self.t();
        self.line(&format!("{i} = load i64, ptr {k}"));
        let n = self.list_len(l);
        let more = self.t();
        self.line(&format!("{more} = icmp slt i64 {i}, {n}"));
        self.line(&format!("br i1 {more}, label %{inner}, label %{end}"));
        self.start(&inner);
        let x = self.elem(l, e, &i)?;
        if let Some(w) = &loop_ {
            self.loops.push(Loop {
                cont: step.clone(),
                end: end.clone(),
                depth: self.scopes.len(),
                defers: self.defers.len(),
                count: w.count.clone(),
            });
        }
        let r = body(self, x, &i, &end);
        if loop_.is_some() {
            self.loops.pop();
        }
        r?;
        self.br(&step);
        self.start(&step);
        let nx = self.t();
        if loop_.is_some_and(|w| w.alone) {
            // Otherwise the list's own release frees its elements.
            let es = self.esize(e)?;
            let r = self.release_fn(e);
            self.line(&format!(
                "{nx} = call i64 @agl_rt_list_passed(ptr {l}, i64 {i}, i64 {es}, ptr {r})"
            ));
        } else {
            self.line(&format!("{nx} = add i64 {i}, 1"));
        }
        self.line(&format!("store i64 {nx}, ptr {k}"));
        self.br(&head);
        self.start(&end);
        Ok(())
    }

    /// A list literal; each element is in an owning position, held until
    /// the list takes it.
    pub(super) fn list_lit(&mut self, es: &[Expr], want: Option<&ValTy>) -> R<V> {
        let mut want_e = match want {
            Some(ValTy::List(e)) => Some((**e).clone()),
            _ => None,
        };
        let mut vals = Vec::new();
        let mut held = Vec::new();
        for x in es {
            let v = self.eval(x, want_e.as_ref())?;
            if matches!(v.ty, ValTy::Never) {
                self.unhold_all(held, false)?;
                return Ok(V::never());
            }
            let v = self.own(x, v)?;
            held.push(self.hold(&v)?);
            if want_e.is_none() {
                want_e = Some(v.ty.clone());
            }
            vals.push(v);
        }
        self.unhold_all(held, false)?;
        let Some(e) = want_e else {
            return no("an empty list whose type is not known here", None);
        };
        let l = self.new_list(&e, &vals.len().to_string())?;
        for (i, v) in vals.into_iter().enumerate() {
            let v = self.coerce(v, &e, None)?;
            self.put(&l, &e, &i.to_string(), &v)?;
        }
        self.set_len(&l, &es.len().to_string());
        Ok(V {
            op: l,
            ty: ValTy::List(Box::new(e)),
        })
    }

    /// The count a `for` holds on what it walks: `None` over a slot that
    /// cannot change during the loop, `Retain` over any other place,
    /// `Made` over a value the loop's header made.
    pub(super) fn traversal(&self, items: &Expr) -> Traversal {
        match items {
            Expr::Local(s) if !self.mutable.contains(s) => Traversal::None,
            x if reads_place(x) => Traversal::Retain,
            _ => Traversal::Made,
        }
    }

    /// Whether `x` reads a place ([`reads_place`]) the function may assign
    /// or pass `mut`: a pattern's bindings borrow from such a value only
    /// while they are retained, since the body may replace what the place
    /// holds. A module constant is never assigned.
    pub(super) fn assignable(&self, x: &Expr) -> bool {
        matches!(read_root(x), Some(Expr::Local(s)) if self.mutable.contains(s))
    }

    /// `for pat in items { body }` over a list: the loop owns the list
    /// while it runs as `count` says, and releases it at its end (design
    /// 714). Where each pass lets go of its item ([`Traversal::alone`]) and
    /// that can be seen, it first makes the list one it shares with no
    /// other owner, whoever held it.
    pub(super) fn for_list(
        &mut self,
        pat: &agl_ir::Pat,
        items: &V,
        count: Traversal,
        release: ItemRelease,
        body: &Expr,
    ) -> R<()> {
        let ValTy::List(e) = &items.ty else {
            return no("a `for` over this value", None);
        };
        let e = (**e).clone();
        if count == Traversal::Retain {
            self.inc(&items.op);
        }
        let alone = count.alone(release) && self.m.release_observable(&e);
        let l = if alone {
            let slot = self.take("ptr");
            self.line(&format!("store ptr {}, ptr {slot}", items.op));
            let l = self.unique(&slot, &e, None)?;
            self.give("ptr".into(), slot);
            l
        } else {
            items.op.clone()
        };
        let items = &V {
            op: l.clone(),
            ty: items.ty.clone(),
        };
        let walked = Walked {
            count: (count != Traversal::None).then(|| items.clone()),
            alone,
        };
        let pass = self.loop_open(None, body, Passes::Any)?;
        self.each(&l, &e, Some(walked), |me, x, _, _| {
            me.pass(&pass)?;
            let p = me.spill(&x)?;
            let fail = me.label("forpat");
            let ok = me.label("forok");
            me.pat(pat, &p, &e, &fail)?;
            me.br(&ok);
            me.start(&fail);
            me.line("unreachable");
            me.start(&ok);
            me.expr(body, None)?;
            Ok(())
        })?;
        if count == Traversal::None {
            return Ok(());
        }
        self.release(items)
    }

    /// The path of a `mut` receiver or argument (see [`Fn::place_path`]).
    pub(super) fn mut_path(&mut self, a: &Arg, loc: Loc) -> R<PlacePath> {
        let Arg::Mut(p) = a else {
            return no("a `mut` member on a value", Some(loc));
        };
        self.place_path(p, Some(loc))
    }

    /// The address a `mut` resource receiver names and its type:
    /// [`Fn::mut_path`] then [`Fn::place_at`], for a member that only
    /// loads the receiver. A resource record is never shared, so the walk
    /// copies nothing, its place among the arguments does not matter
    /// (BK-77), and there is no box to mark after.
    pub(super) fn place_slot(&mut self, a: &Arg, loc: Loc) -> R<(String, ValTy)> {
        let path = self.mut_path(a, loc)?;
        let (at, _) = self.place_at(&path);
        Ok((at, path.ty))
    }

    /// Place `p` walked once, emitting nothing into the block: per field
    /// its index, the record's LLVM type and, for a boxed field, the
    /// payload size and [`Fn::box_copy_fns`]; and the place's type.
    pub(super) fn place_path(&mut self, p: &Place, loc: Option<Loc>) -> R<PlacePath> {
        let mut t = self.slot_ty(p.root);
        let mut steps = Vec::new();
        for name in &p.fields {
            let (index, decl, ft) = self.place_field(&t, name, loc)?;
            let record = self.lty(&t)?;
            let boxed = if self.m.boxed(decl, &ft) {
                let size = self.m.layout(&ft, 0)?.1;
                Some((size, self.box_copy_fns(&ft)))
            } else {
                None
            };
            steps.push(Step {
                index,
                record,
                boxed,
            });
            t = ft;
        }
        Ok(PlacePath {
            root: p.root,
            steps,
            ty: t,
        })
    }

    /// The address `path` names and the last box it passes through: each
    /// boxed field on the way is made unique, outside in
    /// (`agl_rt_box_unique`), so a write there lands where only this owner
    /// sees it (DOC-SPEC 10 rule 3, Copies table). A caller evaluates every
    /// other argument first (BK-77) and, after its write, marks the place
    /// when the last box is marked ([`Fn::mark_into`], GT-7).
    pub(super) fn place_at(&mut self, path: &PlacePath) -> (String, Option<String>) {
        self.walk_place(path, true)
    }

    /// The address `path` names, to read: no box is made unique, so another
    /// owner may share it.
    pub(super) fn place_read(&mut self, path: &PlacePath) -> String {
        self.walk_place(path, false).0
    }

    /// The walk of [`Fn::place_at`], which makes each box unique when
    /// `write` is set.
    fn walk_place(&mut self, path: &PlacePath, write: bool) -> (String, Option<String>) {
        let mut at = format!("%s{}", path.root);
        let mut last = None;
        for s in &path.steps {
            let mut g = self.t();
            self.line(&format!(
                "{g} = getelementptr {}, ptr {at}, i32 0, i32 {}",
                s.record, s.index
            ));
            if let Some((size, fns)) = &s.boxed {
                if write {
                    self.line(&format!(
                        "call void @agl_rt_box_unique(ptr {g}, i64 {size}, {fns})"
                    ));
                }
                let b = self.t();
                self.line(&format!("{b} = load ptr, ptr {g}"));
                g = self.t();
                self.line(&format!("{g} = getelementptr i8, ptr {b}, i64 8"));
                last = Some(b);
            }
            at = g;
        }
        (at, last)
    }

    /// After a write of the place at `at`, of type `t`, whose path's last
    /// box is `last`: marks what the place holds when the box is marked.
    pub(super) fn mark_place(&mut self, last: Option<&str>, at: &str, t: &ValTy) {
        if let Some(b) = last {
            self.mark_into(b, at, t);
        }
    }

    /// The `mut` arguments of a call, each `(position, path)`, walked in
    /// argument order once every value argument is made (BK-77), each
    /// address given to `fill` with the call's operand at its position
    /// in `ops`. The checker keeps two of them from overlapping, so the
    /// walks do not interact. The caller passes what comes back to
    /// [`Fn::mark_places`] after the call.
    #[must_use]
    pub(super) fn walk_places<T>(
        &mut self,
        places: Vec<(usize, PlacePath)>,
        ops: &mut [T],
        fill: impl std::ops::Fn(&mut T, &str),
    ) -> Vec<Written> {
        places
            .into_iter()
            .map(|(pos, path)| {
                let (at, last) = self.place_at(&path);
                if let Some(op) = ops.get_mut(pos) {
                    fill(op, &at);
                }
                Written {
                    at,
                    last,
                    ty: path.ty,
                }
            })
            .collect()
    }

    /// After a call that wrote through `written`, each place marked when
    /// its last box is; nothing when the call does not return (`live`
    /// false).
    pub(super) fn mark_places(&mut self, written: &[Written], live: bool) {
        if !live {
            return;
        }
        for w in written {
            self.mark_place(w.last.as_deref(), &w.at, &w.ty);
        }
    }

    /// Field `name` of the record type `t`: its index, the record's
    /// declaration and the field's type.
    fn place_field(&self, t: &ValTy, name: &str, loc: Option<Loc>) -> R<(usize, TypeId, ValTy)> {
        let refuse = || {
            no(
                format!("a place through `.{name}` of a value that is no record"),
                loc,
            )
        };
        let ValTy::Named { ty: decl, .. } = t else {
            return refuse();
        };
        let decl = *decl;
        let Some(names) = record_names(self.m.type_info(decl)?) else {
            return refuse();
        };
        let Some(i) = names.iter().position(|n| n == name) else {
            return refuse();
        };
        let Some(ft) = self.m.fields(t, None)?.get(i).cloned() else {
            return refuse();
        };
        Ok((i, decl, ft))
    }

    /// `Option` of the element at `i` when `ok`, the element retained.
    pub(super) fn opt_elem(&mut self, l: &str, e: &ValTy, ok: &str, i: &str) -> R<V> {
        let el = self.lty(e)?;
        let slot = self.alloca(&el);
        let (yes, join) = (self.label("has"), self.label("hasend"));
        self.line(&format!("br i1 {ok}, label %{yes}, label %{join}"));
        self.start(&yes);
        let x = self.elem(l, e, i)?;
        self.retain(&x)?;
        self.line(&format!("store {el} {}, ptr {slot}", x.op));
        self.br(&join);
        self.start(&join);
        let x = self.load(e.clone(), &slot)?;
        self.option(e.clone(), ok, &x)
    }

    /// `0 <= i < len`.
    pub(super) fn in_range(&mut self, i: &str, n: &str) -> String {
        let (a, b, r) = (self.t(), self.t(), self.t());
        self.line(&format!("{a} = icmp sge i64 {i}, 0"));
        self.line(&format!("{b} = icmp slt i64 {i}, {n}"));
        self.line(&format!("{r} = and i1 {a}, {b}"));
        r
    }

    /// `n` elements of `src` from `from` copied to `dst` at `to`, each
    /// retained.
    pub(super) fn copy_elems(
        &mut self,
        src: &str,
        from: &str,
        dst: &str,
        to: &str,
        n: &str,
        e: &ValTy,
    ) -> R<()> {
        let s = self.elem_ptr_of(src, e, from)?;
        let d = self.elem_ptr_of(dst, e, to)?;
        let es = self.esize(e)?;
        let bytes = self.t();
        self.line(&format!("{bytes} = mul i64 {n}, {es}"));
        self.line(&format!(
            "call void @llvm.memmove.p0.p0.i64(ptr {d}, ptr {s}, i64 {bytes}, i1 false)"
        ));
        if self.m.counted(e) {
            let r = self.retain_fn(e);
            self.line(&format!(
                "call void @agl_rt_retain_n(ptr {d}, i64 {n}, i64 {es}, ptr {r})"
            ));
        }
        Ok(())
    }

    pub(super) fn unique(&mut self, slot: &str, e: &ValTy, more: Option<&str>) -> R<String> {
        let es = self.esize(e)?;
        let fns = self.copy_fns(e);
        match more {
            Some(n) => self.line(&format!(
                "call void @agl_rt_list_reserve(ptr {slot}, i64 {es}, i64 {n}, {fns})"
            )),
            None => self.line(&format!(
                "call void @agl_rt_list_unique(ptr {slot}, i64 {es}, {fns})"
            )),
        }
        let l = self.t();
        self.line(&format!("{l} = load ptr, ptr {slot}"));
        Ok(l)
    }

    /// Sorts buffer `l` of `e` by the `cmp` of `key` (`e` itself, or the
    /// first field of `e`) at `loc`: a new buffer, its elements retained,
    /// or, with `moved`, bit copies that take over `l`'s counts. Items that
    /// are integers in their built-in order go without a `cmp`: equal ones
    /// cannot be told apart, so no order of theirs shows (BK-156).
    fn sort_buf(
        &mut self,
        l: &str,
        e: &ValTy,
        key: &ValTy,
        ord: OrdBy,
        loc: Loc,
        moved: bool,
    ) -> R<String> {
        let es = self.esize(e)?;
        if ord == OrdBy::Builtin
            && let Some(signed) = int_order(e)
        {
            let (out, unsigned) = (self.t(), i32::from(!signed));
            self.line(&format!(
                "{out} = call ptr @agl_rt_list_sort_ints(ptr {l}, i64 {es}, i32 {unsigned})"
            ));
            return Ok(out);
        }
        let c = self.m.helper(Helper::Cmp(ord), key);
        let at = self.m.loc(loc);
        let r = if moved {
            "null".into()
        } else {
            self.retain_fn(e)
        };
        let out = self.t();
        self.line(&format!(
            "{out} = call ptr @agl_rt_list_sort(ptr {l}, i64 {es}, ptr {c}, ptr inttoptr (i64 {at} to ptr), ptr {r})"
        ));
        Ok(out)
    }

    /// A `List` or `list` member.
    pub(super) fn list_member(
        &mut self,
        owner: &str,
        name: &str,
        args: &[Arg],
        loc: Loc,
        ord: Option<OrdBy>,
        want: Option<&ValTy>,
    ) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let value = |k: usize| -> R<&Expr> {
            match args.get(k) {
                Some(Arg::Value(x)) => Ok(x),
                _ => no(format!("`{owner}.{name}` with these arguments"), Some(loc)),
            }
        };
        // The mutating members name the receiver's slot.
        if owner == "List"
            && matches!(
                name,
                "push" | "pop" | "replace" | "update" | "update_all" | "remove" | "append"
            )
        {
            let Some(recv) = args.first() else {
                return refuse();
            };
            let path = self.mut_path(recv, loc)?;
            let ValTy::List(e) = &path.ty else {
                return refuse();
            };
            let e = (**e).clone();
            if name == "update" {
                return self.update_item(&path, args, loc, None);
            }
            if name == "update_all" {
                return self.update_all(&path, args, loc);
            }
            return self.list_write(name, &path, &e, args, loc);
        }
        // Every argument is read: one the member made is held until the
        // member is done, then released.
        let mut vals = Vec::new();
        let mut held = Vec::new();
        for k in 0..args.len() {
            let x = value(k)?;
            let w = match (k, vals.first()) {
                (
                    1,
                    Some(V {
                        ty: ValTy::List(e), ..
                    }),
                ) if name == "contains" => Some((**e).clone()),
                (
                    1,
                    Some(V {
                        ty: ValTy::List(_), ..
                    }),
                ) if name == "fold" => want.cloned(),
                (0, None) if owner == "list" => want.and_then(|w| match (name, w) {
                    ("repeat", ValTy::List(e)) => Some((**e).clone()),
                    _ => None,
                }),
                _ => None,
            };
            let v = self.eval(x, w.as_ref())?;
            if matches!(v.ty, ValTy::Never) {
                for h in held.into_iter().rev() {
                    self.unhold(h, false)?;
                }
                return Ok(V::never());
            }
            if self.made(x, &v) {
                held.push(self.hold(&v)?);
            }
            vals.push(v);
        }
        let r = self.list_read(owner, name, &vals, loc, ord)?;
        let live = !matches!(r.ty, ValTy::Never);
        for h in held.into_iter().rev() {
            self.unhold(h, live)?;
        }
        Ok(r)
    }

    /// A reading `List` member or `list` function, its arguments `vals`
    /// evaluated.
    fn list_read(
        &mut self,
        owner: &str,
        name: &str,
        vals: &[V],
        loc: Loc,
        ord: Option<OrdBy>,
    ) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let arg = |k: usize| -> R<V> {
            match vals.get(k) {
                Some(v) => Ok(v.clone()),
                None => no(format!("`{owner}.{name}` with these arguments"), Some(loc)),
            }
        };
        if owner == "list" {
            return self.list_fn(name, vals, loc);
        }
        let xs = arg(0)?;
        let ValTy::List(e) = &xs.ty else {
            return refuse();
        };
        let e = (**e).clone();
        let l = xs.op.clone();
        let list_of = |t: ValTy| ValTy::List(Box::new(t));
        match name {
            "len" => {
                let n = self.list_len(&l);
                Ok(V { op: n, ty: INT })
            }
            "is_empty" => {
                let n = self.list_len(&l);
                let r = self.t();
                self.line(&format!("{r} = icmp eq i64 {n}, 0"));
                Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                })
            }
            "get" | "first" | "last" => {
                let n = self.list_len(&l);
                let i = match name {
                    "get" => arg(1)?.op,
                    "first" => "0".into(),
                    _ => {
                        let t = self.t();
                        self.line(&format!("{t} = sub i64 {n}, 1"));
                        t
                    }
                };
                let ok = self.in_range(&i, &n);
                self.opt_elem(&l, &e, &ok, &i)
            }
            "slice" => {
                let n = self.list_len(&l);
                let clamp = |me: &mut Self, v: &str, lo: &str| {
                    let (a, b, c, d) = (me.t(), me.t(), me.t(), me.t());
                    me.line(&format!("{a} = icmp slt i64 {v}, {lo}"));
                    me.line(&format!("{b} = select i1 {a}, i64 {lo}, i64 {v}"));
                    me.line(&format!("{c} = icmp sgt i64 {b}, {n}"));
                    me.line(&format!("{d} = select i1 {c}, i64 {n}, i64 {b}"));
                    d
                };
                let (f, t) = (arg(1)?.op, arg(2)?.op);
                let from = clamp(self, &f, "0");
                let to = clamp(self, &t, &from);
                let k = self.t();
                self.line(&format!("{k} = sub i64 {to}, {from}"));
                let out = self.new_list(&e, &k)?;
                self.copy_elems(&l, &from, &out, "0", &k, &e)?;
                self.set_len(&out, &k);
                Ok(V {
                    op: out,
                    ty: xs.ty.clone(),
                })
            }
            "contains" => {
                let x = arg(1)?;
                let x = self.coerce(x, &e, Some(loc))?;
                let px = self.spill(&x)?;
                let r = self.alloca("i1");
                self.line(&format!("store i1 false, ptr {r}"));
                self.each(&l, &e, None, |me, _, i, end| {
                    let p = me.elem_ptr_of(&l, &e, i)?;
                    let q = me.eq_at(&p, &px, &e)?;
                    let (hit, miss) = (me.label("hit"), me.label("miss"));
                    me.line(&format!("br i1 {q}, label %{hit}, label %{miss}"));
                    me.start(&hit);
                    me.line(&format!("store i1 true, ptr {r}"));
                    me.br(end);
                    me.start(&miss);
                    Ok(())
                })?;
                self.load(ValTy::Bool, &r)
            }
            // `par_map` is `map`, with other workers' help before the loop.
            // Nothing is marked here: the runtime marks what other workers
            // are to see (design 997, choice 7).
            "map" | "par_map" => {
                let f = arg(1)?;
                let ValTy::Fn(_, ret) = &f.ty else {
                    return refuse();
                };
                let rt = (**ret).clone();
                let n = self.list_len(&l);
                let out = self.new_list(&rt, &n)?;
                let par = if name == "par_map" {
                    let l = V {
                        op: l.clone(),
                        ty: list_of(e.clone()),
                    };
                    self.par_open(&f, &l, &n, &out, loc)?
                } else {
                    None
                };
                let from = par.as_ref().map_or("0", |p| p.from.as_str());
                // Its length grows with each item, so a trap in `f`
                // releases what is built (design 712).
                let (op, lt) = self.building(&out, &rt)?;
                self.guarded(&op, &lt, |me| {
                    let strip = me.strip_open(CALL_STRIP);
                    me.each_from(from, &l, &e, None, |me, x, i, _| {
                        me.strip_pass(&strip)?;
                        let y = me.apply(&f, &[x], loc)?;
                        me.put(&out, &rt, i, &y)?;
                        let k = me.t();
                        me.line(&format!("{k} = add i64 {i}, 1"));
                        me.set_len(&out, &k);
                        Ok(())
                    })
                })?;
                self.set_len(&out, &n);
                if let Some(p) = &par {
                    self.par_close(p);
                }
                Ok(V {
                    op: out,
                    ty: list_of(rt),
                })
            }
            "filter" | "find" | "any" | "all" => {
                let f = arg(1)?;
                let n = self.list_len(&l);
                let out = if name == "filter" {
                    self.new_list(&e, &n)?
                } else {
                    String::new()
                };
                let k = self.alloca("i64");
                self.line(&format!("store i64 0, ptr {k}"));
                let hit = self.alloca("i64");
                self.line(&format!("store i64 -1, ptr {hit}"));
                // A trap in `f` releases what `filter` has built.
                let (op, lt) = if name == "filter" {
                    self.building(&out, &e)?
                } else {
                    (String::new(), ValTy::Unit)
                };
                self.guarded(&op, &lt, |me| {
                    let strip = me.strip_open(CALL_STRIP);
                    me.each(&l, &e, None, |me, x, i, end| {
                        me.strip_pass(&strip)?;
                        let b = me.apply(&f, std::slice::from_ref(&x), loc)?;
                        let (yes, no_) = (me.label("yes"), me.label("no"));
                        let (on, off) = if name == "all" {
                            (&no_, &yes)
                        } else {
                            (&yes, &no_)
                        };
                        me.line(&format!("br i1 {}, label %{on}, label %{off}", b.op));
                        me.start(&yes);
                        if name == "filter" {
                            me.retain(&x)?;
                            let at = me.t();
                            me.line(&format!("{at} = load i64, ptr {k}"));
                            me.put(&out, &e, &at, &x)?;
                            let nx = me.t();
                            me.line(&format!("{nx} = add i64 {at}, 1"));
                            me.line(&format!("store i64 {nx}, ptr {k}"));
                            me.set_len(&out, &nx);
                            me.br(&no_);
                        } else {
                            me.line(&format!("store i64 {i}, ptr {hit}"));
                            me.br(end);
                        }
                        me.start(&no_);
                        Ok(())
                    })
                })?;
                let h = self.t();
                self.line(&format!("{h} = load i64, ptr {hit}"));
                let found = self.t();
                self.line(&format!("{found} = icmp sge i64 {h}, 0"));
                match name {
                    "filter" => {
                        let c = self.t();
                        self.line(&format!("{c} = load i64, ptr {k}"));
                        self.set_len(&out, &c);
                        Ok(V {
                            op: out,
                            ty: xs.ty.clone(),
                        })
                    }
                    "any" => Ok(V {
                        op: found,
                        ty: ValTy::Bool,
                    }),
                    "all" => {
                        let r = self.t();
                        self.line(&format!("{r} = xor i1 {found}, true"));
                        Ok(V {
                            op: r,
                            ty: ValTy::Bool,
                        })
                    }
                    _ => self.opt_elem(&l, &e, &found, &h),
                }
            }
            "fold" => {
                let (init, f) = (arg(1)?, arg(2)?);
                let ValTy::Fn(_, ret) = &f.ty else {
                    return refuse();
                };
                let at = (**ret).clone();
                let init = self.coerce(init, &at, Some(loc))?;
                // The start is handed out when there is no item (BK-15);
                // a made one is released by `list_member`.
                self.retain(&init)?;
                let al = self.lty(&at)?;
                let acc = self.alloca(&al);
                self.line(&format!("store {al} {}, ptr {acc}", init.op));
                let acc_ty = at.clone();
                self.guarded(&acc, &acc_ty, |me| {
                    let strip = me.strip_open(CALL_STRIP);
                    me.each(&l, &e, None, |me, x, _, _| {
                        me.strip_pass(&strip)?;
                        let a = me.load(at.clone(), &acc)?;
                        let y = me.apply(&f, &[a.clone(), x], loc)?;
                        if matches!(y.ty, ValTy::Never) {
                            return Ok(());
                        }
                        let y = me.coerce(y, &at, Some(loc))?;
                        // `f` read the old total, which goes.
                        me.release(&a)?;
                        me.line(&format!("store {al} {}, ptr {acc}", y.op));
                        Ok(())
                    })
                })?;
                self.load(at.clone(), &acc)
            }
            "reverse" => {
                let n = self.list_len(&l);
                let out = self.new_list(&e, &n)?;
                self.each(&l, &e, None, |me, x, i, _| {
                    me.retain(&x)?;
                    let (a, b) = (me.t(), me.t());
                    me.line(&format!("{a} = sub i64 {n}, {i}"));
                    me.line(&format!("{b} = sub i64 {a}, 1"));
                    me.put(&out, &e, &b, &x)
                })?;
                self.set_len(&out, &n);
                Ok(V {
                    op: out,
                    ty: xs.ty.clone(),
                })
            }
            "enumerate" | "zip" => {
                let n = self.list_len(&l);
                let (other, ot, n) = if name == "zip" {
                    let ys = arg(1)?;
                    let ValTy::List(f) = &ys.ty else {
                        return refuse();
                    };
                    let m = self.list_len(&ys.op);
                    let (c, k) = (self.t(), self.t());
                    self.line(&format!("{c} = icmp slt i64 {n}, {m}"));
                    self.line(&format!("{k} = select i1 {c}, i64 {n}, i64 {m}"));
                    (ys.op.clone(), (**f).clone(), k)
                } else {
                    (String::new(), e.clone(), n)
                };
                let pt = if name == "zip" {
                    ValTy::Tuple(vec![e.clone(), ot.clone()])
                } else {
                    ValTy::Tuple(vec![INT, e.clone()])
                };
                let pl = self.lty(&pt)?;
                let out = self.new_list(&pt, &n)?;
                self.each(&l, &e, None, |me, x, i, end| {
                    let stop = me.t();
                    me.line(&format!("{stop} = icmp sge i64 {i}, {n}"));
                    let go = me.label("zip");
                    me.line(&format!("br i1 {stop}, label %{end}, label %{go}"));
                    me.start(&go);
                    me.retain(&x)?;
                    let (a, b) = if name == "zip" {
                        let y = me.elem(&other, &ot, i)?;
                        me.retain(&y)?;
                        (x, y)
                    } else {
                        (
                            V {
                                op: i.to_string(),
                                ty: INT,
                            },
                            x,
                        )
                    };
                    let (t1, t2) = (me.t(), me.t());
                    let (al, bl) = (me.lty(&a.ty)?, me.lty(&b.ty)?);
                    me.line(&format!("{t1} = insertvalue {pl} undef, {al} {}, 0", a.op));
                    me.line(&format!("{t2} = insertvalue {pl} {t1}, {bl} {}, 1", b.op));
                    me.put(
                        &out,
                        &pt,
                        i,
                        &V {
                            op: t2,
                            ty: pt.clone(),
                        },
                    )
                })?;
                self.set_len(&out, &n);
                Ok(V {
                    op: out,
                    ty: list_of(pt),
                })
            }
            "sort" => {
                let Some(ord) = ord else { return refuse() };
                let out = self.sort_buf(&l, &e, &e, ord, loc, false)?;
                Ok(V {
                    op: out,
                    ty: xs.ty.clone(),
                })
            }
            "sort_by" => {
                let Some(ord) = ord else { return refuse() };
                let f = arg(1)?;
                let ValTy::Fn(_, kt) = &f.ty else {
                    return refuse();
                };
                let kt = (**kt).clone();
                let pt = ValTy::Tuple(vec![kt.clone(), e.clone()]);
                let pl = self.lty(&pt)?;
                let n = self.list_len(&l);
                // `keyed` owns each key and an added count on each
                // element; the sort moves them into `sorted`, and the
                // elements move on into `out`, the keys released.
                let keyed = self.new_list(&pt, &n)?;
                // Its length grows with each pair, so a trap in `f`
                // releases what is built (design 712).
                let (kp, klt) = self.building(&keyed, &pt)?;
                self.guarded(&kp, &klt, |me| {
                    let strip = me.strip_open(CALL_STRIP);
                    me.each(&l, &e, None, |me, x, i, _| {
                        me.strip_pass(&strip)?;
                        let k = me.apply(&f, std::slice::from_ref(&x), loc)?;
                        me.retain(&x)?;
                        let (t1, t2) = (me.t(), me.t());
                        let (kl, el) = (me.lty(&kt)?, me.lty(&e)?);
                        me.line(&format!("{t1} = insertvalue {pl} undef, {kl} {}, 0", k.op));
                        me.line(&format!("{t2} = insertvalue {pl} {t1}, {el} {}, 1", x.op));
                        me.put(
                            &keyed,
                            &pt,
                            i,
                            &V {
                                op: t2,
                                ty: pt.clone(),
                            },
                        )?;
                        let len = me.t();
                        me.line(&format!("{len} = add i64 {i}, 1"));
                        me.set_len(&keyed, &len);
                        Ok(())
                    })
                })?;
                self.set_len(&keyed, &n);
                let sorted = self.sort_buf(&keyed, &pt, &kt, ord, loc, true)?;
                self.line(&format!("call void @agl_rt_release(ptr {keyed}, ptr null)"));
                let out = self.new_list(&e, &n)?;
                self.each(&sorted, &pt, None, |me, p, i, _| {
                    let (k, x) = (me.t(), me.t());
                    me.line(&format!("{k} = extractvalue {pl} {}, 0", p.op));
                    me.line(&format!("{x} = extractvalue {pl} {}, 1", p.op));
                    me.release(&V {
                        op: k,
                        ty: kt.clone(),
                    })?;
                    let x = V {
                        op: x,
                        ty: e.clone(),
                    };
                    me.put(&out, &e, i, &x)
                })?;
                self.set_len(&out, &n);
                self.line(&format!(
                    "call void @agl_rt_release(ptr {sorted}, ptr null)"
                ));
                Ok(V {
                    op: out,
                    ty: xs.ty.clone(),
                })
            }
            _ => refuse(),
        }
    }

    /// The `list` module's functions.
    fn list_fn(&mut self, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`list.{name}`"), Some(loc));
        let Some(a) = vals.first().cloned() else {
            return refuse();
        };
        match name {
            "repeat" => {
                let Some(n) = vals.get(1) else {
                    return refuse();
                };
                let e = a.ty.clone();
                let c = self.t();
                self.line(&format!("{c} = icmp slt i64 {}, 0", n.op));
                let k = self.t();
                self.line(&format!("{k} = select i1 {c}, i64 0, i64 {}", n.op));
                let out = self.new_list(&e, &k)?;
                let i = self.alloca("i64");
                self.line(&format!("store i64 0, ptr {i}"));
                let (head, body, end) = (self.label("rep"), self.label("repb"), self.label("repe"));
                self.br(&head);
                self.start(&head);
                let iv = self.t();
                self.line(&format!("{iv} = load i64, ptr {i}"));
                let more = self.t();
                self.line(&format!("{more} = icmp slt i64 {iv}, {k}"));
                self.line(&format!("br i1 {more}, label %{body}, label %{end}"));
                self.start(&body);
                self.retain(&a)?;
                self.put(&out, &e, &iv, &a)?;
                let nx = self.t();
                self.line(&format!("{nx} = add i64 {iv}, 1"));
                self.line(&format!("store i64 {nx}, ptr {i}"));
                self.br(&head);
                self.start(&end);
                self.set_len(&out, &k);
                Ok(V {
                    op: out,
                    ty: ValTy::List(Box::new(e)),
                })
            }
            "concat" => {
                let ValTy::List(inner) = &a.ty else {
                    return refuse();
                };
                let ValTy::List(e) = &**inner else {
                    return refuse();
                };
                let (inner, e) = ((**inner).clone(), (**e).clone());
                let total = self.alloca("i64");
                self.line(&format!("store i64 0, ptr {total}"));
                self.each(&a.op, &inner, None, |me, xs, _, _| {
                    let n = me.list_len(&xs.op);
                    let (t, s) = (me.t(), me.t());
                    me.line(&format!("{t} = load i64, ptr {total}"));
                    me.line(&format!("{s} = add i64 {t}, {n}"));
                    me.line(&format!("store i64 {s}, ptr {total}"));
                    Ok(())
                })?;
                let n = self.t();
                self.line(&format!("{n} = load i64, ptr {total}"));
                let out = self.new_list(&e, &n)?;
                self.line(&format!("store i64 0, ptr {total}"));
                self.each(&a.op, &inner, None, |me, xs, _, _| {
                    let k = me.list_len(&xs.op);
                    let at = me.t();
                    me.line(&format!("{at} = load i64, ptr {total}"));
                    me.copy_elems(&xs.op, "0", &out, &at, &k, &e)?;
                    let s = me.t();
                    me.line(&format!("{s} = add i64 {at}, {k}"));
                    me.line(&format!("store i64 {s}, ptr {total}"));
                    Ok(())
                })?;
                self.set_len(&out, &n);
                Ok(V { op: out, ty: inner })
            }
            "unzip" => {
                let ValTy::List(pt) = &a.ty else {
                    return refuse();
                };
                let ValTy::Tuple(ts) = &**pt else {
                    return refuse();
                };
                let (Some(x), Some(y)) = (ts.first().cloned(), ts.get(1).cloned()) else {
                    return refuse();
                };
                let pt = (**pt).clone();
                let pl = self.lty(&pt)?;
                let n = self.list_len(&a.op);
                let (lx, ly) = (self.new_list(&x, &n)?, self.new_list(&y, &n)?);
                self.each(&a.op, &pt, None, |me, p, i, _| {
                    for (k, (l, t)) in [(&lx, &x), (&ly, &y)].into_iter().enumerate() {
                        let v = me.t();
                        me.line(&format!("{v} = extractvalue {pl} {}, {k}", p.op));
                        let v = V {
                            op: v,
                            ty: t.clone(),
                        };
                        me.retain(&v)?;
                        me.put(l, t, i, &v)?;
                    }
                    Ok(())
                })?;
                self.set_len(&lx, &n);
                self.set_len(&ly, &n);
                let rt = ValTy::Tuple(vec![ValTy::List(Box::new(x)), ValTy::List(Box::new(y))]);
                let rl = self.lty(&rt)?;
                let (t1, t2) = (self.t(), self.t());
                self.line(&format!("{t1} = insertvalue {rl} undef, ptr {lx}, 0"));
                self.line(&format!("{t2} = insertvalue {rl} {t1}, ptr {ly}, 1"));
                Ok(V { op: t2, ty: rt })
            }
            _ => refuse(),
        }
    }

    /// The members that write the receiver at `path`, a list of `e`: the
    /// arguments are evaluated before the place is walked (BK-77), and
    /// the place is marked after the write when its last box is.
    fn list_write(
        &mut self,
        name: &str,
        path: &PlacePath,
        e: &ValTy,
        args: &[Arg],
        loc: Loc,
    ) -> R<V> {
        let mut vals = Vec::new();
        for (k, a) in args.iter().enumerate().skip(1) {
            let Arg::Value(x) = a else {
                return no(format!("`List.{name}` with a `mut` argument"), Some(loc));
            };
            let w = match (name, k) {
                ("push", 1) | ("replace", 2) => Some(e.clone()),
                ("append", 1) => Some(ValTy::List(Box::new(e.clone()))),
                _ => Some(INT),
            };
            let v = self.eval(x, w.as_ref())?;
            if matches!(v.ty, ValTy::Never) {
                return Ok(V::never());
            }
            let v = self.coerce(v, w.as_ref().unwrap_or(&INT), Some(loc))?;
            let v = if matches!((name, k), ("push", 1) | ("replace", 2) | ("append", 1)) {
                self.own(x, v)?
            } else {
                v
            };
            vals.push(v);
        }
        let (slot, last) = self.place_at(path);
        let r = self.list_edit(name, &slot, e, &vals, loc)?;
        self.mark_place(last.as_deref(), &slot, &path.ty);
        Ok(r)
    }

    /// `List.{name}` on the list of `e` in `slot`, with the
    /// evaluated arguments `vals` (receiver excluded).
    fn list_edit(&mut self, name: &str, slot: &str, e: &ValTy, vals: &[V], loc: Loc) -> R<V> {
        let arg = |k: usize| -> R<V> {
            match vals.get(k) {
                Some(v) => Ok(v.clone()),
                None => no(format!("`List.{name}` with these arguments"), Some(loc)),
            }
        };
        match name {
            "push" => {
                let x = arg(0)?;
                let l = self.unique(slot, e, Some("1"))?;
                let n = self.list_len(&l);
                self.put(&l, e, &n, &x)?;
                let p = self.elem_ptr_of(&l, e, &n)?;
                self.mark_into(&l, &p, e);
                let m = self.t();
                self.line(&format!("{m} = add i64 {n}, 1"));
                self.set_len(&l, &m);
                Ok(V::unit())
            }
            "append" => {
                // The argument is owned (`own` above), so it stays alive
                // and unchanged while the receiver grows, even when it is
                // the receiver; released once its elements are copied.
                let ys = arg(0)?;
                let k = self.list_len(&ys.op);
                let l = self.unique(slot, e, Some(&k))?;
                let n = self.list_len(&l);
                // The copies share their storage with `ys`'s elements:
                // into a marked list, `ys` is marked whole.
                let yp = self.spill(&ys)?;
                self.mark_into(&l, &yp, &ys.ty);
                self.copy_elems(&ys.op, "0", &l, &n, &k, e)?;
                let m = self.t();
                self.line(&format!("{m} = add i64 {n}, {k}"));
                self.set_len(&l, &m);
                self.release(&ys)?;
                Ok(V::unit())
            }
            "pop" | "remove" | "replace" => {
                let l = self.unique(slot, e, None)?;
                let n = self.list_len(&l);
                let i = if name == "pop" {
                    let t = self.t();
                    self.line(&format!("{t} = sub i64 {n}, 1"));
                    t
                } else {
                    arg(0)?.op
                };
                let ok = self.in_range(&i, &n);
                let el = self.lty(e)?;
                let out = self.alloca(&el);
                let (yes, join) = (self.label("wr"), self.label("wrend"));
                let refused = if name == "replace" {
                    self.label("wrpast")
                } else {
                    join.clone()
                };
                self.line(&format!("br i1 {ok}, label %{yes}, label %{refused}"));
                self.start(&yes);
                // The buffer is unique: the element moves out with its
                // count, and the slot is overwritten or closed up.
                let old = self.elem(&l, e, &i)?;
                self.line(&format!("store {el} {}, ptr {out}", old.op));
                match name {
                    "replace" => {
                        let x = arg(1)?;
                        self.put(&l, e, &i, &x)?;
                        let p = self.elem_ptr_of(&l, e, &i)?;
                        self.mark_into(&l, &p, e);
                    }
                    _ => {
                        let (from, rest, m) = (self.t(), self.t(), self.t());
                        self.line(&format!("{from} = add i64 {i}, 1"));
                        self.line(&format!("{rest} = sub i64 {n}, {from}"));
                        let s = self.elem_ptr_of(&l, e, &from)?;
                        let d = self.elem_ptr_of(&l, e, &i)?;
                        let es = self.esize(e)?;
                        let bytes = self.t();
                        self.line(&format!("{bytes} = mul i64 {rest}, {es}"));
                        self.line(&format!(
                            "call void @llvm.memmove.p0.p0.i64(ptr {d}, ptr {s}, i64 {bytes}, i1 false)"
                        ));
                        self.line(&format!("{m} = sub i64 {n}, 1"));
                        self.set_len(&l, &m);
                    }
                }
                self.br(&join);
                if name == "replace" {
                    // No slot took the new item, which is owned (`own`).
                    self.start(&refused);
                    self.release(&arg(1)?)?;
                    self.br(&join);
                }
                self.start(&join);
                let x = self.load(e.clone(), &out)?;
                self.option(e.clone(), &ok, &x)
            }
            _ => no(format!("`List.{name}`"), Some(loc)),
        }
    }

    /// Value `v` of expression `e` put in an owning position: retained
    /// when `e` reads a place rather than making a value (BK-15).
    pub(super) fn own(&mut self, e: &Expr, v: V) -> R<V> {
        if let Expr::Local(s) = e
            && self.owned.contains(s)
            && self.last.moves.contains(&(e as *const Expr))
        {
            // The slot's last use: the value moves (BK-18).
            self.zero_slot(*s)?;
            return Ok(v);
        }
        if reads_place(e) {
            self.retain(&v)?;
        }
        Ok(v)
    }
}

/// A place walked without emitting ([`Fn::place_path`]): its root slot,
/// one [`Step`] per field and its type.
pub(super) struct PlacePath {
    root: u32,
    steps: Vec<Step>,
    pub(super) ty: ValTy,
}

/// One field of a [`PlacePath`]: its index in the record of LLVM type
/// `record`, and for a boxed field the payload size and
/// [`Fn::box_copy_fns`].
struct Step {
    index: usize,
    record: String,
    boxed: Option<(u64, String)>,
}

impl PlacePath {
    /// Whether the path passes through a boxed field.
    pub(super) fn boxed(&self) -> bool {
        self.steps.iter().any(|s| s.boxed.is_some())
    }
}

/// A `mut` argument's place once walked ([`Fn::walk_places`]): the
/// place's address, last box and type.
pub(super) struct Written {
    pub(super) at: String,
    pub(super) last: Option<String>,
    pub(super) ty: ValTy,
}

impl Written {
    /// The last box, address and type of a place that a write may leave
    /// to mark ([`Fn::mark_place`]): one under a box, of a counted type.
    pub(super) fn marked(&self, m: &Module<'_>) -> Option<(&str, &str, &ValTy)> {
        let b = self.last.as_deref()?;
        m.counted(&self.ty).then_some((b, &self.at, &self.ty))
    }
}

/// The count a `for` takes on what it walks ([`Fn::traversal`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Traversal {
    None,
    Retain,
    Made,
}

impl Traversal {
    /// Whether the loop walks a collection of its own, so that each pass
    /// lets go of its item where that can be seen (SH-12): one its header
    /// made, or one what holds it may let go of (MS-16).
    pub(super) fn alone(self, release: ItemRelease) -> bool {
        match self {
            Traversal::None => false,
            Traversal::Retain => release == ItemRelease::WithPassAlone,
            Traversal::Made => true,
        }
    }
}

/// What a `for` holds of the list it walks ([`Fn::each`]).
pub(super) struct Walked {
    /// The list, when the loop holds a count on it.
    count: Option<V>,
    /// Whether the loop is its one owner, from before the first pass.
    alone: bool,
}

/// Whether `e` yields a value some place still holds ([`read_root`]). A
/// block that binds retains a place its tail reads itself, before its scope
/// releases it; an `if` or `match` retains such an arm itself, so it always
/// yields a made value; a field of a made record is retained as the record
/// goes.
pub(super) fn reads_place(e: &Expr) -> bool {
    read_root(e).is_some()
}
