//! `collections.SortedMap` and `SortedSet` (DOC-SPEC 13, "Linked
//! structures"; design 961): records over the tree of `tree.rs`, so layout,
//! counts, drops and `==` are the ones those have, and the members the two
//! share with `Map` and `Set` are [`Fn::tree_member`]'s. Here is what only
//! the sorted types have: how one is made, its ends, the walk over a range
//! of ranks behind `seq` and `between`, and its text.

use super::seq::{Node, nth};
use super::tree::{keyed, parts};
use super::{Fn, Module, R, V, no};
use agl_ir::{Arg, Loc, OrdBy, TypeArgs, ValTy};

/// The bounds of a `between` and the order they are searched by.
pub(super) struct Bounds {
    pub(super) low: V,
    pub(super) high: V,
    pub(super) ord: OrdBy,
}

impl Module<'_> {
    /// The type of the tree a sorted type `t` holds; `None` for any other
    /// type.
    pub(super) fn sorted(&self, t: &ValTy) -> Option<ValTy> {
        let ValTy::Named { ty, .. } = t else {
            return None;
        };
        let named = |n| self.prog.std_type(n) == Some(*ty);
        if !named("collections.SortedMap") && !named("collections.SortedSet") {
            return None;
        }
        self.fields(t, None).ok()?.first().cloned()
    }

    /// The type of the tree that record `t` is, a `Heap` or a sorted type;
    /// `None` for any other type.
    pub(super) fn tree_under(&self, t: &ValTy) -> Option<ValTy> {
        match self.heap(t) {
            Some(_) => self.fields(t, None).ok()?.first().cloned(),
            None => self.sorted(t),
        }
    }

    /// The type a member of `t` changes: `t` itself when it is laid out as
    /// a tree or a table, or the tree a sorted type holds.
    pub(super) fn tree_ty(&self, t: &ValTy) -> Option<ValTy> {
        match keyed(t) {
            Some(_) => Some(t.clone()),
            None => self.sorted(t),
        }
    }
}

impl Fn<'_, '_> {
    /// The tree in `v`, borrowed from it: `v` itself unless its type is a
    /// sorted one.
    pub(super) fn tree_in(&mut self, v: V) -> R<V> {
        match self.m.sorted(&v.ty) {
            Some(ty) => Ok(V {
                op: self.part(&v, 0)?,
                ty,
            }),
            None => Ok(v),
        }
    }

    /// `empty()`, or `from(items)`, each entry retained, of sorted type
    /// `owner`. Its type arguments are those lowering gave the member.
    pub(super) fn sorted_new(
        &mut self,
        owner: &str,
        args: &[Arg],
        targs: TypeArgs,
        loc: Loc,
        ord: Option<OrdBy>,
    ) -> R<V> {
        let made = self.m.collection(&format!("collections.{owner}"), targs);
        let tree = made.and_then(|t| self.m.sorted(&t).map(|tree| (t, tree)));
        let Some((t, tree)) = tree else {
            return no(
                format!("a `{owner}` whose types are not known here"),
                Some(loc),
            );
        };
        let r = match (args, parts(&tree)) {
            ([], _) => {
                let r = self.t();
                self.line(&format!("{r} = call ptr @agl_rt_tree_new()"));
                r
            }
            ([Arg::Value(x)], Some((e, ..))) => {
                let Some((items, held)) = self.items_of(x, &e, loc)? else {
                    return Ok(V::never());
                };
                let d = self.tree_desc(&tree, ord, loc)?;
                let r = self.t();
                self.line(&format!(
                    "{r} = call ptr @agl_rt_sorted_from(ptr {}, ptr {d})",
                    items.op
                ));
                self.unhold(held, true)?;
                r
            }
            _ => return no(format!("`{owner}.from` with these arguments"), Some(loc)),
        };
        self.build(&t, None, &[V { op: r, ty: tree }])
    }

    /// `first` or `last` of `tree`: the entry at that end, retained. It
    /// compares nothing.
    pub(super) fn tree_end(&mut self, tree: &V, last: bool) -> R<V> {
        let Some((e, ..)) = parts(&tree.ty) else {
            return no("an end of a value that is no tree", None);
        };
        let at = if last {
            let (n, i) = (self.t(), self.t());
            self.line(&format!("{n} = call i64 @agl_rt_tree_len(ptr {})", tree.op));
            self.line(&format!("{i} = sub i64 {n}, 1"));
            i
        } else {
            "0".into()
        };
        let (p, ok) = (self.t(), self.t());
        self.line(&format!(
            "{p} = call ptr @agl_rt_tree_nth(ptr {}, i64 {at})",
            tree.op
        ));
        self.line(&format!("{ok} = icmp ne ptr {p}, null"));
        let option = ValTy::Named {
            ty: self.m.prog.prelude.option,
            args: vec![e.clone()],
        };
        self.option_when(&ok, &option, |me| {
            let x = me.load(e, &p)?;
            me.retain(&x)?;
            me.build(&option, Some(0), &[x])
        })
    }

    /// The entries of `tree` by rank: every one, or those between `bounds`,
    /// which the first pull of each walk searches for (LNK-31). The `Seq`
    /// owns the tree and the bounds, so a cursor holds no count, and
    /// nothing is copied.
    pub(super) fn over_ranks(&mut self, tree: V, bounds: Option<Bounds>) -> R<V> {
        let Some((e, key, _)) = parts(&tree.ty) else {
            return no("a walk over a value that is no tree", None);
        };
        // The tree, the rank of the next entry and the one the walk ends
        // before, then the bounds. The next rank is -1 until the search.
        let mut state = vec!["ptr".into(), "i64".into(), "i64".into()];
        let tt = tree.ty.clone();
        let (kind, ord, env) = match bounds {
            None => ("ranks", None, vec![tree]),
            Some(b) => {
                let k = self.lty(&key)?;
                state.extend([k.clone(), k]);
                ("between", Some(b.ord), vec![tree, b.low, b.high])
            }
        };
        self.node_by(
            // The step searches by one order, so two orders over one
            // lowered type are two steps.
            ord,
            Node {
                kind,
                tys: vec![tt.clone()],
                item: e.clone(),
                env,
                state,
                subs: Vec::new(),
                owned: Vec::new(),
            },
            move |me, env| {
                let h = nth(env, 0)?.op;
                if ord.is_some() {
                    let (low, high) = (nth(env, 1)?.op, nth(env, 2)?.op);
                    return Ok(vec![h, "-1".into(), "0".into(), low, high]);
                }
                let n = me.t();
                me.line(&format!("{n} = call i64 @agl_rt_tree_len(ptr {h})"));
                Ok(vec![h, "0".into(), n])
            },
            move |me, s| {
                let (hp, ip, np) = (nth(s, 0)?, nth(s, 1)?, nth(s, 2)?);
                let h = me.t();
                me.line(&format!("{h} = load ptr, ptr {hp}"));
                if let Some(ord) = ord {
                    me.find_ranks(&h, &tt, ord, s)?;
                }
                let (i, n, end) = (me.t(), me.t(), me.t());
                me.line(&format!("{i} = load i64, ptr {ip}"));
                me.line(&format!("{n} = load i64, ptr {np}"));
                me.line(&format!("{end} = icmp sge i64 {i}, {n}"));
                me.stop_if(&end);
                let (p, next) = (me.t(), me.t());
                me.line(&format!(
                    "{p} = call ptr @agl_rt_tree_nth(ptr {h}, i64 {i})"
                ));
                let x = me.load(e, &p)?;
                me.retain(&x)?;
                let l = me.lty(&x.ty)?;
                me.line(&format!("store {l} {}, ptr %out", x.op));
                me.line(&format!("{next} = add i64 {i}, 1"));
                me.line(&format!("store i64 {next}, ptr {ip}"));
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    /// In the `next` of a `between` whose state fields are at `s`: the
    /// ranks of its bounds in tree `h` of type `t`, on the first pull. A
    /// trap in a `cmp` is raised here, its frames opened at the consumer's
    /// site.
    fn find_ranks(&mut self, h: &str, t: &ValTy, ord: OrdBy, s: &[String]) -> R<()> {
        let (ip, np, low, high) = (nth(s, 1)?, nth(s, 2)?, nth(s, 3)?, nth(s, 4)?);
        let (i, fresh) = (self.t(), self.t());
        let (find, walk) = (self.label("find"), self.label("walk"));
        self.line(&format!("{i} = load i64, ptr {ip}"));
        self.line(&format!("{fresh} = icmp slt i64 {i}, 0"));
        self.line(&format!("br i1 {fresh}, label %{find}, label %{walk}"));
        self.start(&find);
        let ctx = self.t();
        self.line(&format!("{ctx} = inttoptr i32 %site to ptr"));
        let d = self.tree_desc_at(t, Some(ord), &ctx)?;
        let from = self.t();
        self.line(&format!(
            "{from} = call i64 @agl_rt_sorted_between(ptr {h}, ptr {d}, ptr {low}, ptr {high}, ptr {np})"
        ));
        self.line(&format!("store i64 {from}, ptr {ip}"));
        self.reraise(V::unit(), Some(ord))?;
        self.br(&walk);
        self.start(&walk);
        Ok(())
    }

    /// Sorted value `v`, which holds a tree of type `tree`, as
    /// `string.debug` writes it: an expression that builds an equal one
    /// (LNK-34).
    pub(super) fn print_sorted(&mut self, v: &V, tree: ValTy) -> R<V> {
        let Some((e, _, value)) = parts(&tree) else {
            return no("the text of a value that is no tree", None);
        };
        let open: &[u8] = match value {
            Some(_) => b"SortedMap.from(",
            None => b"SortedSet.from(",
        };
        let tree = V {
            op: self.part(v, 0)?,
            ty: tree,
        };
        self.print_tree(&tree, e, open)
    }
}
