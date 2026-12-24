//! `collections.Heap` (DOC-SPEC 13, "Linked structures"; design 939): a
//! record over a tree that holds equal items too, so layout, counts, drops
//! and `==` are the ones trees have. The members are calls of `agl-rt`'s
//! `tree.rs`. `push` and `from` run the item's `cmp`, and a trap of a
//! package one is pending when they return: [`Fn::std`] raises it.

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
        let tree = ValTy::TreeSet(Box::new(item.clone()));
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
                let d = self.tree_desc(&tree, ord, loc)?;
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
        self.build(&t, None, &[V { op: r, ty: tree }])
    }

    /// `push` or `pop` on the `Heap` at the receiver's place, which is the
    /// place of its tree.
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
            let d = me.tree_desc(&ValTy::TreeSet(Box::new(item.clone())), ord, loc)?;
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
                let (e, ok) = (self.t(), self.t());
                self.line(&format!("{e} = call ptr @agl_rt_tree_nth(ptr {h}, i64 0)"));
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
        let tree = V {
            op: self.part(v, 0)?,
            ty: ValTy::TreeSet(Box::new(item.clone())),
        };
        self.print_tree(&tree, item, b"Heap.from(")
    }
}
