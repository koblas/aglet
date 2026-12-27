//! `collections.Slots` and `collections.Id` (DOC-SPEC 13, "Linked
//! structures"; design 939). Both are records, so layout, counts and `==`
//! are every record's. The members here find an entry of the `entries`
//! list and read or write its item, an `Option` of whose layout `agl-rt`
//! knows nothing; `agl-rt`'s `slots.rs` keeps the chains. A stored item is
//! owned, and one handed out is retained (BK-15).

use super::{Fn, Module, R, V, no};
use agl_ir::{Arg, IntTy, Loc, TypeArgs, ValTy};

const INT: ValTy = ValTy::Int(IntTy::Int);

/// The end of a chain of entries.
const END: &str = "-1";

/// Where a `Slots` record holds each part this file reads.
const ENTRIES: usize = 0;
const FIRST: usize = 1;
const FREE: usize = 3;
const LEN: usize = 4;

/// Where an entry holds each of its parts.
const GENERATION: usize = 0;
const NEXT: usize = 2;
const ITEM: usize = 3;

/// The types in a `Slots<T>`.
pub(super) struct Types {
    /// `T`.
    pub(super) item: ValTy,
    /// `Option<T>`, as an entry holds its item.
    option: ValTy,
    /// `(generation, prev, next, item)`.
    entry: ValTy,
    /// `Id<T>`.
    pub(super) id: ValTy,
}

impl Types {
    /// `(Id<T>, T)`, what a traversal gives.
    pub(super) fn pair(&self) -> ValTy {
        ValTy::Tuple(vec![self.id.clone(), self.item.clone()])
    }
}

impl Module<'_> {
    /// Std type `name` at the type arguments `targs`, as lowering gives
    /// them to a member that makes one.
    pub(super) fn collection(&self, name: &str, targs: TypeArgs) -> Option<ValTy> {
        Some(ValTy::Named {
            ty: self.prog.std_type(name)?,
            args: self.prog.type_arg_tys.get(targs as usize)?.clone(),
        })
    }

    /// The types in `t`; `None` when it is no `Slots`.
    pub(super) fn slots(&self, t: &ValTy) -> Option<Types> {
        let ValTy::Named { ty, args } = t else {
            return None;
        };
        if self.prog.std_type("collections.Slots") != Some(*ty) {
            return None;
        }
        let entry = match self.fields(t, None).ok()?.into_iter().nth(ENTRIES)? {
            ValTy::List(e) => *e,
            _ => return None,
        };
        let option = match &entry {
            ValTy::Tuple(ts) => ts.get(ITEM)?.clone(),
            _ => return None,
        };
        Some(Types {
            item: args.first()?.clone(),
            option,
            entry,
            id: ValTy::Named {
                ty: self.prog.std_type("collections.Id")?,
                args: args.clone(),
            },
        })
    }
}

impl Fn<'_, '_> {
    /// `Slots.empty()`, its type arguments those lowering gave the member.
    pub(super) fn slots_empty(&mut self, targs: TypeArgs, loc: Loc) -> R<V> {
        let made = self.m.collection("collections.Slots", targs);
        let Some((t, ts)) = made.and_then(|t| self.m.slots(&t).map(|ts| (t, ts))) else {
            return no("a `Slots` whose item type is not known here", Some(loc));
        };
        let entries = V {
            op: self.new_list(&ts.entry, "0")?,
            ty: ValTy::List(Box::new(ts.entry)),
        };
        let [first, last, free, len] = [END, END, END, "0"].map(int);
        self.build(&t, None, &[entries, first, last, free, len])
    }

    /// A member that reads `vals[0]`: nothing here allocates.
    pub(super) fn slots_read(&mut self, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let refuse = || no(format!("`Slots.{name}`"), Some(loc));
        let Some((s, ts)) = vals.first().and_then(|s| Some((s, self.m.slots(&s.ty)?))) else {
            return refuse();
        };
        match (name, vals) {
            ("len", _) => Ok(int(&self.part(s, LEN)?)),
            ("is_empty", _) => {
                let n = self.part(s, LEN)?;
                let r = self.t();
                self.line(&format!("{r} = icmp eq i64 {n}, 0"));
                Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                })
            }
            ("has", [_, id]) => {
                let l = self.part(s, ENTRIES)?;
                let (op, _) = self.live(&l, &ts, id)?;
                Ok(V {
                    op,
                    ty: ValTy::Bool,
                })
            }
            ("get", [_, id]) => {
                let l = self.part(s, ENTRIES)?;
                let (ok, slot) = self.live(&l, &ts, id)?;
                self.option_when(&ok, &ts.option, |me| {
                    let at = me.entry_part(&l, &ts, &slot, ITEM)?;
                    let x = me.load(ts.option.clone(), &at)?;
                    me.retain(&x)?;
                    Ok(x)
                })
            }
            _ => refuse(),
        }
    }

    /// A member that changes the `Slots` at the receiver's place: the
    /// arguments are evaluated before the place is walked (BK-77), and the
    /// place is marked after the write (GT-7).
    pub(super) fn slots_write(&mut self, name: &str, args: &[Arg], loc: Loc) -> R<V> {
        let refuse = || no(format!("`Slots.{name}`"), Some(loc));
        let Some((recv, rest)) = args.split_first() else {
            return refuse();
        };
        let path = self.mut_path(recv, loc)?;
        if name == "update" {
            return self.update_item(&path, args, loc, None);
        }
        let Some(ts) = self.m.slots(&path.ty) else {
            return refuse();
        };
        let mut vals = Vec::new();
        let mut held = Vec::new();
        for (k, a) in rest.iter().enumerate() {
            let Arg::Value(x) = a else {
                return refuse();
            };
            let item = matches!((name, k), ("insert", 0) | ("replace", 1));
            let want = if item { &ts.item } else { &ts.id };
            let v = self.eval(x, Some(want))?;
            if matches!(v.ty, ValTy::Never) {
                self.unhold_all(held, false)?;
                return Ok(V::never());
            }
            let v = self.coerce(v, want, Some(loc))?;
            // The table takes the item; an id holds no count.
            let v = if item { self.own(x, v)? } else { v };
            held.push(self.hold(&v)?);
            vals.push(v);
        }
        let (at, last) = self.place_at(&path);
        let r = match (name, vals.as_slice()) {
            ("insert", [x]) => self.slots_insert(&at, &ts, x),
            ("replace", [id, x]) => self.slots_replace(&at, &ts, id, x),
            ("remove", [id]) => self.slots_remove(&at, &ts, id),
            _ => refuse(),
        }?;
        self.mark_place(last.as_deref(), &at, &path.ty);
        self.unhold_all(held, false)?;
        Ok(r)
    }

    /// Stores `x` in the table at `at`: its id.
    fn slots_insert(&mut self, at: &str, ts: &Types, x: &V) -> R<V> {
        let some = self.build(&ts.option, Some(0), std::slice::from_ref(x))?;
        let es = self.esize(&ts.entry)?;
        let r = self.retain_fn(&ts.entry);
        let slot = self.t();
        self.line(&format!(
            "{slot} = call i64 @agl_rt_slots_insert(ptr {at}, i64 {es}, ptr {r})"
        ));
        let l = self.t();
        self.line(&format!("{l} = load ptr, ptr {at}"));
        self.put_item(&l, ts, &slot, &some)?;
        self.id_at(&l, ts, &slot)
    }

    /// Puts `x` in place of the item `id` names in the table at `at`, and
    /// gives the old one; for a dead id `x` is released, and the table is
    /// not made unique.
    fn slots_replace(&mut self, at: &str, ts: &Types, id: &V, x: &V) -> R<V> {
        let l = self.t();
        self.line(&format!("{l} = load ptr, ptr {at}"));
        let (ok, slot) = self.live(&l, ts, id)?;
        let dead = self.t();
        self.line(&format!("{dead} = xor i1 {ok}, true"));
        let (drop, go) = (self.label("dead"), self.label("deadend"));
        self.line(&format!("br i1 {dead}, label %{drop}, label %{go}"));
        self.start(&drop);
        self.release(x)?;
        self.br(&go);
        self.start(&go);
        self.option_when(&ok, &ts.option, |me| {
            let l = me.unique(at, &ts.entry, None)?;
            let p = me.entry_part(&l, ts, &slot, ITEM)?;
            let old = me.load(ts.option.clone(), &p)?;
            let some = me.build(&ts.option, Some(0), std::slice::from_ref(x))?;
            me.put_item(&l, ts, &slot, &some)?;
            Ok(old)
        })
    }

    /// Moves the item `id` names out of the table at `at`.
    fn slots_remove(&mut self, at: &str, ts: &Types, id: &V) -> R<V> {
        let l = self.t();
        self.line(&format!("{l} = load ptr, ptr {at}"));
        let (ok, slot) = self.live(&l, ts, id)?;
        self.option_when(&ok, &ts.option, |me| {
            let l = me.unique(at, &ts.entry, None)?;
            let p = me.entry_part(&l, ts, &slot, ITEM)?;
            let old = me.load(ts.option.clone(), &p)?;
            let none = me.build(&ts.option, Some(1), &[])?;
            me.put_item(&l, ts, &slot, &none)?;
            let es = me.esize(&ts.entry)?;
            me.line(&format!(
                "call void @agl_rt_slots_unlink(ptr {at}, i64 {es}, i64 {slot})"
            ));
            Ok(old)
        })
    }

    /// The `Option`, of type `option`, that `yes` gives when `ok`, else
    /// `None`.
    pub(super) fn option_when(
        &mut self,
        ok: &str,
        option: &ValTy,
        yes: impl FnOnce(&mut Self) -> R<V>,
    ) -> R<V> {
        let ol = self.lty(option)?;
        let out = self.alloca(&ol);
        let (live, dead, end) = (self.label("live"), self.label("gone"), self.label("got"));
        self.line(&format!("br i1 {ok}, label %{live}, label %{dead}"));
        self.start(&live);
        let x = yes(self)?;
        self.line(&format!("store {ol} {}, ptr {out}", x.op));
        self.br(&end);
        self.start(&dead);
        let none = self.build(option, Some(1), &[])?;
        self.line(&format!("store {ol} {}, ptr {out}", none.op));
        self.br(&end);
        self.start(&end);
        self.load(option.clone(), &out)
    }

    /// The address of the item in `slot`, which is live, of the table at
    /// `at`, and the object it is stored in, both this owner's alone.
    pub(super) fn slots_own(&mut self, at: &str, ts: &Types, slot: &str) -> R<(String, String)> {
        let l = self.unique(at, &ts.entry, None)?;
        let p = self.entry_part(&l, ts, slot, ITEM)?;
        self.some_at(&l, &p, &ts.option)
    }

    /// Whether `id` names an item of the entries `l`, and its slot.
    pub(super) fn live(&mut self, l: &str, ts: &Types, id: &V) -> R<(String, String)> {
        let (slot, generation) = (self.part(id, 0)?, self.part(id, 1)?);
        let es = self.esize(&ts.entry)?;
        let ok = self.t();
        self.line(&format!(
            "{ok} = call i1 @agl_rt_slots_live(ptr {l}, i64 {es}, i64 {slot}, i64 {generation})"
        ));
        Ok((ok, slot))
    }

    /// Part `i` of record `v`, of a type of `std.collections`.
    pub(super) fn part(&mut self, v: &V, i: usize) -> R<String> {
        let l = self.lty(&v.ty)?;
        let t = self.t();
        self.line(&format!("{t} = extractvalue {l} {}, {i}", v.op));
        Ok(t)
    }

    /// The address of part `i` of the entry of `slot` in `l`.
    fn entry_part(&mut self, l: &str, ts: &Types, slot: &str, i: usize) -> R<String> {
        let e = self.elem_ptr_of(l, &ts.entry, slot)?;
        let el = self.lty(&ts.entry)?;
        let p = self.t();
        self.line(&format!(
            "{p} = getelementptr {el}, ptr {e}, i32 0, i32 {i}"
        ));
        Ok(p)
    }

    /// The number at part `i` of the entry of `slot` in `l`.
    fn entry_int(&mut self, l: &str, ts: &Types, slot: &str, i: usize) -> R<String> {
        let p = self.entry_part(l, ts, slot, i)?;
        Ok(self.load(INT, &p)?.op)
    }

    /// Stores `option` as the item of the entry of `slot` in `l`, which has
    /// one owner; what was there has been moved out.
    fn put_item(&mut self, l: &str, ts: &Types, slot: &str, option: &V) -> R<()> {
        let p = self.entry_part(l, ts, slot, ITEM)?;
        let ol = self.lty(&ts.option)?;
        self.line(&format!("store {ol} {}, ptr {p}", option.op));
        self.mark_into(l, &p, &ts.option);
        Ok(())
    }

    /// The id the entry of `slot` in `l` has now.
    fn id_at(&mut self, l: &str, ts: &Types, slot: &str) -> R<V> {
        let generation = self.entry_int(l, ts, slot, GENERATION)?;
        self.build(&ts.id, None, &[int(slot), int(&generation)])
    }

    /// The entries of `Slots` `s` and the slot of its first item: where a
    /// traversal starts.
    pub(super) fn slots_start(&mut self, s: &V) -> R<Vec<String>> {
        Ok(vec![self.part(s, ENTRIES)?, self.part(s, FIRST)?])
    }

    /// The id and the item of the live entry of `slot` in `l`, neither
    /// retained, and the slot after it.
    pub(super) fn slots_pair(&mut self, l: &str, ts: &Types, slot: &str) -> R<([V; 2], String)> {
        let id = self.id_at(l, ts, slot)?;
        let p = self.entry_part(l, ts, slot, ITEM)?;
        let option = self.load(ts.option.clone(), &p)?;
        let item = self.payload(&option, 0)?;
        let next = self.entry_int(l, ts, slot, NEXT)?;
        Ok(([id, item], next))
    }

    /// `Slots` `v` as `string.debug` writes it (decision LNK-3): its items
    /// under their ids, in order, then the ids the next inserts give.
    pub(super) fn print_slots(&mut self, v: &V, ts: &Types) -> R<V> {
        let (l, first, free) = (
            self.part(v, ENTRIES)?,
            self.part(v, FIRST)?,
            self.part(v, FREE)?,
        );
        let out = self.alloca("%str");
        let open = self.lit(b"Slots(items: [");
        self.line(&format!("store %str {}, ptr {out}", open.op));
        self.print_chain(&out, &first, |me, slot| {
            let (pair, next) = me.slots_pair(&l, ts, slot)?;
            Ok((me.tuple(&pair)?, next))
        })?;
        self.print_more(&out, b"], free: [")?;
        self.print_chain(&out, &free, |me, slot| {
            Ok((me.id_at(&l, ts, slot)?, me.entry_int(&l, ts, slot, NEXT)?))
        })?;
        self.print_more(&out, b"])")?;
        self.load(ValTy::Str, &out)
    }

    /// Adds `s` to the text at `out`.
    fn print_more(&mut self, out: &str, s: &[u8]) -> R<()> {
        let acc = self.load(ValTy::Str, out)?;
        let s = self.lit(s);
        let acc = self.concat(&acc, &s)?;
        self.line(&format!("store %str {}, ptr {out}", acc.op));
        Ok(())
    }

    /// Adds to the text at `out` what `one` gives for each slot of the
    /// chain from `from`, separated by `, `; `one` gives the slot after.
    fn print_chain(
        &mut self,
        out: &str,
        from: &str,
        one: impl FnOnce(&mut Self, &str) -> R<(V, String)>,
    ) -> R<()> {
        let at = self.alloca("i64");
        self.line(&format!("store i64 {from}, ptr {at}"));
        let (head, inner, end) = (
            self.label("chain"),
            self.label("chained"),
            self.label("chainend"),
        );
        self.br(&head);
        self.start(&head);
        let slot = self.t();
        self.line(&format!("{slot} = load i64, ptr {at}"));
        let more = self.t();
        self.line(&format!("{more} = icmp sge i64 {slot}, 0"));
        self.line(&format!("br i1 {more}, label %{inner}, label %{end}"));
        self.start(&inner);
        let first = self.t();
        self.line(&format!("{first} = icmp eq i64 {slot}, {from}"));
        let (none, comma) = (self.lit(b""), self.lit(b", "));
        let sep = self.t();
        self.line(&format!(
            "{sep} = select i1 {first}, %str {}, %str {}",
            none.op, comma.op
        ));
        let acc = self.load(ValTy::Str, out)?;
        let acc = self.concat(
            &acc,
            &V {
                op: sep,
                ty: ValTy::Str,
            },
        )?;
        let (x, next) = one(self, &slot)?;
        let s = self.printed(&x)?;
        let acc = self.concat(&acc, &s)?;
        self.line(&format!("store %str {}, ptr {out}", acc.op));
        self.line(&format!("store i64 {next}, ptr {at}"));
        self.br(&head);
        self.start(&end);
        Ok(())
    }
}

/// The `Int` whose operand is `op`.
pub(super) fn int(op: &str) -> V {
    V {
        op: op.to_string(),
        ty: INT,
    }
}
