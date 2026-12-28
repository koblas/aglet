//! `collections.Heap` (DOC-SPEC 13, "Linked structures"; designs 939 and
//! 998): a record of one field, a [`ValTy::Heap`]. The members, and what a
//! drop, `==`, a hash and the text do, are calls of `agl-rt`'s `heap.rs`,
//! which alone knows the shape of a node; the header is that of a tree.
//! `push` and `from` run the item's `cmp`, and a trap of a package one is
//! pending when they return: [`Fn::std`] raises it.

use super::seq::{Node, nth};
use super::slots::int;
use super::{Fn, Module, R, V, no};
use agl_ir::{Arg, Loc, OrdBy, TypeArgs, ValTy};

impl Module<'_> {
    /// The item type of `t`; `None` when it is no `Heap`.
    pub(super) fn heap(&self, t: &ValTy) -> Option<ValTy> {
        match t {
            ValTy::Named { ty, args } if self.prog.std_type("collections.Heap") == Some(*ty) => {
                args.first().cloned()
            }
            _ => None,
        }
    }
}

impl Fn<'_, '_> {
    /// `Heap.empty()`, or `Heap.from(items)`, each item retained. Its type
    /// arguments are those lowering gave the member.
    pub(super) fn heap_new(
        &mut self,
        args: &[Arg],
        targs: TypeArgs,
        loc: Loc,
        ord: Option<OrdBy>,
    ) -> R<V> {
        let made = self.m.collection("collections.Heap", targs);
        let Some((t, item)) = made.and_then(|t| self.m.heap(&t).map(|e| (t, e))) else {
            return no("a `Heap` whose item type is not known here", Some(loc));
        };
        let r = match args {
            [] => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @agl_rt_tree_new()"));
                r
            }
            [Arg::Value(x)] => {
                let Some((items, held)) = self.items_of(x, &item, loc)? else {
                    return Ok(V::never());
                };
                let d = self.heap_desc(&item, ord, loc)?;
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @agl_rt_heap_from(ptr {}, ptr {d})",
                    items.op
                ));
                self.unhold(held, true)?;
                r
            }
            _ => return no("`Heap.from` with these arguments", Some(loc)),
        };
        let ty = ValTy::Heap(Box::new(item));
        self.build(&t, None, &[V { op: r, ty }])
    }

    /// The descriptor of a heap of `item` for a call at `loc`: that of a tree
    /// of such items.
    fn heap_desc(&mut self, item: &ValTy, ord: Option<OrdBy>, loc: Loc) -> R<String> {
        self.tree_desc(&ValTy::TreeSet(Box::new(item.clone())), ord, loc)
    }

    /// `push` or `pop` on the `Heap` at the receiver's place, which is the
    /// place of its storage.
    pub(super) fn heap_write(
        &mut self,
        name: &str,
        args: &[Arg],
        loc: Loc,
        ord: Option<OrdBy>,
    ) -> R<V> {
        let item = |m: &Module<'_>, t: &ValTy| m.heap(t);
        self.queue_write(args, item, loc, |me, at, t, x| {
            let Some(item) = me.m.heap(t) else {
                return no(format!("`Heap.{name}`"), Some(loc));
            };
            let d = me.heap_desc(&item, ord, loc)?;
            match (name, x) {
                ("push", Some(x)) => {
                    let p = me.spill(x)?;
                    me.line(&format!(
                        "call void @agl_rt_heap_push(ptr {at}, ptr {d}, ptr {p})"
                    ));
                    Ok(V::unit())
                }
                ("pop", None) => {
                    let l = me.lty(&item)?;
                    let out = me.alloca(&l);
                    let ok = me.t();
                    me.line(&format!(
                        "{ok} = call i1 @agl_rt_heap_pop(ptr {at}, ptr {d}, ptr {out})"
                    ));
                    let x = me.load(item.clone(), &out)?;
                    me.option(item, &ok, &x)
                }
                _ => no(format!("`Heap.{name}`"), Some(loc)),
            }
        })
    }

    /// A member that reads `vals[0]`: nothing here allocates or compares.
    pub(super) fn heap_read(&mut self, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let Some((v, item)) = vals.first().and_then(|v| Some((v, self.m.heap(&v.ty)?))) else {
            return no(format!("`Heap.{name}`"), Some(loc));
        };
        let h = self.part(v, 0)?;
        match name {
            "len" | "is_empty" => {
                let n = self.t();
                self.line(&format!("{n} = call i64 @agl_rt_tree_len(ptr {h})"));
                if name == "len" {
                    return Ok(int(&n));
                }
                let r = self.t();
                self.line(&format!("{r} = icmp eq i64 {n}, 0"));
                Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                })
            }
            "peek" => {
                let size = self.esize(&item)?;
                let (e, ok) = (self.t(), self.t());
                self.line(&format!(
                    "{e} = call ptr @agl_rt_heap_peek(ptr {h}, i64 {size})"
                ));
                self.line(&format!("{ok} = icmp ne ptr {e}, null"));
                let option = ValTy::Named {
                    ty: self.m.prog.prelude.option,
                    args: vec![item.clone()],
                };
                self.option_when(&ok, &option, |me| {
                    let x = me.load(item, &e)?;
                    me.retain(&x)?;
                    me.build(&option, Some(0), &[x])
                })
            }
            _ => no(format!("`Heap.{name}`"), Some(loc)),
        }
    }

    /// `Heap` `v` of `item` as `string.debug` writes it: its items in the
    /// order they leave (LNK-13).
    pub(super) fn print_heap(&mut self, v: &V, item: ValTy) -> R<V> {
        let h = self.part(v, 0)?;
        let size = self.esize(&item)?;
        let l = self.t();
        self.line(&format!(
            "{l} = call ptr @agl_rt_heap_list(ptr {h}, i64 {size})"
        ));
        self.print_from(&l, item, b"Heap.from(")
    }

    /// `seq()` of `Heap` `v` of `item`, in the order the items leave
    /// (LNK-39). The `Seq` owns the storage, so a cursor, the runtime's place
    /// in it, holds no count, and nothing is copied.
    pub(super) fn over_heap(&mut self, v: V, item: ValTy) -> R<V> {
        let ty = ValTy::Heap(Box::new(item.clone()));
        let op = self.part(&v, 0)?;
        self.node_by(
            None,
            Node {
                kind: "heap",
                tys: vec![item.clone()],
                item: item.clone(),
                env: vec![V { op, ty }],
                // 24 bytes, one a level, all zero at the start.
                state: vec!["ptr".into(), "[3 x i64]".into()],
                subs: Vec::new(),
                owned: Vec::new(),
            },
            |_, env| Ok(vec![nth(env, 0)?.op, "zeroinitializer".into()]),
            move |me, s| {
                let (hp, at) = (nth(s, 0)?, nth(s, 1)?);
                let size = me.esize(&item)?;
                let (h, e, end) = (me.t(), me.t(), me.t());
                me.line(&format!("{h} = load ptr, ptr {hp}"));
                me.line(&format!(
                    "{e} = call ptr @agl_rt_heap_next(ptr {h}, i64 {size}, ptr {at})"
                ));
                me.line(&format!("{end} = icmp eq ptr {e}, null"));
                me.stop_if(&end);
                let l = me.lty(&item)?;
                let x = me.load(item, &e)?;
                me.retain(&x)?;
                me.line(&format!("store {l} {}, ptr %out", x.op));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    /// In the drop of a node of a heap of `item`, the node at `%p`: `@h<k>`
    /// is that drop.
    pub(super) fn heap_node_drop(&mut self, item: &ValTy, k: usize) -> R<()> {
        let size = self.esize(item)?;
        let release = self.release_fn(item);
        self.line(&format!(
            "call void @agl_rt_heap_visit(ptr %p, i64 {size}, ptr {release}, ptr @h{k})"
        ));
        Ok(())
    }

    /// Whether the heaps of `item` at `%a` and `%b` hold equal items in the
    /// same order (LNK-12).
    pub(super) fn heap_eq(&mut self, item: &ValTy) -> R<String> {
        let size = self.esize(item)?;
        let eq = self.eq_fn(item);
        let (a, b, q) = (self.t(), self.t(), self.t());
        self.line(&format!("{a} = load ptr, ptr %a"));
        self.line(&format!("{b} = load ptr, ptr %b"));
        self.line(&format!(
            "{q} = call i1 @agl_rt_heap_eq(ptr {a}, ptr {b}, i64 {size}, ptr {eq})"
        ));
        Ok(q)
    }

    /// Adds the `Heap` of `item` at `%a` to the hash in `%r`: its length, then
    /// each item in the order they leave.
    pub(super) fn heap_hash(&mut self, item: &ValTy) -> R<()> {
        let size = self.esize(item)?;
        let hash = self.hash_fn(item);
        let (h, acc, x) = (self.t(), self.t(), self.t());
        self.line(&format!("{h} = load ptr, ptr %a"));
        self.line(&format!("{acc} = load i64, ptr %r"));
        self.line(&format!(
            "{x} = call i64 @agl_rt_heap_hash(ptr {h}, i64 {size}, i64 {acc}, i64 %s, ptr {hash})"
        ));
        self.line(&format!("store i64 {x}, ptr %r"));
        Ok(())
    }
}
