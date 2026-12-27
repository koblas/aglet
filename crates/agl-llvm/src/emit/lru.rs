//! `collections.Lru` (DOC-SPEC 13, "Linked structures"; design 939): a
//! record over a list of entries and a tree of `Int`s, so layout, counts
//! and drops are every record's. `agl-rt`'s `lru.rs` finds an entry by the
//! hash and the `==` of its key and keeps the chains; the members here read
//! and write the item in it, the `Option` of a key and a value, of whose
//! layout `agl-rt` knows nothing. A stored key or value is owned, and one
//! handed out is retained (BK-15).

use super::helper::Helper;
use super::seq::{Node, nth};
use super::slots::int;
use super::{Fn, Held, Module, R, V, no};
use agl_ir::{Arg, IntTy, Loc, TypeArgs, ValTy};

const INT: ValTy = ValTy::Int(IntTy::Int);

/// The end of a chain of entries.
const END: &str = "-1";

/// Where an `Lru` record holds each part this file reads.
const ENTRIES: usize = 0;
const INDEX: usize = 1;
const FIRST: usize = 2;
const LEN: usize = 5;
const CAPACITY: usize = 6;
const SEED: usize = 7;

/// Where an entry holds each part this file reads.
const NEXT: usize = 3;
const ITEM: usize = 4;

/// The types in an `Lru<K, V>`.
pub(super) struct Types {
    pub(super) key: ValTy,
    pub(super) value: ValTy,
    /// `Option<(K, V)>`, as an entry holds its item.
    option: ValTy,
    /// `(hash, same, prev, next, item)`.
    entry: ValTy,
}

impl Types {
    /// `(K, V)`.
    fn pair(&self) -> ValTy {
        ValTy::Tuple(vec![self.key.clone(), self.value.clone()])
    }
}

impl Module<'_> {
    /// The types in `t`; `None` when it is no `Lru`.
    pub(super) fn lru(&self, t: &ValTy) -> Option<Types> {
        let ValTy::Named { ty, args } = t else {
            return None;
        };
        if self.prog.std_type("collections.Lru") != Some(*ty) {
            return None;
        }
        let ValTy::List(entry) = self.fields(t, None).ok()?.into_iter().nth(ENTRIES)? else {
            return None;
        };
        let option = match &*entry {
            ValTy::Tuple(ts) => ts.get(ITEM)?.clone(),
            _ => return None,
        };
        let [key, value] = args.as_slice() else {
            return None;
        };
        Some(Types {
            key: key.clone(),
            value: value.clone(),
            option,
            entry: *entry,
        })
    }
}

impl Fn<'_, '_> {
    /// Any member of `Lru`; `targs` are the type arguments lowering gave
    /// `sized`.
    pub(super) fn lru_member(
        &mut self,
        name: &str,
        args: &[Arg],
        targs: TypeArgs,
        loc: Loc,
    ) -> R<V> {
        match args {
            [Arg::Value(n)] if name == "sized" => self.lru_sized(n, targs, loc),
            [Arg::Value(c), rest @ ..] => self.lru_read(name, c, rest, loc),
            [Arg::Mut(_), ..] => self.lru_write(name, args, loc),
            _ => no(format!("`Lru.{name}`"), Some(loc)),
        }
    }

    /// `Lru.sized(capacity)`: empty, with no storage reserved.
    fn lru_sized(&mut self, capacity: &agl_ir::Expr, targs: TypeArgs, loc: Loc) -> R<V> {
        let made = self.m.collection("collections.Lru", targs);
        let Some((t, ts)) = made.and_then(|t| self.m.lru(&t).map(|ts| (t, ts))) else {
            return no("an `Lru` whose types are not known here", Some(loc));
        };
        let n = self.eval(capacity, Some(&INT))?;
        if matches!(n.ty, ValTy::Never) {
            return Ok(V::never());
        }
        let n = self.coerce(n, &INT, Some(loc))?;
        let entries = V {
            op: self.new_list(&ts.entry, "0")?,
            ty: ValTy::List(Box::new(ts.entry)),
        };
        let index = self.t();
        self.line(&format!("{index} = call ptr @agl_rt_tree_new()"));
        let index = V {
            op: index,
            ty: ValTy::TreeMap(Box::new(INT), Box::new(INT)),
        };
        let [first, last, free, len] = [END, END, END, "0"].map(int);
        let seed = self.t();
        self.line(&format!("{seed} = call i64 @agl_rt_seed()"));
        let seed = int(&seed);
        self.build(&t, None, &[entries, index, first, last, free, len, n, seed])
    }

    /// A member that reads `recv`: nothing here allocates. A receiver or a
    /// key made for the call is released after it.
    fn lru_read(&mut self, name: &str, recv: &agl_ir::Expr, rest: &[Arg], loc: Loc) -> R<V> {
        let refuse = || no(format!("`Lru.{name}`"), Some(loc));
        let c = self.eval(recv, None)?;
        if matches!(c.ty, ValTy::Never) {
            return Ok(V::never());
        }
        let Some(ts) = self.m.lru(&c.ty) else {
            return refuse();
        };
        let mut held = Vec::new();
        if self.made(recv, &c) {
            held.push(self.hold(&c)?);
        }
        let r = match (name, rest) {
            ("len", []) => int(&self.part(&c, LEN)?),
            ("has" | "peek", [Arg::Value(k)]) => {
                let Some(k) = self.lru_key(k, &ts, &mut held, loc)? else {
                    self.unhold_all(held, false)?;
                    return Ok(V::never());
                };
                let (slot, _) = self.lru_find(&c, &ts, &k)?;
                let op = self.is_slot(&slot);
                if name == "has" {
                    V {
                        op,
                        ty: ValTy::Bool,
                    }
                } else {
                    let l = self.part(&c, ENTRIES)?;
                    let option = self.option_of(&ts.value);
                    self.option_when(&op, &option, |me| me.value_at(&l, &ts, &slot))?
                }
            }
            _ => return refuse(),
        };
        self.unhold_all(held, true)?;
        Ok(r)
    }

    /// The key expression `x` gives, which the member only reads: held in
    /// `held` when `x` made it. `None` when `x` never gives one.
    fn lru_key(
        &mut self,
        x: &agl_ir::Expr,
        ts: &Types,
        held: &mut Vec<Option<Held>>,
        loc: Loc,
    ) -> R<Option<V>> {
        let k = self.eval(x, Some(&ts.key))?;
        if matches!(k.ty, ValTy::Never) {
            return Ok(None);
        }
        let k = self.coerce(k, &ts.key, Some(loc))?;
        if self.made(x, &k) {
            held.push(self.hold(&k)?);
        }
        Ok(Some(k))
    }

    /// A member that changes the `Lru` at the receiver's place: the
    /// arguments are evaluated before the place is walked (BK-77), and the
    /// place is marked after the write (GT-7).
    fn lru_write(&mut self, name: &str, args: &[Arg], loc: Loc) -> R<V> {
        let refuse = || no(format!("`Lru.{name}`"), Some(loc));
        let Some((recv, rest)) = args.split_first() else {
            return refuse();
        };
        let path = self.mut_path(recv, loc)?;
        if name == "update" {
            return self.update_item(&path, args, loc, None);
        }
        let t = path.ty.clone();
        let Some(ts) = self.m.lru(&t) else {
            return refuse();
        };
        let mut held = Vec::new();
        let mut vals = Vec::new();
        for (a, want) in rest.iter().zip([&ts.key, &ts.value]) {
            let Arg::Value(x) = a else {
                return refuse();
            };
            let v = if name == "insert" {
                // The `Lru` takes both.
                let v = self.eval(x, Some(want))?;
                if matches!(v.ty, ValTy::Never) {
                    None
                } else {
                    let v = self.coerce(v, want, Some(loc))?;
                    let v = self.own(x, v)?;
                    held.push(self.hold(&v)?);
                    Some(v)
                }
            } else {
                self.lru_key(x, &ts, &mut held, loc)?
            };
            let Some(v) = v else {
                self.unhold_all(held, false)?;
                return Ok(V::never());
            };
            vals.push(v);
        }
        let (at, last) = self.place_at(&path);
        let c = self.load(t.clone(), &at)?;
        let r = match (name, vals.as_slice()) {
            ("get", [k]) => self.lru_get(&at, &c, &ts, k),
            ("insert", [k, v]) => self.lru_insert(&at, &c, &ts, k, v),
            ("remove", [k]) => self.lru_remove(&at, &c, &ts, k),
            _ => refuse(),
        }?;
        self.mark_place(last.as_deref(), &at, &t);
        self.unhold_all(held, name != "insert")?;
        Ok(r)
    }

    /// Moves the entry of `k` to the end of the order, and gives its value.
    fn lru_get(&mut self, at: &str, c: &V, ts: &Types, k: &V) -> R<V> {
        let (slot, _) = self.lru_find(c, ts, k)?;
        let ok = self.is_slot(&slot);
        let option = self.option_of(&ts.value);
        self.option_when(&ok, &option, |me| {
            me.touch(at, ts, &slot)?;
            let l = me.t();
            me.line(&format!("{l} = load ptr, ptr {at}"));
            me.value_at(&l, ts, &slot)
        })
    }

    /// Stores `k` and `v`, both owned. A key it holds stays, its value
    /// replaced and `k` released (LNK-19); a new one takes the place of the
    /// entry used longest ago when there is no room, and that is given.
    fn lru_insert(&mut self, at: &str, c: &V, ts: &Types, k: &V, v: &V) -> R<V> {
        let (slot, hash) = self.lru_find(c, ts, k)?;
        let ok = self.is_slot(&slot);
        let none = self.build(&ts.option, Some(1), &[])?;
        let out = self.spill(&none)?;
        let (held, new, end) = (self.label("held"), self.label("new"), self.label("put"));
        self.line(&format!("br i1 {ok}, label %{held}, label %{new}"));

        self.start(&held);
        let l = self.unique(at, &ts.entry, None)?;
        self.touch(at, ts, &slot)?;
        let p = self.used_part(&l, ts, &slot, ITEM)?;
        let old = self.load(ts.option.clone(), &p)?;
        let stored = self.payload(&old, 0)?;
        let stored = V {
            op: self.part(&stored, 0)?,
            ty: ts.key.clone(),
        };
        self.retain(&stored)?;
        self.put_pair(&l, ts, &slot, &stored, v)?;
        self.release(&old)?;
        self.release(k)?;
        self.br(&end);

        self.start(&new);
        let (len, capacity) = (self.part(c, LEN)?, self.part(c, CAPACITY)?);
        let full = self.t();
        self.line(&format!("{full} = icmp sge i64 {len}, {capacity}"));
        let (drop, add) = (self.label("full"), self.label("room"));
        self.line(&format!("br i1 {full}, label %{drop}, label %{add}"));
        self.start(&drop);
        let first = self.part(c, FIRST)?;
        let gone = self.take_out(at, ts, &first)?;
        let ol = self.lty(&ts.option)?;
        self.line(&format!("store {ol} {}, ptr {out}", gone.op));
        self.br(&add);
        self.start(&add);
        let es = self.esize(&ts.entry)?;
        let r = self.retain_fn(&ts.entry);
        let slot = self.t();
        self.line(&format!(
            "{slot} = call i64 @agl_rt_lru_add(ptr {at}, i64 {es}, i64 {hash}, ptr {r})"
        ));
        let l = self.t();
        self.line(&format!("{l} = load ptr, ptr {at}"));
        self.put_pair(&l, ts, &slot, k, v)?;
        self.br(&end);

        self.start(&end);
        self.load(ts.option.clone(), &out)
    }

    /// Takes the entry of `k` out, and gives its value.
    fn lru_remove(&mut self, at: &str, c: &V, ts: &Types, k: &V) -> R<V> {
        let (slot, _) = self.lru_find(c, ts, k)?;
        let ok = self.is_slot(&slot);
        let option = self.option_of(&ts.value);
        self.option_when(&ok, &option, |me| {
            let gone = me.take_out(at, ts, &slot)?;
            let some = me.value_of(&gone, ts)?;
            me.release(&gone)?;
            Ok(some)
        })
    }

    /// Makes the entry of `slot` of the `Lru` at `at` the one used last, and
    /// gives the address of its value and the object that is stored in, both
    /// this owner's alone.
    pub(super) fn lru_own(&mut self, at: &str, ts: &Types, slot: &str) -> R<(String, String)> {
        self.touch(at, ts, slot)?;
        // The entry used last already is not touched, so not yet copied.
        let l = self.unique(at, &ts.entry, None)?;
        let p = self.used_part(&l, ts, slot, ITEM)?;
        // An item in a box is the pair whole, its key too.
        let (pair, holder) = self.some_at(&l, &p, &ts.option)?;
        let pl = self.lty(&ts.pair())?;
        let v = self.t();
        self.line(&format!(
            "{v} = getelementptr {pl}, ptr {pair}, i32 0, i32 1"
        ));
        Ok((v, holder))
    }

    /// The slot of the entry of `c` whose key equals `k`, or -1, and the
    /// hash of `k`.
    pub(super) fn lru_find(&mut self, c: &V, ts: &Types, k: &V) -> R<(String, String)> {
        let kp = self.spill(k)?;
        let seed = self.part(c, SEED)?;
        let hash = self.hash_at(&kp, &ts.key, &seed)?;
        let (l, index) = (self.part(c, ENTRIES)?, self.part(c, INDEX)?);
        let es = self.esize(&ts.entry)?;
        let eq = self.m.helper(Helper::SameKey, &ts.entry);
        let slot = self.t();
        self.line(&format!(
            "{slot} = call i64 @agl_rt_lru_find(ptr {l}, ptr {index}, i64 {es}, i64 {hash}, ptr {kp}, ptr {eq})"
        ));
        Ok((slot, hash))
    }

    /// Whether `slot` is one of an entry.
    pub(super) fn is_slot(&mut self, slot: &str) -> String {
        let ok = self.t();
        self.line(&format!("{ok} = icmp sge i64 {slot}, 0"));
        ok
    }

    /// Makes the entry of `slot` the one used last.
    fn touch(&mut self, at: &str, ts: &Types, slot: &str) -> R<()> {
        let es = self.esize(&ts.entry)?;
        let r = self.retain_fn(&ts.entry);
        self.line(&format!(
            "call void @agl_rt_lru_touch(ptr {at}, i64 {es}, i64 {slot}, ptr {r})"
        ));
        Ok(())
    }

    /// Takes the live entry of `slot` out of the `Lru` at `at`, and gives
    /// its item, moved.
    fn take_out(&mut self, at: &str, ts: &Types, slot: &str) -> R<V> {
        let l = self.unique(at, &ts.entry, None)?;
        let p = self.used_part(&l, ts, slot, ITEM)?;
        let old = self.load(ts.option.clone(), &p)?;
        let none = self.build(&ts.option, Some(1), &[])?;
        let ol = self.lty(&ts.option)?;
        self.line(&format!("store {ol} {}, ptr {p}", none.op));
        let es = self.esize(&ts.entry)?;
        self.line(&format!(
            "call void @agl_rt_lru_unlink(ptr {at}, i64 {es}, i64 {slot})"
        ));
        Ok(old)
    }

    /// Stores `k` and `v` as the item of the entry of `slot` in `l`, which
    /// has one owner; what was there is the caller's.
    fn put_pair(&mut self, l: &str, ts: &Types, slot: &str, k: &V, v: &V) -> R<()> {
        let pair = self.tuple(&[k.clone(), v.clone()])?;
        let some = self.build(&ts.option, Some(0), &[pair])?;
        let p = self.used_part(l, ts, slot, ITEM)?;
        let ol = self.lty(&ts.option)?;
        self.line(&format!("store {ol} {}, ptr {p}", some.op));
        self.mark_into(l, &p, &ts.option);
        Ok(())
    }

    /// The value of the live entry of `slot` in `l`, retained, as `Some`.
    fn value_at(&mut self, l: &str, ts: &Types, slot: &str) -> R<V> {
        let p = self.used_part(l, ts, slot, ITEM)?;
        let item = self.load(ts.option.clone(), &p)?;
        self.value_of(&item, ts)
    }

    /// The value in `item`, a key and a value as `Some`, retained, as
    /// `Some`.
    fn value_of(&mut self, item: &V, ts: &Types) -> R<V> {
        let pair = self.payload(item, 0)?;
        let v = V {
            op: self.part(&pair, 1)?,
            ty: ts.value.clone(),
        };
        self.retain(&v)?;
        let option = self.option_of(&ts.value);
        self.build(&option, Some(0), &[v])
    }

    /// `Option<t>`.
    fn option_of(&self, t: &ValTy) -> ValTy {
        ValTy::Named {
            ty: self.m.prog.prelude.option,
            args: vec![t.clone()],
        }
    }

    /// The address of part `i` of the entry of `slot` in `l`.
    fn used_part(&mut self, l: &str, ts: &Types, slot: &str, i: usize) -> R<String> {
        let e = self.elem_ptr_of(l, &ts.entry, slot)?;
        let el = self.lty(&ts.entry)?;
        let p = self.t();
        self.line(&format!(
            "{p} = getelementptr {el}, ptr {e}, i32 0, i32 {i}"
        ));
        Ok(p)
    }

    /// The body of the helper that compares the key of the live entry, of
    /// type `t`, at `%a` with the one at `%b`: the answer in `%r`. The item
    /// of the entry may be boxed, so `agl-rt` cannot reach the key.
    pub(super) fn same_key_body(&mut self, t: &ValTy) -> R<()> {
        let refuse = || no("the key of an entry that is no `Lru`'s", None);
        let (_, parts) = self.parts("%a", t, true)?;
        let Some((item, option)) = parts.first().and_then(|ps| ps.get(ITEM)).cloned() else {
            return refuse();
        };
        let (_, variants) = self.parts(&item, &option, true)?;
        let Some((pair, pt)) = variants.first().and_then(|ps| ps.first()).cloned() else {
            return refuse();
        };
        let (_, kv) = self.parts(&pair, &pt, true)?;
        let Some((key, kt)) = kv.first().and_then(|ps| ps.first()).cloned() else {
            return refuse();
        };
        let q = self.eq_at(&key, "%b", &kt)?;
        self.line(&format!("store i1 {q}, ptr %r"));
        Ok(())
    }

    /// Emits a loop over the entries of `c` from the one used longest ago,
    /// calling `body` with the address of each one's item.
    fn each_used(
        &mut self,
        c: &V,
        ts: &Types,
        body: impl FnOnce(&mut Self, &str) -> R<()>,
    ) -> R<()> {
        let (l, first) = (self.part(c, ENTRIES)?, self.part(c, FIRST)?);
        let at = self.alloca("i64");
        self.line(&format!("store i64 {first}, ptr {at}"));
        let (head, inner, end) = (self.label("used"), self.label("ubody"), self.label("uend"));
        self.br(&head);
        self.start(&head);
        let slot = self.t();
        self.line(&format!("{slot} = load i64, ptr {at}"));
        let more = self.is_slot(&slot);
        self.line(&format!("br i1 {more}, label %{inner}, label %{end}"));
        self.start(&inner);
        let p = self.used_part(&l, ts, &slot, ITEM)?;
        body(self, &p)?;
        self.follow(&l, ts, &slot, &at)?;
        self.br(&head);
        self.start(&end);
        Ok(())
    }

    /// Puts the slot after `slot` in the order of the entries `l` in `at`.
    fn follow(&mut self, l: &str, ts: &Types, slot: &str, at: &str) -> R<()> {
        let p = self.used_part(l, ts, slot, NEXT)?;
        let next = self.load(INT, &p)?;
        self.line(&format!("store i64 {}, ptr {at}", next.op));
        Ok(())
    }

    /// `seq()` of `Lru` `c`: its entries from the one used longest ago. The
    /// `Seq` owns the value, so a cursor holds no count, and nothing is
    /// copied.
    pub(super) fn over_lru(&mut self, c: V, ts: Types) -> R<V> {
        let pair = ts.pair();
        self.node_by(
            None,
            Node {
                kind: "lru",
                tys: vec![pair.clone()],
                item: pair,
                env: vec![c],
                // The entries, and the slot of the next one.
                state: vec!["ptr".into(), "i64".into()],
                subs: Vec::new(),
                owned: Vec::new(),
            },
            |me, env| {
                let c = nth(env, 0)?;
                Ok(vec![me.part(&c, ENTRIES)?, me.part(&c, FIRST)?])
            },
            move |me, s| {
                let (lp, at) = (nth(s, 0)?, nth(s, 1)?);
                let (l, slot, end) = (me.t(), me.t(), me.t());
                me.line(&format!("{l} = load ptr, ptr {lp}"));
                me.line(&format!("{slot} = load i64, ptr {at}"));
                me.line(&format!("{end} = icmp slt i64 {slot}, 0"));
                me.stop_if(&end);
                let p = me.used_part(&l, &ts, &slot, ITEM)?;
                let item = me.load(ts.option.clone(), &p)?;
                let x = me.payload(&item, 0)?;
                me.retain(&x)?;
                let xl = me.lty(&x.ty)?;
                me.line(&format!("store {xl} {}, ptr %out", x.op));
                me.follow(&l, &ts, &slot, &at)?;
                me.line("ret i1 1");
                Ok(())
            },
        )
    }

    /// The body of the `==` helper of an `Lru`: `%a` and `%b` have one
    /// capacity, and equal entries in one order of use, wherever they hold
    /// them (LNK-21). Stores the answer in `%r`, false until here, and ends
    /// the block.
    pub(super) fn lru_eq(&mut self, t: &ValTy, ts: &Types, done: &str) -> R<()> {
        let (a, b) = (self.load(t.clone(), "%a")?, self.load(t.clone(), "%b")?);
        for part in [CAPACITY, LEN] {
            let (x, y) = (self.part(&a, part)?, self.part(&b, part)?);
            let (same, go) = (self.t(), self.label("eqused"));
            self.line(&format!("{same} = icmp eq i64 {x}, {y}"));
            self.line(&format!("br i1 {same}, label %{go}, label %{done}"));
            self.start(&go);
        }
        let (l, first) = (self.part(&b, ENTRIES)?, self.part(&b, FIRST)?);
        let at = self.alloca("i64");
        self.line(&format!("store i64 {first}, ptr {at}"));
        self.each_used(&a, ts, |me, pa| {
            let slot = me.load(INT, &at)?.op;
            let pb = me.used_part(&l, ts, &slot, ITEM)?;
            let q = me.eq_at(pa, &pb, &ts.option)?;
            let more = me.label("eqmore");
            me.line(&format!("br i1 {q}, label %{more}, label %{done}"));
            me.start(&more);
            me.follow(&l, ts, &slot, &at)
        })?;
        self.line("store i1 true, ptr %r");
        self.br(done);
        Ok(())
    }

    /// The body of the hash helper of an `Lru`, over what [`Fn::lru_eq`]
    /// compares.
    pub(super) fn lru_hash(&mut self, t: &ValTy, ts: &Types) -> R<()> {
        let a = self.load(t.clone(), "%a")?;
        for part in [CAPACITY, LEN] {
            let n = self.part(&a, part)?;
            self.mix(&n);
        }
        self.each_used(&a, ts, |me, p| {
            let (_, some) = me.parts(p, &ts.option, true)?;
            let Some((pair, pt)) = some.first().and_then(|ps| ps.first()).cloned() else {
                return no("the hash of an `Lru` with no items", None);
            };
            let (_, kv) = me.parts(&pair, &pt, true)?;
            for (at, t) in kv.first().into_iter().flatten() {
                me.mix_at(at, t)?;
            }
            Ok(())
        })
    }

    /// `Lru` `c` as `string.debug` writes it: its capacity, and its entries
    /// from the one used longest ago (LNK-22).
    pub(super) fn print_lru(&mut self, c: &V, ts: &Types) -> R<V> {
        let (n, capacity) = (self.part(c, LEN)?, self.part(c, CAPACITY)?);
        let pair = ts.pair();
        // Bit copies of the pairs, which the entries still own.
        let l = self.new_list(&pair, &n)?;
        let k = self.alloca("i64");
        self.line(&format!("store i64 0, ptr {k}"));
        self.each_used(c, ts, |me, p| {
            let item = me.load(ts.option.clone(), p)?;
            let x = me.payload(&item, 0)?;
            let i = me.load(INT, &k)?.op;
            me.put(&l, &pair, &i, &x)?;
            let next = me.t();
            me.line(&format!("{next} = add i64 {i}, 1"));
            me.line(&format!("store i64 {next}, ptr {k}"));
            Ok(())
        })?;
        self.set_len(&l, &n);
        let entries = self.print_from(&l, pair, b", entries: ")?;
        let capacity = self.show(&int(&capacity), None)?;
        let open = self.lit(b"Lru(capacity: ");
        let s = self.concat(&open, &capacity)?;
        self.concat(&s, &entries)
    }
}
