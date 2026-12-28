//! `Seq<T>` (DOC-SPEC 13 "Sequences", DOC-SPEC 15; design 713, BK-16,
//! IMP-24). A `Seq` is a function value `start(env, site) -> Cursor`,
//! never written once made; a `Cursor` is a function value
//! `next(env, site, out) -> i1` whose counted `env` is
//! `{ i64 count, ptr clone, state… }`, so each traversal steps state of
//! its own. Each source and adapter is emitted once per kind and types as
//! `@sq<k>s` (start), `@sq<k>n` (next) and `@sq<k>c` (clone). `site` is
//! the consumer's call site, passed down at run time as `agl-interp`
//! passes its `loc` (seq.rs), so a function an adapter calls pushes the
//! site `agl run` records; the thunks themselves push nothing. `next`
//! yields an owned item (BK-15). No fusion (BK-16).

use super::closure::FN_LTY;
use super::helper::Helper;
use super::slots::Types;
use super::sorted::Bounds;
use super::task::{CALL_STRIP, Passes, SKIP_ADDS, SKIP_STRIP, Strip};
use super::tree::parts;
use super::{Fn, Loop, R, V, loc_of, no};
use agl_ir::{Arg, Expr, IntTy, Loc, OrdBy, Pat, ValTy};
use std::fmt::Write as _;

const INT: ValTy = ValTy::Int(IntTy::Int);

/// The cursor that has ended: its `next` answers false.
const DONE: &str = "{ ptr @sqdone, ptr null }";

/// One source or adapter, as its thunks are emitted from it.
pub(super) struct Node {
    pub(super) kind: &'static str,
    /// The types the thunks depend on beyond the kind.
    pub(super) tys: Vec<ValTy>,
    pub(super) item: ValTy,
    /// What the `Seq` holds, each retained into its `env`.
    pub(super) env: Vec<V>,
    /// The LLVM type of each field of a cursor's state.
    pub(super) state: Vec<String>,
    /// The state fields that are cursors, cloned with the cursor.
    pub(super) subs: Vec<usize>,
    /// The other state fields the cursor owns, with their types: retained
    /// by a clone, released when the cursor goes (design 714).
    pub(super) owned: Vec<(usize, ValTy)>,
}

/// What tells one node's thunks from another's: its kind and types, and
/// the order they compare by when they do.
pub(super) type NodeKey = (&'static str, Vec<ValTy>, Option<OrdBy>);

/// Part `i` of `xs`.
pub(super) fn nth<T: Clone>(xs: &[T], i: usize) -> R<T> {
    match xs.get(i) {
        Some(x) => Ok(x.clone()),
        None => no("a `Seq` node with a part missing", None),
    }
}

/// `T` of `Seq<T>`.
fn item_of(t: &ValTy) -> Option<ValTy> {
    match t {
        ValTy::Seq(x) => Some((**x).clone()),
        _ => None,
    }
}

/// The result type of function type `t`.
fn ret_of(t: &ValTy) -> Option<ValTy> {
    match t {
        ValTy::Fn(_, r) => Some((**r).clone()),
        _ => None,
    }
}

/// The first type argument of `t`, `T` of `Option<T>`.
fn arg_of(t: &ValTy) -> Option<ValTy> {
    match t {
        ValTy::Named { args, .. } => args.first().cloned(),
        _ => None,
    }
}

/// `{ i64 count, ptr drop, ptr clone, state… }`: the drop word sits where
/// a closure environment's does, so `agl_rt_release_env` frees either.
fn cursor_lty(state: &[String]) -> String {
    let mut parts = vec!["i64".to_string(), "ptr".to_string(), "ptr".to_string()];
    parts.extend(state.iter().cloned());
    format!("{{ {} }}", parts.join(", "))
}

impl Fn<'_, '_> {
    /// A `Seq` member, or `seq()` of a `List`, `Map` or `Set`, at `loc`.
    pub(super) fn seq_member(
        &mut self,
        owner: &str,
        name: &str,
        args: &[Arg],
        loc: Loc,
        ord: Option<OrdBy>,
        want: Option<&ValTy>,
    ) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let want_item = want.and_then(item_of);
        let mut vals = Vec::new();
        // Every argument is read: one the member made is held until the
        // member is done, then released (a `Seq` retains what it keeps).
        let mut held = Vec::new();
        for (k, a) in args.iter().enumerate() {
            let Arg::Value(x) = a else {
                return refuse();
            };
            let w = match (name, k) {
                ("fold", 1) => want.cloned(),
                ("repeat", 0) => want_item.clone(),
                ("between", 1 | 2) => (vals.first())
                    .and_then(|m: &V| self.m.sorted(&m.ty))
                    .and_then(|tree| Some(parts(&tree)?.1)),
                _ => None,
            };
            let v = self.eval(x, w.as_ref())?;
            if matches!(v.ty, ValTy::Never) {
                for h in held.into_iter().rev() {
                    self.unhold(h, false)?;
                }
                return Ok(V::never());
            }
            let v = match &w {
                Some(key) if name == "between" => self.coerce(v, key, Some(loc))?,
                _ => v,
            };
            if self.made(x, &v) {
                held.push(self.hold(&v)?);
            }
            vals.push(v);
        }
        let r = self.seq_apply(owner, name, &vals, loc, ord, want_item)?;
        let live = !matches!(r.ty, ValTy::Never);
        for h in held.into_iter().rev() {
            self.unhold(h, live)?;
        }
        Ok(r)
    }

    /// `seq_member` once its arguments `vals` are evaluated.
    fn seq_apply(
        &mut self,
        owner: &str,
        name: &str,
        vals: &[V],
        loc: Loc,
        ord: Option<OrdBy>,
        want_item: Option<ValTy>,
    ) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let arg = |k: usize| -> R<V> {
            match vals.get(k) {
                Some(v) => Ok(v.clone()),
                None => refuse(),
            }
        };
        match name {
            "seq" => return self.over(arg(0)?),
            "between" => {
                let Some(ord) = ord else {
                    return refuse();
                };
                let (tree, low, high) = (self.tree_in(arg(0)?)?, arg(1)?, arg(2)?);
                return self.over_ranks(tree, Some(Bounds { low, high, ord }));
            }
            "empty" => {
                let Some(t) = want_item else {
                    return refuse();
                };
                return self.node(
                    Node {
                        kind: "empty",
                        tys: Vec::new(),
                        item: t,
                        env: Vec::new(),
                        state: Vec::new(),
                        subs: Vec::new(),
                        owned: Vec::new(),
                    },
                    |_, _| Ok(Vec::new()),
                    |me, _| {
                        me.line("ret i1 0");
                        Ok(())
                    },
                );
            }
            "range" => return self.range(arg(0)?, arg(1)?),
            "count_from" => return self.count_from(arg(0)?),
            "repeat" => return self.repeat(arg(0)?),
            "unfold" => return self.unfold(arg(0)?, arg(1)?, loc),
            _ => {}
        }
        let src = arg(0)?;
        let Some(t) = item_of(&src.ty) else {
            return refuse();
        };
        let site = self.m.loc(loc).to_string();
        match name {
            "map" | "filter" | "filter_map" | "flat_map" | "keep_while" | "skip_while" => {
                self.with_fn(name, src, t, arg(1)?, loc)
            }
            "limit" | "skip" | "chain" | "zip" | "chunks" => self.with_arg(name, src, t, arg(1)?),
            "enumerate" => self.enumerate(src, t),
            "to_list" => self.gather(&src, &t, &site),
            "count" => {
                let n = self.alloca("i64");
                self.line(&format!("store i64 0, ptr {n}"));
                self.drain(&src, &t, &site, false, |me, x, _| {
                    me.release(&x)?;
                    let c = me.t();
                    me.line(&format!("{c} = load i64, ptr {n}"));
                    let d = me.t();
                    me.line(&format!("{d} = add i64 {c}, 1"));
                    me.line(&format!("store i64 {d}, ptr {n}"));
                    Ok(())
                })?;
                self.load(INT, &n)
            }
            "fold" => self.fold(&src, &t, arg(1)?, arg(2)?, loc),
            "first" => {
                let (c, ok, x) = self.head(&src, &t, &site)?;
                self.release_cursor(&c, &t)?;
                self.option(t, &ok, &x)
            }
            "last" | "find" => {
                let f = if name == "find" { Some(arg(1)?) } else { None };
                self.last_or_find(&src, &t, f, loc)
            }
            "any" | "all" => self.any_all(name == "any", &src, &t, arg(1)?, loc),
            "min" | "max" => {
                let Some(ord) = ord else {
                    return refuse();
                };
                self.extreme(name == "min", &src, &t, ord, loc)
            }
            "to_set" => {
                let l = self.gather(&src, &t, &site)?;
                let st = ValTy::Set(Box::new(t));
                let d = self.table_desc(&st)?;
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @agl_rt_table_from(ptr {}, ptr {d})",
                    l.op
                ));
                // `table_from` retained each item: the gathered list goes.
                self.release(&l)?;
                Ok(V { op: r, ty: st })
            }
            "split_first" => {
                let (c, ok, x) = self.head(&src, &t, &site)?;
                let rest_ty = ValTy::Seq(Box::new(t.clone()));
                let option = ValTy::Named {
                    ty: self.m.prog.prelude.option,
                    args: vec![ValTy::Tuple(vec![t.clone(), rest_ty.clone()])],
                };
                // The rest is made on a hit alone: `None` holds nothing.
                let r = self.option_when(&ok, &option, |me| {
                    me.retain(&V {
                        op: c.clone(),
                        ty: rest_ty,
                    })?;
                    let rest = me.resume(&c, &src, t.clone())?;
                    let pair = me.tuple(&[x, rest])?;
                    me.build(&option, Some(0), &[pair])
                })?;
                self.release_cursor(&c, &t)?;
                Ok(r)
            }
            _ => refuse(),
        }
    }

    /// `for pat in items { body }` over a `Seq`: one item per pass, so a
    /// loop that breaks ends on an unbounded source.
    pub(super) fn for_seq(&mut self, pat: &Pat, items: &V, body: &Expr, at: Loc) -> R<()> {
        let Some(t) = item_of(&items.ty) else {
            return no("a `for` over this value", Some(at));
        };
        // `agl-interp` steps the cursor at the body's location, else the
        // iterable's (BK-17).
        let loc = loc_of(body).unwrap_or(at);
        let site = self.m.loc(loc).to_string();
        let pass = self.loop_open(None, body, Passes::Stepped)?;
        self.drain(items, &t, &site, true, |me, x, _| {
            // Each item is owned by its pass: the pattern's bindings
            // borrow from it, released at the pass's end or exit.
            let p = me.spill(&x)?;
            me.scopes.push(Vec::new());
            me.own_place(p.clone(), t.clone());
            me.pass(&pass)?;
            let fail = me.label("forpat");
            let ok = me.label("forok");
            me.pat(pat, &p, &t, &fail)?;
            me.br(&ok);
            me.start(&fail);
            me.line("unreachable");
            me.start(&ok);
            me.expr(body, None)?;
            me.close_scope()
        })
    }

    // ---- the machinery ----

    /// The `Seq` value of node `n`: its thunks, emitted on the first use
    /// of its kind and types from `init` (the cursor's state from the
    /// values in `env`, in a `start`) and `step` (a `next` body, given a
    /// pointer to each state field; it returns on every path).
    fn node<I, S>(&mut self, n: Node, init: I, step: S) -> R<V>
    where
        I: FnOnce(&mut Fn<'_, '_>, &[V]) -> R<Vec<String>>,
        S: FnOnce(&mut Fn<'_, '_>, &[String]) -> R<()>,
    {
        self.node_by(None, n, init, step)
    }

    /// As [`Fn::node`], for thunks that compare by `ord`.
    pub(super) fn node_by<I, S>(&mut self, ord: Option<OrdBy>, n: Node, init: I, step: S) -> R<V>
    where
        I: FnOnce(&mut Fn<'_, '_>, &[V]) -> R<Vec<String>>,
        S: FnOnce(&mut Fn<'_, '_>, &[String]) -> R<()>,
    {
        let key = (n.kind, n.tys.clone(), ord);
        let k = match self.m.seqs.iter().position(|s| *s == key) {
            Some(k) => k,
            None => {
                self.m.seqs.push(key);
                let k = self.m.seqs.len() - 1;
                let text = self.thunks(k, &n, init, step)?;
                self.m.out.push_str(&text);
                k
            }
        };
        let env = if n.env.is_empty() {
            "null".to_string()
        } else {
            let el = self.seq_env_lty(&n.env)?;
            let e = self.heap(&el);
            self.line(&format!("store i64 1, ptr {e}"));
            // The drop function releases what the `Seq` holds (design 714).
            let tys = ValTy::Tuple(n.env.iter().map(|v| v.ty.clone()).collect());
            let drop = if self.m.counted(&tys) {
                self.m.helper(Helper::EnvDrop, &tys)
            } else {
                "null".into()
            };
            let dp = self.t();
            self.line(&format!("{dp} = getelementptr {el}, ptr {e}, i32 0, i32 1"));
            self.line(&format!("store ptr {drop}, ptr {dp}"));
            for (i, v) in n.env.iter().enumerate() {
                // The `Seq` is an owner of what it holds (BK-15).
                self.retain(v)?;
                let p = self.t();
                self.line(&format!(
                    "{p} = getelementptr {el}, ptr {e}, i32 0, i32 {}",
                    i + 2
                ));
                let l = self.lty(&v.ty)?;
                self.line(&format!("store {l} {}, ptr {p}", v.op));
            }
            e
        };
        Ok(self.fn_value(&format!("@sq{k}s"), &env, ValTy::Seq(Box::new(n.item))))
    }

    /// `{ i64 count, ptr drop, values… }`, as a closure environment.
    fn seq_env_lty(&self, env: &[V]) -> R<String> {
        let mut parts = vec!["i64".to_string(), "ptr".to_string()];
        for v in env {
            parts.push(self.lty(&v.ty)?);
        }
        Ok(format!("{{ {} }}", parts.join(", ")))
    }

    /// The definitions of `@sq<k>s`, `@sq<k>n` and `@sq<k>c` for `n`.
    fn thunks<I, S>(&mut self, k: usize, n: &Node, init: I, step: S) -> R<String>
    where
        I: FnOnce(&mut Fn<'_, '_>, &[V]) -> R<Vec<String>>,
        S: FnOnce(&mut Fn<'_, '_>, &[String]) -> R<()>,
    {
        let cur = cursor_lty(&n.state);
        let mut out = String::new();
        let mut me = Fn::blank(&mut *self.m, self.id, self.f, Vec::new(), ValTy::Unit);
        let mut vals = Vec::new();
        if !n.env.is_empty() {
            let el = me.seq_env_lty(&n.env)?;
            for (i, v) in n.env.iter().enumerate() {
                let p = me.t();
                me.line(&format!(
                    "{p} = getelementptr {el}, ptr %env, i32 0, i32 {}",
                    i + 2
                ));
                vals.push(me.load(v.ty.clone(), &p)?);
            }
        }
        let st = init(&mut me, &vals)?;
        if st.len() != n.state.len() {
            return no("a `Seq` cursor with a field missing", None);
        }
        let c = me.heap(&cur);
        me.line(&format!("store i64 1, ptr {c}"));
        for (i, f) in [(1, 'd'), (2, 'c')] {
            let p = me.t();
            me.line(&format!(
                "{p} = getelementptr {cur}, ptr {c}, i32 0, i32 {i}"
            ));
            me.line(&format!("store ptr @sq{k}{f}, ptr {p}"));
        }
        for (i, (l, op)) in n.state.iter().zip(&st).enumerate() {
            let p = me.t();
            me.line(&format!(
                "{p} = getelementptr {cur}, ptr {c}, i32 0, i32 {}",
                i + 3
            ));
            me.line(&format!("store {l} {op}, ptr {p}"));
        }
        let r = me.fn_value(&format!("@sq{k}n"), &c, ValTy::Unit);
        me.line(&format!("ret {FN_LTY} {}", r.op));
        let _ = write!(
            out,
            "define private {FN_LTY} @sq{k}s(ptr %env, i32 %site) {} {{\nentry:\n{}{}}}\n\n",
            me.attrs(),
            me.allocas,
            me.body
        );

        let mut me = Fn::blank(&mut *self.m, self.id, self.f, Vec::new(), ValTy::Unit);
        let mut ptrs = Vec::new();
        for i in 0..n.state.len() {
            let p = me.t();
            me.line(&format!(
                "{p} = getelementptr {cur}, ptr %c, i32 0, i32 {}",
                i + 3
            ));
            ptrs.push(p);
        }
        step(&mut me, &ptrs)?;
        me.dead();
        me.line("unreachable");
        let _ = write!(
            out,
            "define private i1 @sq{k}n(ptr %c, i32 %site, ptr %out) {} {{\nentry:\n{}{}}}\n\n",
            me.attrs(),
            me.allocas,
            me.body
        );

        let mut me = Fn::blank(&mut *self.m, self.id, self.f, Vec::new(), ValTy::Unit);
        let v = me.t();
        me.line(&format!("{v} = load {cur}, ptr %c"));
        let c = me.heap(&cur);
        me.line(&format!("store {cur} {v}, ptr {c}"));
        me.line(&format!("store i64 1, ptr {c}"));
        for &i in &n.subs {
            let p = me.t();
            me.line(&format!(
                "{p} = getelementptr {cur}, ptr {c}, i32 0, i32 {}",
                i + 3
            ));
            let x = me.t();
            me.line(&format!("{x} = load {FN_LTY}, ptr {p}"));
            let y = me.clone_cursor(&x);
            me.line(&format!("store {FN_LTY} {y}, ptr {p}"));
        }
        for (i, t) in &n.owned {
            let p = me.t();
            me.line(&format!(
                "{p} = getelementptr {cur}, ptr {c}, i32 0, i32 {}",
                i + 3
            ));
            me.retain_at(&p, t)?;
        }
        let r = me.fn_value(&format!("@sq{k}n"), &c, ValTy::Unit);
        me.line(&format!("ret {FN_LTY} {}", r.op));
        let _ = write!(
            out,
            "define private {FN_LTY} @sq{k}c(ptr %c) {} {{\nentry:\n{}{}}}\n\n",
            me.attrs(),
            me.allocas,
            me.body
        );

        // The drop: the sub-cursors and the owned fields.
        let mut me = Fn::blank(&mut *self.m, self.id, self.f, Vec::new(), ValTy::Unit);
        let fields = n
            .subs
            .iter()
            .map(|&i| (i, ValTy::Seq(Box::new(ValTy::Unit))))
            .chain(n.owned.iter().cloned());
        for (i, t) in fields {
            let p = me.t();
            me.line(&format!(
                "{p} = getelementptr {cur}, ptr %c, i32 0, i32 {}",
                i + 3
            ));
            me.release_at(&p, &t)?;
        }
        let _ = write!(
            out,
            "define private void @sq{k}d(ptr %c) {} {{\nentry:\n{}{}  ret void\n}}\n\n",
            me.attrs(),
            me.allocas,
            me.body
        );
        Ok(out)
    }

    /// A new counted object of LLVM type `l`.
    fn heap(&mut self, l: &str) -> String {
        let sz = self.t();
        self.line(&format!("{sz} = getelementptr {l}, ptr null, i32 1"));
        let n = self.t();
        self.line(&format!("{n} = ptrtoint ptr {sz} to i64"));
        let p = self.t();
        self.line(&format!("{p} = call ptr @agl_rt_alloc(i64 {n})"));
        p
    }

    /// A new cursor over `Seq` operand `s`, for a consumer at `site`.
    fn start_of(&mut self, s: &str, site: &str) -> R<String> {
        let f = self.t();
        self.line(&format!("{f} = extractvalue {FN_LTY} {s}, 0"));
        let e = self.t();
        self.line(&format!("{e} = extractvalue {FN_LTY} {s}, 1"));
        let c = self.t();
        self.call_eh(Some(&c), &format!("{FN_LTY} {f}(ptr {e}, i32 {site})"), &[])?;
        Ok(c)
    }

    /// Steps cursor `c` into `out`: whether there was an item.
    fn next_of(&mut self, c: &str, site: &str, out: &str) -> R<String> {
        let f = self.t();
        self.line(&format!("{f} = extractvalue {FN_LTY} {c}, 0"));
        let e = self.t();
        self.line(&format!("{e} = extractvalue {FN_LTY} {c}, 1"));
        let ok = self.t();
        self.call_eh(
            Some(&ok),
            &format!("i1 {f}(ptr {e}, i32 {site}, ptr {out})"),
            &[],
        )?;
        Ok(ok)
    }

    /// A new cursor over `Seq` `s` of `t`, stepped once at `site`: the
    /// cursor, owned; whether there was an item; and the item. A trap in
    /// the step releases the cursor.
    fn head(&mut self, s: &V, t: &ValTy, site: &str) -> R<(String, String, V)> {
        let c = self.start_of(&s.op, site)?;
        let cur = V {
            op: c.clone(),
            ty: ValTy::Seq(Box::new(t.clone())),
        };
        let cp = self.spill(&cur)?;
        let out = self.alloca(&self.lty(t)?);
        let ok = self.guarded(&cp, &cur.ty, |me| me.next_of(&c, site, &out))?;
        let x = self.load(t.clone(), &out)?;
        Ok((c, ok, x))
    }

    /// A copy of cursor `c` that steps on its own from where `c` is.
    fn clone_cursor(&mut self, c: &str) -> String {
        let slot = self.alloca(FN_LTY);
        self.line(&format!("store {FN_LTY} {c}, ptr {slot}"));
        let e = self.t();
        self.line(&format!("{e} = extractvalue {FN_LTY} {c}, 1"));
        let null = self.t();
        self.line(&format!("{null} = icmp eq ptr {e}, null"));
        let (go, done) = (self.label("clone"), self.label("cloned"));
        self.line(&format!("br i1 {null}, label %{done}, label %{go}"));
        self.start(&go);
        let p = self.t();
        self.line(&format!(
            "{p} = getelementptr {{ i64, ptr, ptr }}, ptr {e}, i32 0, i32 2"
        ));
        let f = self.t();
        self.line(&format!("{f} = load ptr, ptr {p}"));
        let r = self.t();
        self.line(&format!("{r} = call {FN_LTY} {f}(ptr {e})"));
        self.line(&format!("store {FN_LTY} {r}, ptr {slot}"));
        self.br(&done);
        self.start(&done);
        let v = self.t();
        self.line(&format!("{v} = load {FN_LTY}, ptr {slot}"));
        v
    }

    /// [`DONE`], its `next` defined on first use.
    fn done(&mut self) -> &'static str {
        let key = ("done", Vec::new(), None);
        if !self.m.seqs.contains(&key) {
            self.m.seqs.push(key);
            self.m.out.push_str(
                "define private i1 @sqdone(ptr %c, i32 %site, ptr %out) #0 {\nentry:\n  ret i1 0\n}\n\n",
            );
        }
        DONE
    }

    /// In a `next`: returns false when `c` holds.
    pub(super) fn stop_if(&mut self, c: &str) {
        let (stop, go) = (self.label("stop"), self.label("go"));
        self.line(&format!("br i1 {c}, label %{stop}, label %{go}"));
        self.start(&stop);
        self.line("ret i1 0");
        self.start(&go);
    }

    /// In a `next` that may step the cursor below more than once for an
    /// item: starts at `head` the loop that does, which has a preemption
    /// check. The loop is begun once for each item, and as a rule makes a
    /// few steps, so it adds nothing to the program's count as it begins.
    fn steps(&mut self, head: &str) -> Strip {
        let strip = self.strip_local(SKIP_STRIP);
        self.br(head);
        self.start(head);
        strip
    }

    /// Goes back to `head` of [`Fn::steps`] for the next step.
    fn again(&mut self, strip: &Strip, head: &str) -> R<()> {
        self.strip_add(strip, SKIP_ADDS)?;
        self.br(head);
        Ok(())
    }

    fn not(&mut self, c: &str) -> String {
        let r = self.t();
        self.line(&format!("{r} = xor i1 {c}, true"));
        r
    }

    /// In a `next`: steps the cursor at state field `p` into `out`,
    /// returning false when it has ended.
    fn pull(&mut self, p: &str, out: &str) -> R<()> {
        let c = self.t();
        self.line(&format!("{c} = load {FN_LTY}, ptr {p}"));
        let ok = self.next_of(&c, "%site", out)?;
        let end = self.not(&ok);
        self.stop_if(&end);
        Ok(())
    }

    /// In a `next`: calls the function at state field `p`, of type `ft`,
    /// with `x` at the consumer's site; `None` after a call that does not
    /// return, the block ended.
    fn call_at(&mut self, p: &str, ft: &ValTy, x: V) -> R<Option<V>> {
        let f = self.load(ft.clone(), p)?;
        let y = self.apply_at(&f, &[x], "%site", None)?;
        if matches!(y.ty, ValTy::Never) {
            self.line("ret i1 0");
            return Ok(None);
        }
        Ok(Some(y))
    }

    /// As [`Fn::call_at`], with item `x`, which this step owns: a trap in
    /// the function releases it.
    fn call_item(&mut self, p: &str, ft: &ValTy, x: &V) -> R<Option<V>> {
        self.with_item(x, |me| me.call_at(p, ft, x.clone()))
    }

    /// Emits `f`, item `x` released by a trap unwinding from inside it.
    fn with_item<T>(&mut self, x: &V, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let slot = self.spill(x)?;
        self.guarded(&slot, &x.ty, f)
    }

    /// A tuple of `vs`.
    pub(super) fn tuple(&mut self, vs: &[V]) -> R<V> {
        let t = ValTy::Tuple(vs.iter().map(|v| v.ty.clone()).collect());
        let l = self.lty(&t)?;
        let mut acc = "undef".to_string();
        for (i, v) in vs.iter().enumerate() {
            let vl = self.lty(&v.ty)?;
            let x = self.t();
            self.line(&format!("{x} = insertvalue {l} {acc}, {vl} {}, {i}", v.op));
            acc = x;
        }
        Ok(V { op: acc, ty: t })
    }

    /// The rest of a traversal after `split_first`: each start clones
    /// cursor `c`, which is never stepped again. The env holds `src` too,
    /// whose contents the cursor reads.
    fn resume(&mut self, c: &str, src: &V, item: ValTy) -> R<V> {
        let key = ("resume", Vec::new(), None);
        let el = format!("{{ i64, ptr, {FN_LTY}, {FN_LTY} }}");
        if !self.m.seqs.contains(&key) {
            self.m.seqs.push(key);
            let mut me = Fn::blank(&mut *self.m, self.id, self.f, Vec::new(), ValTy::Unit);
            let p = me.t();
            me.line(&format!("{p} = getelementptr {el}, ptr %env, i32 0, i32 3"));
            let x = me.t();
            me.line(&format!("{x} = load {FN_LTY}, ptr {p}"));
            let y = me.clone_cursor(&x);
            me.line(&format!("ret {FN_LTY} {y}"));
            let text = format!(
                "define private {FN_LTY} @sqresume(ptr %env, i32 %site) {} {{\nentry:\n{}{}}}\n\n",
                me.attrs(),
                me.allocas,
                me.body
            );
            self.m.out.push_str(&text);
        }
        let seq = ValTy::Seq(Box::new(item));
        let drop = self.m.helper(
            Helper::EnvDrop,
            &ValTy::Tuple(vec![seq.clone(), seq.clone()]),
        );
        let e = self.heap(&el);
        self.line(&format!("store i64 1, ptr {e}"));
        self.retain(src)?;
        for (i, (l, op)) in [
            ("ptr", drop.as_str()),
            (FN_LTY, src.op.as_str()),
            (FN_LTY, c),
        ]
        .into_iter()
        .enumerate()
        {
            let p = self.t();
            self.line(&format!(
                "{p} = getelementptr {el}, ptr {e}, i32 0, i32 {}",
                i + 1
            ));
            self.line(&format!("store {l} {op}, ptr {p}"));
        }
        Ok(self.fn_value("@sqresume", &e, seq))
    }

    /// Calls `body` with each item of `s`, stepped for a consumer at
    /// `site`, and the label that leaves the loop. With `loop_`, `break`
    /// and `continue` inside reach this loop, whose passes `body` counts
    /// for the preemption check.
    fn drain(
        &mut self,
        s: &V,
        t: &ValTy,
        site: &str,
        loop_: bool,
        mut body: impl FnMut(&mut Self, V, &str) -> R<()>,
    ) -> R<()> {
        let c = self.start_of(&s.op, site)?;
        // The cursor is the traversal's owner: released at the end, and
        // by `return` or `break` out of a loop (design 714).
        let cur = V {
            op: c.clone(),
            ty: ValTy::Seq(Box::new(t.clone())),
        };
        // A trap while stepping, or in a body that is no loop's, releases
        // the cursor (design 712); a loop's body has it as its count.
        let cp = self.spill(&cur)?;
        let l = self.lty(t)?;
        let out = self.alloca(&l);
        let (head, inner, end) = (
            self.label("pull"),
            self.label("item"),
            self.label("drained"),
        );
        let strip = (!loop_).then(|| self.strip_open(CALL_STRIP));
        self.br(&head);
        self.start(&head);
        let ok = self.guarded(&cp, &cur.ty, |me| {
            // Before the step, which gives an item that no pad knows of.
            if let Some(s) = &strip {
                me.strip_pass(s)?;
            }
            me.next_of(&c, site, &out)
        })?;
        self.line(&format!("br i1 {ok}, label %{inner}, label %{end}"));
        self.start(&inner);
        let x = self.load(t.clone(), &out)?;
        let r = if loop_ {
            self.loops.push(Loop {
                cont: head.clone(),
                end: end.clone(),
                depth: self.scopes.len(),
                defers: self.defers.len(),
                count: Some(cur.clone()),
            });
            let r = body(self, x, &end);
            self.loops.pop();
            r
        } else {
            self.guarded(&cp, &cur.ty, |me| body(me, x, &end))
        };
        r?;
        self.br(&head);
        self.start(&end);
        self.release(&cur)
    }

    /// Releases cursor `c` over items of `t`: its traversal is done.
    fn release_cursor(&mut self, c: &str, t: &ValTy) -> R<()> {
        self.release(&V {
            op: c.to_string(),
            ty: ValTy::Seq(Box::new(t.clone())),
        })
    }

    // ---- sources ----

    /// `seq()` of a `collections.Slots`, whose types are `ts`: its live
    /// entries along their chain. The `Seq` owns the table, so a cursor
    /// holds no count, and nothing is copied (design 939).
    fn over_slots(&mut self, s: V, ts: Types) -> R<V> {
        let pair = ts.pair();
        self.node(
            Node {
                kind: "slots",
                tys: vec![pair.clone()],
                item: pair,
                env: vec![s],
                state: vec!["ptr".into(), "i64".into()],
                subs: Vec::new(),
                owned: Vec::new(),
            },
            |me, env| me.slots_start(&nth(env, 0)?),
            move |me, s| {
                let (lp, ip) = (nth(s, 0)?, nth(s, 1)?);
                let (l, i, end) = (me.t(), me.t(), me.t());
                me.line(&format!("{l} = load ptr, ptr {lp}"));
                me.line(&format!("{i} = load i64, ptr {ip}"));
                me.line(&format!("{end} = icmp slt i64 {i}, 0"));
                me.stop_if(&end);
                let (pair, next) = me.slots_pair(&l, &ts, &i)?;
                let x = me.tuple(&pair)?;
                me.retain(&x)?;
                let xl = me.lty(&x.ty)?;
                me.line(&format!("store {xl} {}, ptr %out", x.op));
                me.line(&format!("store i64 {next}, ptr {ip}"));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    /// `seq()` of a `collections.Deque`, whose types are `ts`: its items
    /// front to back. The `Seq` owns the value, as in [`Fn::over_slots`].
    fn over_deque(&mut self, d: V, ts: super::deque::Types) -> R<V> {
        let item = ts.item.clone();
        self.node(
            Node {
                kind: "deque",
                tys: vec![item.clone()],
                item,
                env: vec![d],
                // The ring, the cell of the next item, and how many are left.
                state: vec!["ptr".into(), "i64".into(), "i64".into()],
                subs: Vec::new(),
                owned: Vec::new(),
            },
            |me, env| me.deque_start(&nth(env, 0)?),
            move |me, s| {
                let (rp, ip, np) = (nth(s, 0)?, nth(s, 1)?, nth(s, 2)?);
                let (n, end) = (me.t(), me.t());
                me.line(&format!("{n} = load i64, ptr {np}"));
                me.line(&format!("{end} = icmp sle i64 {n}, 0"));
                me.stop_if(&end);
                let (ring, i, left) = (me.t(), me.t(), me.t());
                me.line(&format!("{ring} = load ptr, ptr {rp}"));
                me.line(&format!("{i} = load i64, ptr {ip}"));
                let (x, next) = me.deque_item(&ring, &ts, &i)?;
                me.retain(&x)?;
                let xl = me.lty(&x.ty)?;
                me.line(&format!("store {xl} {}, ptr %out", x.op));
                me.line(&format!("store i64 {next}, ptr {ip}"));
                me.line(&format!("{left} = sub i64 {n}, 1"));
                me.line(&format!("store i64 {left}, ptr {np}"));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    /// `seq()` of a `Map` or `Set` of entries `e`, in walk order. The `Seq`
    /// owns the table, so a cursor, the slot to look from, holds no count,
    /// and nothing is copied.
    fn over_table(&mut self, xs: V, e: ValTy) -> R<V> {
        self.node(
            Node {
                kind: "table",
                tys: vec![e.clone()],
                item: e.clone(),
                env: vec![xs],
                state: vec!["ptr".into(), "i64".into()],
                subs: Vec::new(),
                owned: Vec::new(),
            },
            |_, env| Ok(vec![nth(env, 0)?.op, "0".into()]),
            move |me, s| {
                let (hp, ip) = (nth(s, 0)?, nth(s, 1)?);
                let size = me.esize(&e)?;
                let (h, at, end) = (me.t(), me.t(), me.t());
                me.line(&format!("{h} = load ptr, ptr {hp}"));
                me.line(&format!(
                    "{at} = call ptr @agl_rt_table_next(ptr {h}, i64 {size}, ptr {ip})"
                ));
                me.line(&format!("{end} = icmp eq ptr {at}, null"));
                me.stop_if(&end);
                let x = me.load(e.clone(), &at)?;
                me.retain(&x)?;
                let xl = me.lty(&e)?;
                me.line(&format!("store {xl} {}, ptr %out", x.op));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    /// `seq()` of any collection: a traversal is an owner of it (BK-15).
    fn over(&mut self, xs: V) -> R<V> {
        if let Some(ty) = self.m.sorted(&xs.ty) {
            let op = self.part(&xs, 0)?;
            return self.over_ranks(V { op, ty }, None);
        }
        if let Some(e) = self.m.heap(&xs.ty) {
            return self.over_heap(xs, e);
        }
        if let Some(ts) = self.m.lru(&xs.ty) {
            return self.over_lru(xs, ts);
        }
        if let Some(ts) = self.m.deque(&xs.ty) {
            return self.over_deque(xs, ts);
        }
        if let Some(ts) = self.m.slots(&xs.ty) {
            return self.over_slots(xs, ts);
        }
        if let Some((e, ..)) = super::table::parts(&xs.ty) {
            return self.over_table(xs, e);
        }
        let ValTy::List(e) = &xs.ty else {
            return no("`seq()` of a value that is no collection", None);
        };
        let e = (**e).clone();
        let es = e.clone();
        self.node(
            Node {
                kind: "items",
                tys: vec![e.clone()],
                item: e,
                env: vec![xs],
                state: vec!["ptr".into(), "i64".into()],
                subs: Vec::new(),
                owned: Vec::new(),
            },
            |_, env| Ok(vec![nth(env, 0)?.op, "0".into()]),
            move |me, s| {
                let (lp, ip) = (nth(s, 0)?, nth(s, 1)?);
                let l = me.t();
                me.line(&format!("{l} = load ptr, ptr {lp}"));
                let i = me.t();
                me.line(&format!("{i} = load i64, ptr {ip}"));
                let n = me.list_len(&l);
                let end = me.t();
                me.line(&format!("{end} = icmp sge i64 {i}, {n}"));
                me.stop_if(&end);
                let x = me.elem(&l, &es, &i)?;
                me.retain(&x)?;
                let xl = me.lty(&es)?;
                me.line(&format!("store {xl} {}, ptr %out", x.op));
                let j = me.t();
                me.line(&format!("{j} = add i64 {i}, 1"));
                me.line(&format!("store i64 {j}, ptr {ip}"));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    fn range(&mut self, from: V, to: V) -> R<V> {
        self.node(
            Node {
                kind: "range",
                tys: Vec::new(),
                item: INT,
                env: vec![from, to],
                state: vec!["i64".into(), "i64".into()],
                subs: Vec::new(),
                owned: Vec::new(),
            },
            |_, env| Ok(vec![nth(env, 0)?.op, nth(env, 1)?.op]),
            |me, s| {
                let (np, tp) = (nth(s, 0)?, nth(s, 1)?);
                let n = me.t();
                me.line(&format!("{n} = load i64, ptr {np}"));
                let to = me.t();
                me.line(&format!("{to} = load i64, ptr {tp}"));
                let end = me.t();
                me.line(&format!("{end} = icmp sge i64 {n}, {to}"));
                me.stop_if(&end);
                me.line(&format!("store i64 {n}, ptr %out"));
                let m = me.t();
                me.line(&format!("{m} = add i64 {n}, 1"));
                me.line(&format!("store i64 {m}, ptr {np}"));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    /// `count_from`: the item after `Int.max` traps when pulled (SE-2).
    fn count_from(&mut self, from: V) -> R<V> {
        self.node(
            Node {
                kind: "count_from",
                tys: Vec::new(),
                item: INT,
                env: vec![from],
                state: vec!["i64".into(), "i1".into()],
                subs: Vec::new(),
                owned: Vec::new(),
            },
            |_, env| Ok(vec![nth(env, 0)?.op, "false".into()]),
            |me, s| {
                let (np, pp) = (nth(s, 0)?, nth(s, 1)?);
                let past = me.t();
                me.line(&format!("{past} = load i1, ptr {pp}"));
                let (ovf, go) = (me.label("ovf"), me.label("fits"));
                me.line(&format!("br i1 {past}, label %{ovf}, label %{go}"));
                me.start(&ovf);
                me.trap_at("Overflow", "the result does not fit `Int`", "%site")?;
                me.start(&go);
                let n = me.t();
                me.line(&format!("{n} = load i64, ptr {np}"));
                me.line(&format!("store i64 {n}, ptr %out"));
                let max = me.t();
                me.line(&format!("{max} = icmp eq i64 {n}, {}", i64::MAX));
                me.line(&format!("store i1 {max}, ptr {pp}"));
                let m = me.t();
                me.line(&format!("{m} = add i64 {n}, 1"));
                me.line(&format!("store i64 {m}, ptr {np}"));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    fn repeat(&mut self, v: V) -> R<V> {
        let t = v.ty.clone();
        let l = self.lty(&t)?;
        let tt = t.clone();
        self.node(
            Node {
                kind: "repeat",
                tys: vec![t.clone()],
                item: t,
                env: vec![v],
                state: vec![l],
                subs: Vec::new(),
                owned: Vec::new(),
            },
            |_, env| Ok(vec![nth(env, 0)?.op]),
            move |me, s| {
                let x = me.load(tt.clone(), &nth(s, 0)?)?;
                me.retain(&x)?;
                let xl = me.lty(&tt)?;
                me.line(&format!("store {xl} {}, ptr %out", x.op));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    /// `unfold(start, step)`: `step` gives `Some((item, next))` or ends.
    fn unfold(&mut self, start: V, f: V, loc: Loc) -> R<V> {
        let pair = ret_of(&f.ty).and_then(|o| arg_of(&o));
        let Some(ValTy::Tuple(ts)) = pair else {
            return no("`Seq.unfold` with this function", Some(loc));
        };
        let (t, st) = (nth(&ts, 0)?, nth(&ts, 1)?);
        let state = vec![self.lty(&st)?, FN_LTY.to_string(), "i1".to_string()];
        let (ft, tt, stt) = (f.ty.clone(), t.clone(), st.clone());
        self.node(
            Node {
                kind: "unfold",
                tys: vec![f.ty.clone()],
                item: t,
                env: vec![start, f],
                state,
                subs: Vec::new(),
                // The current state, retained from the start.
                owned: vec![(0, st.clone())],
            },
            |me, env| {
                let s0 = nth(env, 0)?;
                me.retain(&s0)?;
                Ok(vec![s0.op, nth(env, 1)?.op, "false".into()])
            },
            move |me, s| {
                let (sp, fp, dp) = (nth(s, 0)?, nth(s, 1)?, nth(s, 2)?);
                let d = me.t();
                me.line(&format!("{d} = load i1, ptr {dp}"));
                me.stop_if(&d);
                let cur = me.load(stt.clone(), &sp)?;
                let Some(o) = me.call_at(&fp, &ft, cur)? else {
                    return Ok(());
                };
                let tag = me.tag(&o)?;
                let none = me.t();
                me.line(&format!("{none} = icmp ne i32 {tag}, 0"));
                let (end, some) = (me.label("unfolded"), me.label("some"));
                me.line(&format!("br i1 {none}, label %{end}, label %{some}"));
                me.start(&end);
                me.line(&format!("store i1 true, ptr {dp}"));
                me.line("ret i1 0");
                me.start(&some);
                let p = me.payload_moved(&o, 0)?;
                let pl = me.lty(&p.ty)?;
                let (x, nx) = (me.t(), me.t());
                me.line(&format!("{x} = extractvalue {pl} {}, 0", p.op));
                me.line(&format!("{nx} = extractvalue {pl} {}, 1", p.op));
                let (xl, sl) = (me.lty(&tt)?, me.lty(&stt)?);
                // The next state replaces the one `step` read.
                me.release_at(&sp, &stt)?;
                me.line(&format!("store {xl} {x}, ptr %out"));
                me.line(&format!("store {sl} {nx}, ptr {sp}"));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    // ---- adapters ----

    /// An adapter that calls function `f` on the items of `src`, of `t`.
    fn with_fn(&mut self, name: &str, src: V, t: ValTy, f: V, loc: Loc) -> R<V> {
        let refuse = || no(format!("`Seq.{name}` with this function"), Some(loc));
        let Some(r) = ret_of(&f.ty) else {
            return refuse();
        };
        let (kind, item): (&'static str, ValTy) = match name {
            "map" => ("map", r),
            "filter" => ("filter", t.clone()),
            "keep_while" => ("keep_while", t.clone()),
            "skip_while" => ("skip_while", t.clone()),
            "filter_map" => match arg_of(&r) {
                Some(u) => ("filter_map", u),
                None => return refuse(),
            },
            "flat_map" => match item_of(&r) {
                Some(u) => ("flat_map", u),
                None => return refuse(),
            },
            _ => return refuse(),
        };
        let mut state = vec![FN_LTY.to_string(), FN_LTY.to_string()];
        let mut subs = vec![0];
        let mut owned = Vec::new();
        match kind {
            "keep_while" | "skip_while" => state.push("i1".into()),
            "flat_map" => {
                // The inner cursor, and the inner `Seq` it reads from.
                state.push(FN_LTY.into());
                state.push(FN_LTY.into());
                subs.push(2);
                owned.push((3, ValTy::Seq(Box::new(item.clone()))));
            }
            _ => {}
        }
        let (ft, tt, it) = (f.ty.clone(), t.clone(), item.clone());
        self.node(
            Node {
                kind,
                tys: vec![t, f.ty.clone()],
                item,
                env: vec![src, f],
                state,
                subs,
                owned,
            },
            move |me, env| {
                let c = me.start_of(&nth(env, 0)?.op, "%site")?;
                let f = nth(env, 1)?.op;
                Ok(match kind {
                    "keep_while" => vec![c, f, "false".into()],
                    "skip_while" => vec![c, f, "true".into()],
                    "flat_map" => vec![c, f, me.done().into(), "zeroinitializer".into()],
                    _ => vec![c, f],
                })
            },
            move |me, s| me.adapt(kind, s, &tt, &ft, &it),
        )
    }

    /// The `next` body of adapter `kind` over items of `t`, calling a
    /// function of type `ft`, giving items of `item`.
    fn adapt(&mut self, kind: &str, s: &[String], t: &ValTy, ft: &ValTy, item: &ValTy) -> R<()> {
        let (cp, fp) = (nth(s, 0)?, nth(s, 1)?);
        let (tl, il) = (self.lty(t)?, self.lty(item)?);
        match kind {
            "map" => {
                let tmp = self.alloca(&tl);
                self.pull(&cp, &tmp)?;
                let x = self.load(t.clone(), &tmp)?;
                let Some(y) = self.call_item(&fp, ft, &x)? else {
                    return Ok(());
                };
                self.release(&x)?;
                self.line(&format!("store {il} {}, ptr %out", y.op));
                self.line("ret i1 1");
            }
            "filter" | "filter_map" => {
                let head = self.label("seek");
                let strip = self.steps(&head);
                let tmp = if kind == "filter" {
                    "%out".to_string()
                } else {
                    self.alloca(&tl)
                };
                self.pull(&cp, &tmp)?;
                let x = self.load(t.clone(), &tmp)?;
                let Some(y) = self.call_item(&fp, ft, &x)? else {
                    return Ok(());
                };
                let yes = self.label("found");
                if kind == "filter" {
                    // A rejected item goes.
                    let drop = self.label("reject");
                    self.line(&format!("br i1 {}, label %{yes}, label %{drop}", y.op));
                    self.start(&drop);
                    self.release(&x)?;
                    self.again(&strip, &head)?;
                    self.start(&yes);
                } else {
                    self.release(&x)?;
                    let tag = self.tag(&y)?;
                    let some = self.t();
                    self.line(&format!("{some} = icmp eq i32 {tag}, 0"));
                    let none = self.label("reject");
                    self.line(&format!("br i1 {some}, label %{yes}, label %{none}"));
                    self.start(&none);
                    self.again(&strip, &head)?;
                    self.start(&yes);
                    let p = self.payload_moved(&y, 0)?;
                    self.line(&format!("store {il} {}, ptr %out", p.op));
                }
                self.line("ret i1 1");
            }
            "flat_map" => {
                let ip = nth(s, 2)?;
                let (head, yes, more) = (
                    self.label("inner"),
                    self.label("found"),
                    self.label("outer"),
                );
                let strip = self.steps(&head);
                let inner = self.t();
                self.line(&format!("{inner} = load {FN_LTY}, ptr {ip}"));
                let ok = self.next_of(&inner, "%site", "%out")?;
                self.line(&format!("br i1 {ok}, label %{yes}, label %{more}"));
                self.start(&yes);
                self.line("ret i1 1");
                self.start(&more);
                // The ended inner cursor and its `Seq` go.
                let sp = nth(s, 3)?;
                let seq = ValTy::Seq(Box::new(item.clone()));
                self.release_at(&ip, &seq)?;
                self.release_at(&sp, &seq)?;
                let done = self.done();
                self.line(&format!("store {FN_LTY} {done}, ptr {ip}"));
                self.line(&format!("store {FN_LTY} zeroinitializer, ptr {sp}"));
                let tmp = self.alloca(&tl);
                self.pull(&cp, &tmp)?;
                let x = self.load(t.clone(), &tmp)?;
                let Some(sq) = self.call_item(&fp, ft, &x)? else {
                    return Ok(());
                };
                self.release(&x)?;
                self.line(&format!("store {FN_LTY} {}, ptr {sp}", sq.op));
                let c = self.start_of(&sq.op, "%site")?;
                self.line(&format!("store {FN_LTY} {c}, ptr {ip}"));
                self.again(&strip, &head)?;
            }
            "keep_while" => {
                let dp = nth(s, 2)?;
                let d = self.t();
                self.line(&format!("{d} = load i1, ptr {dp}"));
                self.stop_if(&d);
                self.pull(&cp, "%out")?;
                let x = self.load(t.clone(), "%out")?;
                let Some(b) = self.call_item(&fp, ft, &x)? else {
                    return Ok(());
                };
                let (yes, end) = (self.label("kept"), self.label("ended"));
                self.line(&format!("br i1 {}, label %{yes}, label %{end}", b.op));
                self.start(&yes);
                self.line("ret i1 1");
                self.start(&end);
                let x = self.load(t.clone(), "%out")?;
                self.release(&x)?;
                self.line(&format!("store i1 true, ptr {dp}"));
                self.line("ret i1 0");
            }
            "skip_while" => {
                let kp = nth(s, 2)?;
                let (head, test, take, yes) = (
                    self.label("seek"),
                    self.label("test"),
                    self.label("take"),
                    self.label("found"),
                );
                let strip = self.steps(&head);
                self.pull(&cp, "%out")?;
                let k = self.t();
                self.line(&format!("{k} = load i1, ptr {kp}"));
                self.line(&format!("br i1 {k}, label %{test}, label %{yes}"));
                self.start(&test);
                let x = self.load(t.clone(), "%out")?;
                let Some(b) = self.call_item(&fp, ft, &x)? else {
                    return Ok(());
                };
                // A skipped item goes.
                let drop = self.label("skipped");
                self.line(&format!("br i1 {}, label %{drop}, label %{take}", b.op));
                self.start(&drop);
                self.release(&x)?;
                self.again(&strip, &head)?;
                self.start(&take);
                self.line(&format!("store i1 false, ptr {kp}"));
                self.br(&yes);
                self.start(&yes);
                self.line("ret i1 1");
            }
            _ => return no(format!("`Seq.{kind}`"), None),
        }
        Ok(())
    }

    /// An adapter whose argument `a` is a count or another `Seq`.
    fn with_arg(&mut self, name: &str, src: V, t: ValTy, a: V) -> R<V> {
        let (kind, item, state, subs): (&'static str, ValTy, Vec<String>, Vec<usize>) = match name {
            "limit" => (
                "limit",
                t.clone(),
                vec![FN_LTY.into(), "i64".into()],
                vec![0],
            ),
            "skip" => (
                "skip",
                t.clone(),
                vec![FN_LTY.into(), "i64".into()],
                vec![0],
            ),
            "chain" => (
                "chain",
                t.clone(),
                vec![FN_LTY.into(), FN_LTY.into(), "i1".into()],
                vec![0],
            ),
            "zip" => {
                let Some(u) = item_of(&a.ty) else {
                    return no("`Seq.zip` with this argument", None);
                };
                (
                    "zip",
                    ValTy::Tuple(vec![t.clone(), u]),
                    vec![FN_LTY.into(), FN_LTY.into(), "i1".into()],
                    vec![0, 1],
                )
            }
            "chunks" => (
                "chunks",
                ValTy::List(Box::new(t.clone())),
                vec![FN_LTY.into(), "i64".into(), "i1".into()],
                vec![0],
            ),
            _ => return no(format!("`Seq.{name}`"), None),
        };
        let (tt, it) = (t.clone(), item.clone());
        self.node(
            Node {
                kind,
                tys: vec![item.clone(), t],
                item,
                env: vec![src, a],
                state,
                subs,
                owned: Vec::new(),
            },
            move |me, env| {
                let c = me.start_of(&nth(env, 0)?.op, "%site")?;
                let a = nth(env, 1)?.op;
                Ok(match kind {
                    "chain" => vec![c, a, "false".into()],
                    "zip" => {
                        let d = me.start_of(&a, "%site")?;
                        vec![c, d, "false".into()]
                    }
                    _ => {
                        // A count the checker proved `Natural` or, for
                        // `chunks`, `Positive`; clamped all the same.
                        let low = if kind == "chunks" { 1 } else { 0 };
                        let lt = me.t();
                        me.line(&format!("{lt} = icmp slt i64 {a}, {low}"));
                        let n = me.t();
                        me.line(&format!("{n} = select i1 {lt}, i64 {low}, i64 {a}"));
                        if kind == "chunks" {
                            vec![c, n, "false".into()]
                        } else {
                            vec![c, n]
                        }
                    }
                })
            },
            move |me, s| me.adapt_arg(kind, s, &tt, &it),
        )
    }

    /// The `next` body of adapter `kind` over items of `t`.
    fn adapt_arg(&mut self, kind: &str, s: &[String], t: &ValTy, item: &ValTy) -> R<()> {
        let (cp, ap) = (nth(s, 0)?, nth(s, 1)?);
        let tl = self.lty(t)?;
        match kind {
            "limit" => {
                let left = self.t();
                self.line(&format!("{left} = load i64, ptr {ap}"));
                let z = self.t();
                self.line(&format!("{z} = icmp sle i64 {left}, 0"));
                self.stop_if(&z);
                let l = self.t();
                self.line(&format!("{l} = sub i64 {left}, 1"));
                self.line(&format!("store i64 {l}, ptr {ap}"));
                let c = self.t();
                self.line(&format!("{c} = load {FN_LTY}, ptr {cp}"));
                let ok = self.next_of(&c, "%site", "%out")?;
                self.line(&format!("ret i1 {ok}"));
            }
            "skip" => {
                let (head, drop, end, rest) = (
                    self.label("skip"),
                    self.label("drop"),
                    self.label("short"),
                    self.label("rest"),
                );
                let strip = self.steps(&head);
                let left = self.t();
                self.line(&format!("{left} = load i64, ptr {ap}"));
                let z = self.t();
                self.line(&format!("{z} = icmp sle i64 {left}, 0"));
                self.line(&format!("br i1 {z}, label %{rest}, label %{drop}"));
                self.start(&drop);
                let l = self.t();
                self.line(&format!("{l} = sub i64 {left}, 1"));
                self.line(&format!("store i64 {l}, ptr {ap}"));
                let tmp = self.alloca(&tl);
                let c = self.t();
                self.line(&format!("{c} = load {FN_LTY}, ptr {cp}"));
                let ok = self.next_of(&c, "%site", &tmp)?;
                // A skipped item goes.
                let gone = self.label("skipped");
                self.line(&format!("br i1 {ok}, label %{gone}, label %{end}"));
                self.start(&gone);
                let x = self.load(t.clone(), &tmp)?;
                self.release(&x)?;
                self.again(&strip, &head)?;
                self.start(&end);
                self.line(&format!("store i64 0, ptr {ap}"));
                self.line("ret i1 0");
                self.start(&rest);
                let c = self.t();
                self.line(&format!("{c} = load {FN_LTY}, ptr {cp}"));
                let ok = self.next_of(&c, "%site", "%out")?;
                self.line(&format!("ret i1 {ok}"));
            }
            "chain" => {
                let sp = nth(s, 2)?;
                let (head, yes, end) = (
                    self.label("chain"),
                    self.label("found"),
                    self.label("ended"),
                );
                self.br(&head);
                self.start(&head);
                let c = self.t();
                self.line(&format!("{c} = load {FN_LTY}, ptr {cp}"));
                let ok = self.next_of(&c, "%site", "%out")?;
                self.line(&format!("br i1 {ok}, label %{yes}, label %{end}"));
                self.start(&yes);
                self.line("ret i1 1");
                self.start(&end);
                let second = self.t();
                self.line(&format!("{second} = load i1, ptr {sp}"));
                self.stop_if(&second);
                self.line(&format!("store i1 true, ptr {sp}"));
                let more = self.t();
                self.line(&format!("{more} = load {FN_LTY}, ptr {ap}"));
                self.release_at(&cp, &ValTy::Seq(Box::new(t.clone())))?;
                let n = self.start_of(&more, "%site")?;
                self.line(&format!("store {FN_LTY} {n}, ptr {cp}"));
                self.br(&head);
            }
            "zip" => {
                let dp = nth(s, 2)?;
                let ValTy::Tuple(ts) = item else {
                    return no("`Seq.zip`", None);
                };
                let u = nth(ts, 1)?;
                let d = self.t();
                self.line(&format!("{d} = load i1, ptr {dp}"));
                self.stop_if(&d);
                let ta = self.alloca(&tl);
                self.pull(&cp, &ta)?;
                let tb = self.alloca(&self.lty(&u)?);
                let c = self.t();
                self.line(&format!("{c} = load {FN_LTY}, ptr {ap}"));
                let ok = self.guarded(&ta, t, |me| me.next_of(&c, "%site", &tb))?;
                let (both, end) = (self.label("both"), self.label("ended"));
                self.line(&format!("br i1 {ok}, label %{both}, label %{end}"));
                self.start(&end);
                let x = self.load(t.clone(), &ta)?;
                self.release(&x)?;
                self.line(&format!("store i1 true, ptr {dp}"));
                self.line("ret i1 0");
                self.start(&both);
                let x = self.load(t.clone(), &ta)?;
                let y = self.load(u, &tb)?;
                let p = self.tuple(&[x, y])?;
                let pl = self.lty(&p.ty)?;
                self.line(&format!("store {pl} {}, ptr %out", p.op));
                self.line("ret i1 1");
            }
            "chunks" => {
                let dp = nth(s, 2)?;
                let d = self.t();
                self.line(&format!("{d} = load i1, ptr {dp}"));
                self.stop_if(&d);
                let slot = self.alloca("ptr");
                let l0 = self.new_list(t, "0")?;
                self.line(&format!("store ptr {l0}, ptr {slot}"));
                let (head, pull, add, fin) = (
                    self.label("chunk"),
                    self.label("pull"),
                    self.label("add"),
                    self.label("full"),
                );
                let strip = self.steps(&head);
                let l = self.t();
                self.line(&format!("{l} = load ptr, ptr {slot}"));
                let n = self.list_len(&l);
                let size = self.t();
                self.line(&format!("{size} = load i64, ptr {ap}"));
                let full = self.t();
                self.line(&format!("{full} = icmp sge i64 {n}, {size}"));
                self.line(&format!("br i1 {full}, label %{fin}, label %{pull}"));
                self.start(&pull);
                let tmp = self.alloca(&tl);
                let c = self.t();
                self.line(&format!("{c} = load {FN_LTY}, ptr {cp}"));
                // The chunk so far goes when the pull traps.
                let chunk = ValTy::List(Box::new(t.clone()));
                let ok = self.guarded(&slot, &chunk, |me| me.next_of(&c, "%site", &tmp))?;
                self.line(&format!("br i1 {ok}, label %{add}, label %{fin}"));
                self.start(&add);
                let x = self.load(t.clone(), &tmp)?;
                self.push_to(&slot, t, &x)?;
                self.guarded(&slot, &chunk, |me| me.again(&strip, &head))?;
                self.start(&fin);
                let l = self.t();
                self.line(&format!("{l} = load ptr, ptr {slot}"));
                let n = self.list_len(&l);
                let empty = self.t();
                self.line(&format!("{empty} = icmp eq i64 {n}, 0"));
                let (none, give) = (self.label("ended"), self.label("give"));
                self.line(&format!("br i1 {empty}, label %{none}, label %{give}"));
                self.start(&none);
                self.release(&V {
                    op: l.clone(),
                    ty: ValTy::List(Box::new(t.clone())),
                })?;
                self.line(&format!("store i1 true, ptr {dp}"));
                self.line("ret i1 0");
                self.start(&give);
                self.line(&format!("store ptr {l}, ptr %out"));
                self.line("ret i1 1");
            }
            _ => return no(format!("`Seq.{kind}`"), None),
        }
        Ok(())
    }

    fn enumerate(&mut self, src: V, t: ValTy) -> R<V> {
        let item = ValTy::Tuple(vec![INT, t.clone()]);
        let (tt, it) = (t.clone(), item.clone());
        self.node(
            Node {
                kind: "enumerate",
                tys: vec![t],
                item,
                env: vec![src],
                state: vec![FN_LTY.into(), "i64".into()],
                subs: vec![0],
                owned: Vec::new(),
            },
            |me, env| {
                let c = me.start_of(&nth(env, 0)?.op, "%site")?;
                Ok(vec![c, "0".into()])
            },
            move |me, s| {
                let (cp, ip) = (nth(s, 0)?, nth(s, 1)?);
                let tmp = me.alloca(&me.lty(&tt)?);
                me.pull(&cp, &tmp)?;
                let x = me.load(tt.clone(), &tmp)?;
                let i = me.load(INT, &ip)?;
                let j = me.t();
                me.line(&format!("{j} = add i64 {}, 1", i.op));
                me.line(&format!("store i64 {j}, ptr {ip}"));
                let p = me.tuple(&[i, x])?;
                let pl = me.lty(&it)?;
                me.line(&format!("store {pl} {}, ptr %out", p.op));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    // ---- consumers ----

    /// Appends owned `x` to the list in `slot`, of `e`.
    fn push_to(&mut self, slot: &str, e: &ValTy, x: &V) -> R<()> {
        let l = self.unique(slot, e, Some("1"))?;
        let n = self.list_len(&l);
        self.put(&l, e, &n, x)?;
        let m = self.t();
        self.line(&format!("{m} = add i64 {n}, 1"));
        self.set_len(&l, &m);
        Ok(())
    }

    /// Every item of `s` in a new list.
    fn gather(&mut self, s: &V, t: &ValTy, site: &str) -> R<V> {
        let slot = self.alloca("ptr");
        let l0 = self.new_list(t, "0")?;
        self.line(&format!("store ptr {l0}, ptr {slot}"));
        let lt = ValTy::List(Box::new(t.clone()));
        self.guarded(&slot, &lt, |me| {
            me.drain(s, t, site, false, |me, x, _| me.push_to(&slot, t, &x))
        })?;
        let l = self.t();
        self.line(&format!("{l} = load ptr, ptr {slot}"));
        Ok(V {
            op: l,
            ty: ValTy::List(Box::new(t.clone())),
        })
    }

    fn fold(&mut self, s: &V, t: &ValTy, init: V, f: V, loc: Loc) -> R<V> {
        let at = ret_of(&f.ty).unwrap_or_else(|| init.ty.clone());
        let init = self.coerce(init, &at, Some(loc))?;
        // The start is handed out when there is no item (BK-15).
        self.retain(&init)?;
        let acc = self.spill(&init)?;
        let site = self.m.loc(loc).to_string();
        let al = self.lty(&at)?;
        let acc_ty = at.clone();
        self.guarded(&acc, &acc_ty, |me| {
            me.drain(s, t, &site, false, |me, x, _| {
                let a = me.load(at.clone(), &acc)?;
                let r = me.with_item(&x, |me| me.apply(&f, &[a.clone(), x.clone()], loc))?;
                if !matches!(r.ty, ValTy::Never) {
                    // `f` read the old total and the item; both go.
                    me.release(&a)?;
                    me.release(&x)?;
                    me.line(&format!("store {al} {}, ptr {acc}", r.op));
                }
                Ok(())
            })
        })?;
        self.load(at, &acc)
    }

    /// `last`, or with `f` `find`: the item as `Some`, or `None`.
    fn last_or_find(&mut self, s: &V, t: &ValTy, f: Option<V>, loc: Loc) -> R<V> {
        let site = self.m.loc(loc).to_string();
        let tl = self.lty(t)?;
        let (has, val) = (self.alloca("i1"), self.alloca(&tl));
        self.line(&format!("store i1 false, ptr {has}"));
        self.line(&format!("store {tl} zeroinitializer, ptr {val}"));
        // The last item so far goes when a later pull traps; a zeroed value
        // releases nothing.
        self.guarded(&val, t, |me| {
            me.drain(s, t, &site, false, |me, x, end| {
                let Some(f) = &f else {
                    me.release_at(&val, t)?;
                    me.line(&format!("store {tl} {}, ptr {val}", x.op));
                    me.line(&format!("store i1 true, ptr {has}"));
                    return Ok(());
                };
                let b = me.with_item(&x, |me| me.apply(f, std::slice::from_ref(&x), loc))?;
                if matches!(b.ty, ValTy::Never) {
                    return Ok(());
                }
                let (hit, miss) = (me.label("hit"), me.label("miss"));
                me.line(&format!("br i1 {}, label %{hit}, label %{miss}", b.op));
                me.start(&hit);
                me.line(&format!("store {tl} {}, ptr {val}", x.op));
                me.line(&format!("store i1 true, ptr {has}"));
                me.br(end);
                me.start(&miss);
                me.release(&x)?;
                Ok(())
            })
        })?;
        let ok = self.t();
        self.line(&format!("{ok} = load i1, ptr {has}"));
        let x = self.load(t.clone(), &val)?;
        self.option(t.clone(), &ok, &x)
    }

    fn any_all(&mut self, any: bool, s: &V, t: &ValTy, f: V, loc: Loc) -> R<V> {
        let site = self.m.loc(loc).to_string();
        let res = self.alloca("i1");
        self.line(&format!("store i1 {}, ptr {res}", !any));
        self.drain(s, t, &site, false, |me, x, end| {
            let b = me.with_item(&x, |me| me.apply(&f, std::slice::from_ref(&x), loc))?;
            if matches!(b.ty, ValTy::Never) {
                return Ok(());
            }
            me.release(&x)?;
            let (hit, miss) = (me.label("hit"), me.label("miss"));
            let (yes, no_) = if any { (&hit, &miss) } else { (&miss, &hit) };
            me.line(&format!("br i1 {}, label %{yes}, label %{no_}", b.op));
            me.start(&hit);
            me.line(&format!("store i1 {any}, ptr {res}"));
            me.br(end);
            me.start(&miss);
            Ok(())
        })?;
        self.load(ValTy::Bool, &res)
    }

    /// `min` or `max`: the first of equal extremes (SE-3), by `ord`.
    fn extreme(&mut self, min: bool, s: &V, t: &ValTy, ord: OrdBy, loc: Loc) -> R<V> {
        let at = self.m.loc(loc);
        let site = at.to_string();
        let cmp = self.m.helper(Helper::Cmp(ord), t);
        let tl = self.lty(t)?;
        let (has, best) = (self.alloca("i1"), self.alloca(&tl));
        self.line(&format!("store i1 false, ptr {has}"));
        self.line(&format!("store {tl} zeroinitializer, ptr {best}"));
        let lose = self.alloca(&tl);
        // The best so far goes when a later pull or a `cmp` traps.
        let pass = |me: &mut Self, x: V, _: &str| {
            // The item that loses goes: `x`, or the best it replaces.
            me.line(&format!("store {tl} {}, ptr {lose}", x.op));
            let h = me.t();
            me.line(&format!("{h} = load i1, ptr {has}"));
            let (test, set, keep) = (me.label("test"), me.label("better"), me.label("keep"));
            me.line(&format!("br i1 {h}, label %{test}, label %{set}"));
            me.start(&test);
            let xp = me.spill(&x)?;
            let r = me.t();
            me.line(&format!(
                "{r} = call i32 {cmp}(ptr inttoptr (i64 {at} to ptr), ptr {xp}, ptr {best})"
            ));
            // The thunk caught a trap in a package `cmp`: the item goes, and
            // the trap is raised again (design 712).
            let p = me.t();
            me.line(&format!("{p} = call i1 @agl_rt_pending()"));
            let (bad, fine) = (me.label("pending"), me.label("compared"));
            me.line(&format!("br i1 {p}, label %{bad}, label %{fine}"));
            me.start(&bad);
            me.release_at(&lose, t)?;
            me.raise()?;
            me.start(&fine);
            let b = me.t();
            let op = if min { "slt" } else { "sgt" };
            me.line(&format!("{b} = icmp {op} i32 {r}, 0"));
            me.line(&format!("br i1 {b}, label %{set}, label %{keep}"));
            me.start(&set);
            let old = me.load(t.clone(), &best)?;
            me.line(&format!("store {tl} {}, ptr {lose}", old.op));
            me.line(&format!("store {tl} {}, ptr {best}", x.op));
            me.line(&format!("store i1 true, ptr {has}"));
            me.br(&keep);
            me.start(&keep);
            me.release_at(&lose, t)?;
            Ok(())
        };
        self.guarded(&best, t, |me| me.drain(s, t, &site, false, pass))?;
        let ok = self.t();
        self.line(&format!("{ok} = load i1, ptr {has}"));
        let x = self.load(t.clone(), &best)?;
        self.option(t.clone(), &ok, &x)
    }
}
