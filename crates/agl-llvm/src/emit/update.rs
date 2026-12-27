//! `update` and `update_all` on the collections that have them (DOC-SPEC 13,
//! "Changing an item in place" and "Changing every item in place"; designs
//! 999 and 1019). The body, whose last parameter alone is `mut`, gets the
//! address of the item where the collection stores it, in memory that is
//! this owner's alone by then (DOC-SPEC 10 rule 3): nothing moves, so a trap
//! leaves the item as the body left it. The address stays good for the whole
//! call: the place is lent, and a body that names the collection captured an
//! owner of its own, whose storage is another one.

use super::helper::NODE_ENTRY;
use super::list::{PlacePath, Written};
use super::slots::int;
use super::task::CALL_STRIP;
use super::{Fn, R, V, lru, no, slots, table};
use agl_ir::{Arg, IntTy, Loc, OrdBy, ValTy};

const INT: ValTy = ValTy::Int(IntTy::Int);

/// How a collection that has `update` stores its items.
enum Items {
    List,
    /// A `Map`.
    Table,
    /// A `SortedMap`, whose tree has this type.
    Tree(ValTy),
    Slots(slots::Types),
    Lru(lru::Types),
}

/// Where the look-up of a key found its item, when it did.
enum Found {
    /// The operand that says where: an index, a rank or a slot.
    At(String),
    /// The rank in a tree, and the descriptor of the tree's calls.
    Rank(String, String),
    /// The entry in a table that is this owner's alone already.
    Entry(String),
    /// Nowhere yet: a table under a shared box is searched again once its
    /// box is this owner's.
    Again,
}

impl Fn<'_, '_> {
    /// `update` on the collection at `path`, whose keys `ord` orders when a
    /// look-up compares them: `Some` of the body's result, or `None` for an
    /// index, a key or an id that is missing, which copies nothing. A `cmp`
    /// that traps in the look-up changes nothing either (TK-28).
    pub(super) fn update_item(
        &mut self,
        path: &PlacePath,
        args: &[Arg],
        loc: Loc,
        ord: Option<OrdBy>,
    ) -> R<V> {
        let refuse = || no("`update` with these arguments", Some(loc));
        let [_, Arg::Value(key), Arg::Value(body)] = args else {
            return refuse();
        };
        let Some((items, key_ty, item)) = self.items(&path.ty) else {
            return refuse();
        };
        // An argument the call made is held until the body is done.
        let mut held = Vec::new();
        let k = self.eval(key, Some(&key_ty))?;
        if matches!(k.ty, ValTy::Never) {
            return Ok(V::never());
        }
        let k = self.coerce(k, &key_ty, Some(loc))?;
        if self.made(key, &k) {
            held.push(self.hold(&k)?);
        }
        let f = self.eval(body, None)?;
        if matches!(f.ty, ValTy::Never) {
            self.unhold_all(held, false)?;
            return Ok(V::never());
        }
        let ValTy::Fn(_, ret) = &f.ty else {
            return refuse();
        };
        let ret = (**ret).clone();
        if self.made(body, &f) {
            held.push(self.hold(&f)?);
        }

        // The place is walked once the arguments are made (BK-77), and
        // what it passes through or holds is made this owner's alone only
        // when the item is there.
        let (ok, found) = self.look_up(path, &items, &k, loc, ord)?;
        let rl = self.lty(&ret)?;
        let out = self.alloca(&rl);
        let (hit, join) = (self.label("update"), self.label("updated"));
        self.line(&format!("br i1 {ok}, label %{hit}, label %{join}"));
        self.start(&hit);
        let (slot, last) = self.place_at(path);
        let (at, holder) = self.own_item(&slot, &path.ty, &items, &found, &k, loc)?;
        // Marked now, storage under a marked box marks what the body stores
        // in it, on a trap too (GT-7).
        self.mark_place(last.as_deref(), &slot, &path.ty);
        let x = V {
            op: at.clone(),
            ty: item.clone(),
        };
        let written = [Written {
            at,
            last: Some(holder),
            ty: item,
        }];
        let site = self.site(loc);
        let r = self.apply_given(&f, &[x], &[], &written, &site, Some(loc))?;
        if !matches!(r.ty, ValTy::Never) {
            self.mark_places(&written, true);
            self.line(&format!("store {rl} {}, ptr {out}", r.op));
        }
        self.br(&join);
        self.start(&join);
        self.unhold_all(held, true)?;
        let r = self.load(ret.clone(), &out)?;
        self.option(ret, &ok, &r)
    }

    /// `update_all` on the `List` or `Map` at `path`: the body run on each
    /// item, first to last, or on each key and value in walk order. An empty
    /// collection copies nothing, nor the boxes on the way to it.
    ///
    /// The items stay in their storage and each is marked as its call ends,
    /// so a trap in the body, or a raise at the loop's preemption check,
    /// leaves nothing to put back: all that is held is a body made for the
    /// call, which a landing pad knows of.
    pub(super) fn update_all(&mut self, path: &PlacePath, args: &[Arg], loc: Loc) -> R<V> {
        let [_, Arg::Value(body)] = args else {
            return no("`update_all` with these arguments", Some(loc));
        };
        let f = self.eval(body, None)?;
        if matches!(f.ty, ValTy::Never) {
            return Ok(V::never());
        }
        let held = match self.made(body, &f) {
            true => self.hold(&f)?,
            false => None,
        };

        let read = self.place_read(path);
        let (c, some) = (self.t(), self.t());
        self.line(&format!("{c} = load ptr, ptr {read}"));
        let n = match &path.ty {
            ValTy::List(_) => self.list_len(&c),
            _ => {
                let n = self.t();
                self.line(&format!("{n} = call i64 @agl_rt_table_len(ptr {c})"));
                n
            }
        };
        self.line(&format!("{some} = icmp sgt i64 {n}, 0"));
        let (all, done) = (self.label("updateall"), self.label("allupdated"));
        self.line(&format!("br i1 {some}, label %{all}, label %{done}"));
        self.start(&all);
        let (slot, last) = self.place_at(path);
        let site = self.site(loc);
        match &path.ty {
            ValTy::List(e) => {
                let l = self.unique(&slot, e, None)?;
                self.mark_place(last.as_deref(), &slot, &path.ty);
                let strip = self.strip_open(CALL_STRIP);
                self.each(&l, e, None, |me, _, i, _| {
                    me.strip_pass(&strip)?;
                    let item = V {
                        op: me.elem_ptr_of(&l, e, i)?,
                        ty: (**e).clone(),
                    };
                    me.change(&f, &[item], &l, &site, loc)
                })?;
            }
            t @ ValTy::Map(k, v) => {
                let d = (self.table_desc(t)).map_err(|e| super::located(e, loc))?;
                let h = self.t();
                self.line(&format!(
                    "{h} = call ptr @agl_rt_table_unique(ptr {slot}, ptr {d})"
                ));
                self.mark_place(last.as_deref(), &slot, t);
                let strip = self.strip_open(CALL_STRIP);
                let entry = ValTy::Tuple(vec![(**k).clone(), (**v).clone()]);
                let end = self.label("tend");
                let (next, e) = self.table_step(&h, &entry, &end)?;
                self.strip_pass(&strip)?;
                // The body borrows the key from the table, which keeps it.
                let key = self.load((**k).clone(), &e)?;
                let value = V {
                    op: self.value_in(&e, t)?,
                    ty: (**v).clone(),
                };
                self.change(&f, &[key, value], &h, &site, loc)?;
                self.br(&next);
                self.start(&end);
            }
            _ => return no("`update_all` of this collection", Some(loc)),
        }
        self.br(&done);
        self.start(&done);
        self.unhold(held, true)?;
        Ok(V::unit())
    }

    /// Calls `f`, a body of `update_all`, on `args`, the last of them the
    /// address of an item in the counted object `holder`, which is this
    /// owner's alone. What the body stored is marked if `holder` is (GT-7).
    fn change(&mut self, f: &V, args: &[V], holder: &str, site: &str, loc: Loc) -> R<()> {
        let written: Vec<Written> = (args.last().into_iter())
            .map(|item| Written {
                at: item.op.clone(),
                last: Some(holder.to_string()),
                ty: item.ty.clone(),
            })
            .collect();
        let r = self.apply_given(f, args, &[], &written, site, Some(loc))?;
        self.mark_places(&written, !matches!(r.ty, ValTy::Never));
        Ok(())
    }

    /// How a collection of type `t` stores its items, and the types of what
    /// names one and of the item; `None` for a type that has no `update`.
    fn items(&self, t: &ValTy) -> Option<(Items, ValTy, ValTy)> {
        match t {
            ValTy::List(e) => return Some((Items::List, INT, (**e).clone())),
            ValTy::Map(k, v) => return Some((Items::Table, (**k).clone(), (**v).clone())),
            _ => {}
        }
        if let Some(ts) = self.m.slots(t) {
            let (id, item) = (ts.id.clone(), ts.item.clone());
            return Some((Items::Slots(ts), id, item));
        }
        if let Some(ts) = self.m.lru(t) {
            let (key, value) = (ts.key.clone(), ts.value.clone());
            return Some((Items::Lru(ts), key, value));
        }
        let tree = self.m.sorted(t)?;
        let ValTy::TreeMap(k, v) = &tree else {
            return None;
        };
        let (key, value) = ((**k).clone(), (**v).clone());
        Some((Items::Tree(tree), key, value))
    }

    /// Whether the collection at `path` has an item for `k`, and where.
    /// Nothing is copied yet, but a table no box holds, on a hit.
    fn look_up(
        &mut self,
        path: &PlacePath,
        items: &Items,
        k: &V,
        loc: Loc,
        ord: Option<OrdBy>,
    ) -> R<(String, Found)> {
        let read = self.place_read(path);
        let load = |me: &mut Self| {
            let p = me.t();
            me.line(&format!("{p} = load ptr, ptr {read}"));
            p
        };
        match items {
            Items::List => {
                let l = load(self);
                let n = self.list_len(&l);
                Ok((self.in_range(&k.op, &n), Found::At(k.op.clone())))
            }
            Items::Table => {
                let (entry, found) = if path.boxed() {
                    let h = load(self);
                    (self.entry("get", &h, &path.ty, k, loc)?, Found::Again)
                } else {
                    let e = self.entry("at", &read, &path.ty, k, loc)?;
                    (e.clone(), Found::Entry(e))
                };
                let ok = self.t();
                self.line(&format!("{ok} = icmp ne ptr {entry}, null"));
                Ok((ok, found))
            }
            Items::Tree(t) => {
                let d = self.tree_desc(t, ord, loc)?;
                let kp = self.spill(k)?;
                let h = load(self);
                let rank = self.t();
                self.line(&format!(
                    "{rank} = call i64 @agl_rt_tree_rank(ptr {h}, ptr {d}, ptr {kp})"
                ));
                // The body must not run after a trap.
                let rank = self.reraise(int(&rank), ord)?.op;
                Ok((self.is_slot(&rank), Found::Rank(rank, d)))
            }
            Items::Slots(ts) => {
                let l = load(self);
                let (ok, slot) = self.live(&l, ts, k)?;
                Ok((ok, Found::At(slot)))
            }
            Items::Lru(ts) => {
                let c = self.load(path.ty.clone(), &read)?;
                let (slot, _) = self.lru_find(&c, ts, k)?;
                Ok((self.is_slot(&slot), Found::At(slot)))
            }
        }
    }

    /// The address of the item `found` in the collection of type `t` in
    /// `slot`, all on the way to it made this owner's alone first, and the
    /// counted object it is stored in.
    fn own_item(
        &mut self,
        slot: &str,
        t: &ValTy,
        items: &Items,
        found: &Found,
        k: &V,
        loc: Loc,
    ) -> R<(String, String)> {
        match (items, found) {
            (Items::List, Found::At(i)) => {
                let ValTy::List(e) = t else {
                    return no("`update` of a value that is no list", Some(loc));
                };
                let l = self.unique(slot, e, None)?;
                Ok((self.elem_ptr_of(&l, e, i)?, l))
            }
            (Items::Slots(ts), Found::At(i)) => self.slots_own(slot, ts, i),
            (Items::Lru(ts), Found::At(i)) => self.lru_own(slot, ts, i),
            (Items::Tree(tree), Found::Rank(i, d)) => {
                let (n, e) = (self.t(), self.t());
                self.line(&format!(
                    "{n} = call ptr @agl_rt_tree_at(ptr {slot}, ptr {d}, i64 {i})"
                ));
                self.line(&format!(
                    "{e} = getelementptr i8, ptr {n}, i64 {NODE_ENTRY}"
                ));
                Ok((self.value_in(&e, tree)?, n))
            }
            (Items::Table, _) => {
                let e = match found {
                    Found::Entry(e) => e.clone(),
                    _ => self.entry("at", slot, t, k, loc)?,
                };
                let h = self.t();
                self.line(&format!("{h} = load ptr, ptr {slot}"));
                Ok((self.value_in(&e, t)?, h))
            }
            _ => no("`update` of this collection", Some(loc)),
        }
    }

    /// The address of the value in the entry at `e` of map type `t`.
    fn value_in(&mut self, e: &str, t: &ValTy) -> R<String> {
        let Some((entry, ..)) = super::tree::keyed(t) else {
            return no("an entry of a value that is no map", None);
        };
        let el = self.lty(&entry)?;
        let at = self.t();
        self.line(&format!("{at} = getelementptr {el}, ptr {e}, i32 0, i32 1"));
        Ok(at)
    }

    /// The address of what the `Some` at `p` holds, an `Option` of type
    /// `option` in the buffer `l`, which has one owner, and the counted
    /// object it is stored in: `l`, or the box a payload that reaches
    /// `Option` has (BK-12). A box is made this owner's alone first: a copy
    /// of the buffer shares it, and so does an item handed out.
    pub(super) fn some_at(&mut self, l: &str, p: &str, option: &ValTy) -> R<(String, String)> {
        let refuse = || no("an item that is no `Option`", None);
        let ValTy::Named { ty: decl, .. } = option else {
            return refuse();
        };
        let (_, variants) = self.parts(p, option, false)?;
        let Some((field, t)) = variants.first().and_then(|fs| fs.first()).cloned() else {
            return refuse();
        };
        if !self.m.boxed(*decl, &t) {
            return Ok((field, l.to_string()));
        }
        let size = self.m.layout(&t, 0)?.1;
        let fns = self.box_copy_fns(&t);
        self.line(&format!(
            "call void @agl_rt_box_unique(ptr {field}, i64 {size}, {fns})"
        ));
        let (b, at) = (self.t(), self.t());
        self.line(&format!("{b} = load ptr, ptr {field}"));
        self.line(&format!("{at} = getelementptr i8, ptr {b}, i64 8"));
        Ok((at, b))
    }

    /// The entry of key `k` in a table of type `t`, or null: `get` of the
    /// table `of`, or `at` of the table in the slot `of`, which is made
    /// this owner's alone when the entry is there.
    fn entry(&mut self, call: &str, of: &str, t: &ValTy, k: &V, loc: Loc) -> R<String> {
        if table::parts(t).is_none() {
            return no("`update` of a value that is no table", Some(loc));
        }
        let d = (self.table_desc(t)).map_err(|e| super::located(e, loc))?;
        let kp = self.spill(k)?;
        let e = self.t();
        self.line(&format!(
            "{e} = call ptr @agl_rt_table_{call}(ptr {of}, ptr {d}, ptr {kp})"
        ));
        Ok(e)
    }
}
