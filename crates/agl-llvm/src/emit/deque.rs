//! `collections.Deque` (DOC-SPEC 13, "Linked structures"; design 939): a
//! record over a list of `Option`s, so layout, counts and drops are every
//! record's. `agl-rt`'s `deque.rs` says which cell of the ring a push or a
//! pop uses, and makes the ring this owner's alone; the members here write
//! and read the item in it, of whose layout `agl-rt` knows nothing. A
//! stored item is owned, and one handed out is retained (BK-15).

use super::slots::int;
use super::{Fn, Module, R, V, no};
use agl_ir::{Arg, Loc, TypeArgs, ValTy};

/// Where a `Deque` record holds each of its parts.
const RING: usize = 0;
const HEAD: usize = 1;
const LEN: usize = 2;

/// The types in a `Deque<T>`.
pub(super) struct Types {
    /// `T`.
    pub(super) item: ValTy,
    /// `Option<T>`, a cell of the ring.
    option: ValTy,
}

impl Module<'_> {
    /// The types in `t`; `None` when it is no `Deque`.
    pub(super) fn deque(&self, t: &ValTy) -> Option<Types> {
        let ValTy::Named { ty, args } = t else {
            return None;
        };
        if self.prog.std_type("collections.Deque") != Some(*ty) {
            return None;
        }
        let ValTy::List(option) = self.fields(t, None).ok()?.into_iter().nth(RING)? else {
            return None;
        };
        Some(Types {
            item: args.first()?.clone(),
            option: *option,
        })
    }
}

impl Fn<'_, '_> {
    /// `Deque.empty()`, or `Deque.from(items)`, each item retained: a ring
    /// of the list's length. Its type arguments are those lowering gave the
    /// member.
    pub(super) fn deque_new(&mut self, args: &[Arg], targs: TypeArgs, loc: Loc) -> R<V> {
        let made = self.m.collection("collections.Deque", targs);
        let Some((t, ts)) = made.and_then(|t| self.m.deque(&t).map(|ts| (t, ts))) else {
            return no("a `Deque` whose item type is not known here", Some(loc));
        };
        let mut n = "0".to_string();
        let ring = match args {
            [] => self.new_list(&ts.option, &n)?,
            [Arg::Value(x)] => {
                let Some((items, held)) = self.items_of(x, &ts.item, loc)? else {
                    return Ok(V::never());
                };
                n = self.list_len(&items.op);
                let ring = self.new_list(&ts.option, &n)?;
                self.each(&items.op, &ts.item, None, |me, x, i, _| {
                    me.retain(&x)?;
                    let some = me.build(&ts.option, Some(0), &[x])?;
                    me.put(&ring, &ts.option, i, &some)
                })?;
                self.set_len(&ring, &n);
                self.unhold(held, true)?;
                ring
            }
            _ => return no("`Deque.from` with these arguments", Some(loc)),
        };
        let ring = V {
            op: ring,
            ty: ValTy::List(Box::new(ts.option)),
        };
        self.build(&t, None, &[ring, int("0"), int(&n)])
    }

    /// The `List` of `item` that expression `x` gives, and its hold when
    /// `x` made it, to release once it is read; `None` when `x` leaves.
    pub(super) fn items_of(
        &mut self,
        x: &agl_ir::Expr,
        item: &ValTy,
        loc: Loc,
    ) -> R<Option<(V, Option<super::Held>)>> {
        let want = ValTy::List(Box::new(item.clone()));
        let v = self.eval(x, Some(&want))?;
        if matches!(v.ty, ValTy::Never) {
            return Ok(None);
        }
        let v = self.coerce(v, &want, Some(loc))?;
        let held = if self.made(x, &v) {
            self.hold(&v)?
        } else {
            None
        };
        Ok(Some((v, held)))
    }

    /// A member that reads `vals[0]`: nothing here allocates.
    pub(super) fn deque_read(&mut self, name: &str, vals: &[V], loc: Loc) -> R<V> {
        let Some((d, ts)) = vals.first().and_then(|d| Some((d, self.m.deque(&d.ty)?))) else {
            return no(format!("`Deque.{name}`"), Some(loc));
        };
        let n = self.part(d, LEN)?;
        match name {
            "len" => Ok(int(&n)),
            "is_empty" => {
                let r = self.t();
                self.line(&format!("{r} = icmp eq i64 {n}, 0"));
                Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                })
            }
            "first" | "last" => {
                let ok = self.some_items(&n);
                self.option_when(&ok, &ts.option, |me| {
                    let i = if name == "first" {
                        "0".to_string()
                    } else {
                        let i = me.t();
                        me.line(&format!("{i} = sub i64 {n}, 1"));
                        i
                    };
                    let p = me.cell(d, &ts, &i)?;
                    let x = me.load(ts.option.clone(), &p)?;
                    me.retain(&x)?;
                    Ok(x)
                })
            }
            _ => no(format!("`Deque.{name}`"), Some(loc)),
        }
    }

    /// Whether a length of `n` is one of some items.
    fn some_items(&mut self, n: &str) -> String {
        let ok = self.t();
        self.line(&format!("{ok} = icmp sgt i64 {n}, 0"));
        ok
    }

    /// The address of the cell of item `i` of `d`, which has it.
    fn cell(&mut self, d: &V, ts: &Types, i: &str) -> R<String> {
        let (ring, head) = (self.part(d, RING)?, self.part(d, HEAD)?);
        let at = self.wrapped(&ring, &head, i);
        self.elem_ptr_of(&ring, &ts.option, &at)
    }

    /// The cell `i` after cell `head` of `ring`.
    fn wrapped(&mut self, ring: &str, head: &str, i: &str) -> String {
        let cap = self.list_len(ring);
        let (at, over, less, r) = (self.t(), self.t(), self.t(), self.t());
        self.line(&format!("{at} = add i64 {head}, {i}"));
        self.line(&format!("{over} = icmp sge i64 {at}, {cap}"));
        self.line(&format!("{less} = sub i64 {at}, {cap}"));
        self.line(&format!("{r} = select i1 {over}, i64 {less}, i64 {at}"));
        r
    }

    /// `push_front`, `push_back`, `pop_front` or `pop_back` on the `Deque`
    /// at the receiver's place.
    pub(super) fn deque_write(&mut self, name: &str, args: &[Arg], loc: Loc) -> R<V> {
        let item = |m: &Module<'_>, t: &ValTy| m.deque(t).map(|ts| ts.item);
        self.queue_write(args, item, loc, |me, at, t, x| {
            let Some(ts) = me.m.deque(t) else {
                return no(format!("`Deque.{name}`"), Some(loc));
            };
            match (name, x) {
                ("push_front", Some(x)) => me.deque_push(at, &ts, true, x),
                ("push_back", Some(x)) => me.deque_push(at, &ts, false, x),
                ("pop_front", None) => me.deque_pop(at, t, &ts, true),
                ("pop_back", None) => me.deque_pop(at, t, &ts, false),
                _ => no(format!("`Deque.{name}`"), Some(loc)),
            }
        })
    }

    /// `write` on the `Deque` or `Heap` at the receiver's place, given its
    /// address, its type and the item the member takes, if any, which
    /// `write` owns. The item is evaluated before the place is walked
    /// (BK-77), and the place is marked after the write (GT-7).
    pub(super) fn queue_write(
        &mut self,
        args: &[Arg],
        item: impl FnOnce(&Module<'_>, &ValTy) -> Option<ValTy>,
        loc: Loc,
        write: impl FnOnce(&mut Self, &str, &ValTy, Option<&V>) -> R<V>,
    ) -> R<V> {
        let refuse = || no("a queue member with these arguments", Some(loc));
        let Some((recv, rest)) = args.split_first() else {
            return refuse();
        };
        let path = self.mut_path(recv, loc)?;
        let Some(item) = item(self.m, &path.ty) else {
            return refuse();
        };
        let (x, held) = match rest {
            [] => (None, None),
            [Arg::Value(x)] => {
                let v = self.eval(x, Some(&item))?;
                if matches!(v.ty, ValTy::Never) {
                    return Ok(V::never());
                }
                let v = self.coerce(v, &item, Some(loc))?;
                let v = self.own(x, v)?;
                let held = self.hold(&v)?;
                (Some(v), held)
            }
            _ => return refuse(),
        };
        let (at, last) = self.place_at(&path);
        let r = write(self, &at, &path.ty, x.as_ref())?;
        self.mark_place(last.as_deref(), &at, &path.ty);
        self.unhold(held, false)?;
        Ok(r)
    }

    /// The call of `agl-rt` that gives the cell a push or a pop of the
    /// `Deque` at `at` uses, and the address of that cell in the ring it
    /// leaves; and a `None`.
    fn ring_call(&mut self, call: &str, at: &str, ts: &Types, front: bool) -> R<RingCell> {
        let none = self.build(&ts.option, Some(1), &[])?;
        let np = self.spill(&none)?;
        let es = self.esize(&ts.option)?;
        let r = self.retain_fn(&ts.option);
        let i = self.t();
        self.line(&format!(
            "{i} = call i64 @agl_rt_deque_{call}(ptr {at}, i64 {es}, i1 {front}, ptr {np}, ptr {r})"
        ));
        let ring = self.t();
        self.line(&format!("{ring} = load ptr, ptr {at}"));
        let cell = self.elem_ptr_of(&ring, &ts.option, &i)?;
        Ok(RingCell { ring, cell, none })
    }

    fn deque_push(&mut self, at: &str, ts: &Types, front: bool, x: &V) -> R<V> {
        let some = self.build(&ts.option, Some(0), std::slice::from_ref(x))?;
        let c = self.ring_call("push", at, ts, front)?;
        let ol = self.lty(&ts.option)?;
        self.line(&format!("store {ol} {}, ptr {}", some.op, c.cell));
        self.mark_into(&c.ring, &c.cell, &ts.option);
        Ok(V::unit())
    }

    /// Moves an item out; on an empty `Deque`, `None` and nothing copied.
    fn deque_pop(&mut self, at: &str, t: &ValTy, ts: &Types, front: bool) -> R<V> {
        let d = self.load(t.clone(), at)?;
        let n = self.part(&d, LEN)?;
        let ok = self.some_items(&n);
        self.option_when(&ok, &ts.option, |me| {
            let c = me.ring_call("pop", at, ts, front)?;
            let some = me.load(ts.option.clone(), &c.cell)?;
            let ol = me.lty(&ts.option)?;
            me.line(&format!("store {ol} {}, ptr {}", c.none.op, c.cell));
            Ok(some)
        })
    }

    /// The ring of `d`, the cell of its first item and how many it has:
    /// where a traversal starts.
    pub(super) fn deque_start(&mut self, d: &V) -> R<Vec<String>> {
        Ok(vec![
            self.part(d, RING)?,
            self.part(d, HEAD)?,
            self.part(d, LEN)?,
        ])
    }

    /// The item in cell `at` of `ring`, not retained, and the cell after.
    pub(super) fn deque_item(&mut self, ring: &str, ts: &Types, at: &str) -> R<(V, String)> {
        let p = self.elem_ptr_of(ring, &ts.option, at)?;
        let some = self.load(ts.option.clone(), &p)?;
        let x = self.payload(&some, 0)?;
        Ok((x, self.wrapped(ring, at, "1")))
    }

    /// Emits a loop over the items of `d`, calling `body` with each one's
    /// cell and its place from the front.
    fn each_cell(
        &mut self,
        d: &V,
        ts: &Types,
        body: impl FnOnce(&mut Self, &str, &str) -> R<()>,
    ) -> R<()> {
        let n = self.part(d, LEN)?;
        let k = self.alloca("i64");
        self.line(&format!("store i64 0, ptr {k}"));
        let (head, inner, end) = (self.label("ring"), self.label("rbody"), self.label("rend"));
        self.br(&head);
        self.start(&head);
        let (i, more) = (self.t(), self.t());
        self.line(&format!("{i} = load i64, ptr {k}"));
        self.line(&format!("{more} = icmp slt i64 {i}, {n}"));
        self.line(&format!("br i1 {more}, label %{inner}, label %{end}"));
        self.start(&inner);
        let p = self.cell(d, ts, &i)?;
        body(self, &p, &i)?;
        let next = self.t();
        self.line(&format!("{next} = add i64 {i}, 1"));
        self.line(&format!("store i64 {next}, ptr {k}"));
        self.br(&head);
        self.start(&end);
        Ok(())
    }

    /// The body of the `==` helper of a `Deque`: `%a` and `%b` hold equal
    /// items front to back, wherever their rings hold them (LNK-11).
    /// Stores the answer in `%r`, false until here, and ends the block.
    pub(super) fn deque_eq(&mut self, t: &ValTy, ts: &Types, done: &str) -> R<()> {
        let (a, b) = (self.load(t.clone(), "%a")?, self.load(t.clone(), "%b")?);
        let (na, nb) = (self.part(&a, LEN)?, self.part(&b, LEN)?);
        let same = self.t();
        self.line(&format!("{same} = icmp eq i64 {na}, {nb}"));
        let go = self.label("eqitems");
        self.line(&format!("br i1 {same}, label %{go}, label %{done}"));
        self.start(&go);
        self.each_cell(&a, ts, |me, pa, i| {
            let pb = me.cell(&b, ts, i)?;
            let q = me.eq_at(pa, &pb, &ts.option)?;
            let more = me.label("eqmore");
            me.line(&format!("br i1 {q}, label %{more}, label %{done}"));
            me.start(&more);
            Ok(())
        })?;
        self.line("store i1 true, ptr %r");
        self.br(done);
        Ok(())
    }

    /// The body of the hash helper of a `Deque`, over what
    /// [`Fn::deque_eq`] compares.
    pub(super) fn deque_hash(&mut self, t: &ValTy, ts: &Types) -> R<()> {
        let a = self.load(t.clone(), "%a")?;
        let n = self.part(&a, LEN)?;
        self.mix(&n);
        self.each_cell(&a, ts, |me, p, _| {
            let (_, some) = me.parts(p, &ts.option, true)?;
            for (at, t) in some.first().into_iter().flatten() {
                me.mix_at(at, t)?;
            }
            Ok(())
        })
    }

    /// `Deque` `d` as `string.debug` writes it (LNK-13).
    pub(super) fn print_deque(&mut self, d: &V, ts: &Types) -> R<V> {
        let n = self.part(d, LEN)?;
        // Bit copies of the items, which the ring still owns.
        let l = self.new_list(&ts.item, &n)?;
        self.each_cell(d, ts, |me, p, i| {
            let some = me.load(ts.option.clone(), p)?;
            let x = me.payload(&some, 0)?;
            me.put(&l, &ts.item, i, &x)
        })?;
        self.set_len(&l, &n);
        self.print_from(&l, ts.item.clone(), b"Deque.from(")
    }
}

/// What [`Fn::ring_call`] gives.
struct RingCell {
    ring: String,
    /// The address of the cell in `ring`.
    cell: String,
    none: V,
}
