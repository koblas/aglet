//! `Map` and `Set` (DOC-SPEC 13; DOC-SPEC 15 lowering table, "Map, Set";
//! design 962): calls of `agl-rt`'s `table.rs`. A value is a pointer to a
//! counted hash table; an entry is a `{ K, V }` or an item alone. Each call
//! that finds a key passes a descriptor built at the call. Keys and values
//! stored are owned; one handed out is retained (BK-15). The members the
//! types share with the sorted ones are [`Fn::tree_member`]'s. Here is what
//! only a table has: its descriptor, its walk, its `==`, its hash, and its
//! text.

use super::helper::Helper;
use super::list::Traversal;
use super::task::Passes;
use super::{Fn, R, V, no};
use agl_ir::ValTy;

/// The descriptor's LLVM type.
const DESC: &str = "{ i64, i64, ptr, ptr, ptr, ptr, ptr }";

/// The entry type, key type, and value type (`None` for a `Set`) of `t`, a
/// `Map` or `Set`; `None` for any other. What is a hash table is decided
/// here alone.
pub(super) fn parts(t: &ValTy) -> Option<(ValTy, ValTy, Option<ValTy>)> {
    match t {
        ValTy::Map(k, v) => Some((
            ValTy::Tuple(vec![(**k).clone(), (**v).clone()]),
            (**k).clone(),
            Some((**v).clone()),
        )),
        ValTy::Set(x) => Some(((**x).clone(), (**x).clone(), None)),
        _ => None,
    }
}

/// `(String, String)`: the text of a key and of its whole entry.
fn texts() -> ValTy {
    ValTy::Tuple(vec![ValTy::Str, ValTy::Str])
}

impl Fn<'_, '_> {
    /// The descriptor of table type `t`.
    pub(super) fn table_desc(&mut self, t: &ValTy) -> R<String> {
        let Some((e, key, v)) = parts(t) else {
            return no("a table member of a value that is no table", None);
        };
        let es = self.esize(&e)?;
        let voff = self.voff(&e, v.is_some())?;
        let hash = self.hash_fn(&key);
        let same = self.eq_fn(&key);
        let r = self.retain_fn(&e);
        let rk = self.release_fn(&key);
        let rv = match &v {
            Some(v) => self.release_fn(v),
            None => "null".into(),
        };
        let mut acc = "undef".to_string();
        for (i, f) in [
            format!("i64 {es}"),
            format!("i64 {voff}"),
            format!("ptr {hash}"),
            format!("ptr {same}"),
            format!("ptr {r}"),
            format!("ptr {rk}"),
            format!("ptr {rv}"),
        ]
        .iter()
        .enumerate()
        {
            let x = self.t();
            self.line(&format!("{x} = insertvalue {DESC} {acc}, {f}, {i}"));
            acc = x;
        }
        let d = self.alloca(DESC);
        self.line(&format!("store {DESC} {acc}, ptr {d}"));
        Ok(d)
    }

    /// The entries of `Map` or `Set` value `t` as a new list, in walk
    /// order, each retained. `None` for other types.
    pub(super) fn table_entries(&mut self, t: &V) -> R<Option<V>> {
        let Some((e, ..)) = parts(&t.ty) else {
            return Ok(None);
        };
        let size = self.esize(&e)?;
        let r = self.retain_fn(&e);
        let out = self.t();
        self.line(&format!(
            "{out} = call ptr @agl_rt_table_list(ptr {}, i64 {size}, i64 0, i64 {size}, ptr {r})",
            t.op
        ));
        Ok(Some(V {
            op: out,
            ty: ValTy::List(Box::new(e)),
        }))
    }

    /// Opens a walk of table `h`, whose entries are of type `e`: branches
    /// to `end` past the last. Gives the label of the next step and the
    /// address of the entry, which the table still owns.
    pub(super) fn table_step(&mut self, h: &str, e: &ValTy, end: &str) -> R<(String, String)> {
        let size = self.esize(e)?;
        let k = self.alloca("i64");
        self.line(&format!("store i64 0, ptr {k}"));
        let (head, inner) = (self.label("table"), self.label("tbody"));
        self.br(&head);
        self.start(&head);
        let (at, past) = (self.t(), self.t());
        self.line(&format!(
            "{at} = call ptr @agl_rt_table_next(ptr {h}, i64 {size}, ptr {k})"
        ));
        self.line(&format!("{past} = icmp eq ptr {at}, null"));
        self.line(&format!("br i1 {past}, label %{end}, label %{inner}"));
        self.start(&inner);
        Ok((head, at))
    }

    /// `for pat in items { body }` over a `Map` or `Set`, which the loop
    /// holds as `count` says: each entry in walk order, read from that
    /// table, so nothing is copied up front, and a body that changes the
    /// map or set copies it and leaves the walk on the value the loop began
    /// with (design 714).
    pub(super) fn for_table(
        &mut self,
        pat: &agl_ir::Pat,
        items: &V,
        count: Traversal,
        body: &agl_ir::Expr,
    ) -> R<()> {
        let Some((e, ..)) = parts(&items.ty) else {
            return no("a `for` over this value", None);
        };
        if count == Traversal::Retain {
            self.retain(items)?;
        }
        let owned = (count != Traversal::None).then(|| items.clone());
        let pass = self.loop_open(None, body, Passes::Any)?;
        let end = self.label("tend");
        let (next, at) = self.table_step(&items.op, &e, &end)?;
        // The entry is borrowed from the table the loop holds, as a list
        // loop's element is from its list.
        let x = self.load(e.clone(), &at)?;
        self.loops.push(super::Loop {
            cont: next.clone(),
            end: end.clone(),
            depth: self.scopes.len(),
            defers: self.defers.len(),
            count: owned,
        });
        let r = (|| {
            self.pass(&pass)?;
            let p = self.spill(&x)?;
            let (fail, ok) = (self.label("forpat"), self.label("forok"));
            self.pat(pat, &p, &e, &fail)?;
            self.br(&ok);
            self.start(&fail);
            self.line("unreachable");
            self.start(&ok);
            self.expr(body, None).map(|_| ())
        })();
        self.loops.pop();
        r?;
        self.br(&next);
        self.start(&end);
        if count == Traversal::None {
            return Ok(());
        }
        self.release(items)
    }

    /// The body of `Drop` for table type `t`, the table at `%p`.
    pub(super) fn table_drop(&mut self, t: &ValTy) -> R<()> {
        let Some((e, ..)) = parts(t) else {
            return no("a drop of a value that is no table", None);
        };
        let size = self.esize(&e)?;
        let r = self.release_fn(&e);
        self.line(&format!(
            "call void @agl_rt_table_drop(ptr %p, i64 {size}, ptr {r})"
        ));
        Ok(())
    }

    /// `==` of the tables of type `t` at `%a` and `%b`, an `i1`.
    pub(super) fn table_eq(&mut self, t: &ValTy) -> R<String> {
        let Some((e, ..)) = parts(t) else {
            return no("`==` of a value that is no table", None);
        };
        let d = self.table_desc(t)?;
        let same = self.eq_fn(&e);
        let (a, b, q) = (self.t(), self.t(), self.t());
        self.line(&format!("{a} = load ptr, ptr %a"));
        self.line(&format!("{b} = load ptr, ptr %b"));
        self.line(&format!(
            "{q} = call i1 @agl_rt_table_eq(ptr {a}, ptr {b}, ptr {d}, ptr {same})"
        ));
        Ok(q)
    }

    /// The hash of the table of type `t` at `%a` under `%s`, an `i64`.
    pub(super) fn table_hash(&mut self, t: &ValTy) -> R<String> {
        let Some((e, _, v)) = parts(t) else {
            return no("the hash of a value that is no table", None);
        };
        let size = self.esize(&e)?;
        let f = self.hash_fn(&e);
        let (h, x) = (self.t(), self.t());
        self.line(&format!("{h} = load ptr, ptr %a"));
        self.line(&format!(
            "{x} = call i64 @agl_rt_table_hash(ptr {h}, i64 %s, i64 {size}, ptr {f}, i1 zeroext {})",
            v.is_none()
        ));
        Ok(x)
    }

    /// Table `v` as `agl run` prints it: `open`, its entries in the order
    /// of the text of their keys, `])` (SR-12; DOC-SPEC 13, "Order in
    /// `Map` and `Set`", rule 6).
    pub(super) fn print_table(&mut self, v: &V, open: &[u8]) -> R<V> {
        let Some((e, _, value)) = parts(&v.ty) else {
            return no("the text of a value that is no table", None);
        };
        let n = self.t();
        self.line(&format!("{n} = call i64 @agl_rt_table_len(ptr {})", v.op));
        // The two texts of each entry, both its own.
        let l = self.new_list(&texts(), &n)?;
        let slot = self.alloca("i64");
        self.line(&format!("store i64 0, ptr {slot}"));
        let end = self.label("tend");
        let (next, at) = self.table_step(&v.op, &e, &end)?;
        let x = self.load(e, &at)?;
        let pair = if let Some(vt) = value {
            let k = V {
                op: self.part(&x, 0)?,
                ty: match &x.ty {
                    ValTy::Tuple(ts) => ts.first().cloned().unwrap_or(ValTy::Unit),
                    _ => ValTy::Unit,
                },
            };
            let k = self.printed(&k)?;
            self.retain(&k)?;
            let val = V {
                op: self.part(&x, 1)?,
                ty: vt,
            };
            let (open, comma) = (self.lit(b"("), self.lit(b", "));
            let s = self.concat(&open, &k)?;
            let s = self.concat(&s, &comma)?;
            let val = self.printed(&val)?;
            let s = self.concat(&s, &val)?;
            let close = self.lit(b")");
            [k, self.concat(&s, &close)?]
        } else {
            let k = self.printed(&x)?;
            self.retain(&k)?;
            [k.clone(), k]
        };
        let pair = self.tuple(&pair)?;
        let i = self.t();
        self.line(&format!("{i} = load i64, ptr {slot}"));
        self.put(&l, &texts(), &i, &pair)?;
        let j = self.t();
        self.line(&format!("{j} = add i64 {i}, 1"));
        self.line(&format!("store i64 {j}, ptr {slot}"));
        self.br(&next);
        self.start(&end);
        self.set_len(&l, &n);
        self.line(&format!("call void @agl_rt_text_sort(ptr {l})"));
        let out = self.alloca("%str");
        let open = self.lit(open);
        self.line(&format!("store %str {}, ptr {out}", open.op));
        let (none, comma) = (self.lit(b""), self.lit(b", "));
        self.each(&l, &texts(), None, |me, x, i, _| {
            let (first, sep) = (me.t(), me.t());
            me.line(&format!("{first} = icmp eq i64 {i}, 0"));
            me.line(&format!(
                "{sep} = select i1 {first}, %str {}, %str {}",
                none.op, comma.op
            ));
            let sep = V {
                op: sep,
                ty: ValTy::Str,
            };
            let acc = me.load(ValTy::Str, &out)?;
            let acc = me.concat(&acc, &sep)?;
            let s = V {
                op: me.part(&x, 1)?,
                ty: ValTy::Str,
            };
            me.retain(&s)?;
            let acc = me.concat(&acc, &s)?;
            me.line(&format!("store %str {}, ptr {out}", acc.op));
            Ok(())
        })?;
        self.release(&V {
            op: l,
            ty: ValTy::List(Box::new(texts())),
        })?;
        let acc = self.load(ValTy::Str, &out)?;
        let close = self.lit(b"])");
        self.concat(&acc, &close)
    }

    /// The `==` of values of type `t` as a call operand.
    pub(super) fn eq_fn(&mut self, t: &ValTy) -> String {
        match t {
            ValTy::Str | ValTy::Bytes => "@agl_rt_str_eq".into(),
            _ => self.m.helper(Helper::Eq, t),
        }
    }

    /// The hash of a value of type `t` as a call operand.
    pub(super) fn hash_fn(&mut self, t: &ValTy) -> String {
        match t {
            ValTy::Str | ValTy::Bytes => "@agl_rt_str_hash".into(),
            _ => self.m.helper(Helper::Hash, t),
        }
    }
}
