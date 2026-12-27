//! The members of `Map` and `Set` (DOC-SPEC 13), over the table of
//! `table.rs`, and of the sorted types that hold a tree (`sorted.rs`;
//! BK-14): calls of `agl-rt`'s `tree.rs`. A tree is a pointer to a counted
//! header; an entry is a `{ K, V }` or an item alone. Each call passes a
//! descriptor built at the call, `ctx` the member's location (the frame
//! site of a package `cmp`, as `agl-interp`'s `order` opens it). Keys and
//! values stored are owned; one handed out is retained (BK-15).

use super::helper::Helper;
use super::table;
use super::{Fn, R, V, no};
use agl_ir::{Arg, IntTy, Loc, OrdBy, ValTy};

const INT: ValTy = ValTy::Int(IntTy::Int);

/// The descriptor's LLVM type.
const DESC: &str = "{ i64, i64, ptr, ptr, ptr, ptr, ptr }";

/// The entry type, key type, and value type (`None` for one of items) of
/// `t`, a type laid out as a tree; `None` for any other. What the tree code
/// takes for a tree is decided here alone.
pub(super) fn parts(t: &ValTy) -> Option<(ValTy, ValTy, Option<ValTy>)> {
    match t {
        ValTy::TreeMap(k, v) => Some((
            ValTy::Tuple(vec![(**k).clone(), (**v).clone()]),
            (**k).clone(),
            Some((**v).clone()),
        )),
        ValTy::TreeSet(x) => Some(((**x).clone(), (**x).clone(), None)),
        _ => None,
    }
}

/// [`parts`] of a type laid out as a tree or as a hash table.
pub(super) fn keyed(t: &ValTy) -> Option<(ValTy, ValTy, Option<ValTy>)> {
    parts(t).or_else(|| table::parts(t))
}

/// What the calls that both structures have are named after: `tree` or
/// `table`.
fn kind(t: &ValTy) -> &'static str {
    match table::parts(t) {
        Some(_) => "table",
        None => "tree",
    }
}

impl Fn<'_, '_> {
    /// Where the value starts in an entry of type `e` of a `Map`; its
    /// size for a `Set`.
    pub(super) fn voff(&mut self, e: &ValTy, map: bool) -> R<String> {
        if !map {
            return self.esize(e);
        }
        let l = self.lty(e)?;
        let p = self.t();
        self.line(&format!("{p} = getelementptr {l}, ptr null, i32 0, i32 1"));
        let n = self.t();
        self.line(&format!("{n} = ptrtoint ptr {p} to i64"));
        Ok(n)
    }

    /// The descriptor of tree type `t` for a call at `loc`, ordered by
    /// `ord` when the call compares keys. In a thunk of a member used as a
    /// value the site is the one the thunk was called at.
    pub(super) fn tree_desc(&mut self, t: &ValTy, ord: Option<OrdBy>, loc: Loc) -> R<String> {
        let ctx = if loc == Loc::DYNAMIC {
            let at = self.site(loc);
            let p = self.t();
            self.line(&format!("{p} = inttoptr i32 {at} to ptr"));
            p
        } else {
            format!("inttoptr (i64 {} to ptr)", self.m.loc(loc))
        };
        self.tree_desc_at(t, ord, &ctx)
            .map_err(|e| super::located(e, loc))
    }

    /// As [`Fn::tree_desc`], the `cmp` context (the call's site) the `ptr`
    /// operand `ctx`.
    pub(super) fn tree_desc_at(&mut self, t: &ValTy, ord: Option<OrdBy>, ctx: &str) -> R<String> {
        let Some((e, key, v)) = parts(t) else {
            return no("a tree member of a value that is no tree", None);
        };
        let es = self.esize(&e)?;
        let voff = self.voff(&e, v.is_some())?;
        let cmp = match ord {
            Some(o) => self.m.helper(Helper::Cmp(o), &key),
            None => "null".into(),
        };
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
            format!("ptr {cmp}"),
            format!("ptr {ctx}"),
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

    /// The descriptor for a member of `t`, a tree or a table.
    fn desc(&mut self, t: &ValTy, ord: Option<OrdBy>, loc: Loc) -> R<String> {
        match table::parts(t) {
            Some(_) => self.table_desc(t).map_err(|e| super::located(e, loc)),
            None => self.tree_desc(t, ord, loc),
        }
    }

    /// The value in the entry at `e` of `Map` entry type `et`, retained,
    /// as `Some` when `ok`; `None` otherwise.
    fn handed_out(&mut self, ok: &str, e: &str, et: &ValTy, vt: &ValTy) -> R<V> {
        let (el, vl) = (self.lty(et)?, self.lty(vt)?);
        let slot = self.alloca(&vl);
        let (yes, join) = (self.label("found"), self.label("foundend"));
        self.line(&format!("br i1 {ok}, label %{yes}, label %{join}"));
        self.start(&yes);
        let vp = self.t();
        self.line(&format!("{vp} = getelementptr {el}, ptr {e}, i32 0, i32 1"));
        let x = self.load(vt.clone(), &vp)?;
        self.retain(&x)?;
        self.line(&format!("store {vl} {}, ptr {slot}", x.op));
        self.br(&join);
        self.start(&join);
        let x = self.load(vt.clone(), &slot)?;
        self.option(vt.clone(), ok, &x)
    }

    /// A member of `Map`, `Set` or a sorted type. A reading member's
    /// arguments are read: one the member made is held until it is done,
    /// then released.
    pub(super) fn tree_member(
        &mut self,
        owner: &str,
        name: &str,
        args: &[Arg],
        loc: Loc,
        ord: Option<OrdBy>,
        want: Option<&ValTy>,
    ) -> R<V> {
        let mut held = Vec::new();
        let r = self.tree_read(owner, name, args, loc, ord, want, &mut held)?;
        let live = !matches!(r.ty, ValTy::Never);
        for h in held.into_iter().rev() {
            self.unhold(h, live)?;
        }
        Ok(r)
    }

    // reason: `tree_member`'s parameters and the list of what it holds.
    #[allow(clippy::too_many_arguments)]
    fn tree_read(
        &mut self,
        owner: &str,
        name: &str,
        args: &[Arg],
        loc: Loc,
        ord: Option<OrdBy>,
        want: Option<&ValTy>,
        held: &mut Vec<Option<super::Held>>,
    ) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        if matches!(name, "update" | "update_all") {
            let Some(recv) = args.first() else {
                return refuse();
            };
            let path = self.mut_path(recv, loc)?;
            if name == "update_all" {
                return self.update_all(&path, args, loc);
            }
            return self.update_item(&path, args, loc, ord);
        }
        if matches!(name, "insert" | "remove" | "pop") {
            return self.tree_write(owner, name, args, loc, ord);
        }
        // What each argument is, from the receiver's type or, for
        // `from`, the type wanted.
        let mut vals: Vec<V> = Vec::new();
        for (k, a) in args.iter().enumerate() {
            let Arg::Value(x) = a else {
                return refuse();
            };
            let w = match (k, vals.first().map(|v| v.ty.clone())) {
                (0, None) if name == "from" => {
                    want.and_then(keyed).map(|(e, ..)| ValTy::List(Box::new(e)))
                }
                (1, Some(t)) => match (name, keyed(&t)) {
                    ("get" | "has", Some((_, key, _))) => Some(key),
                    (_, Some(_)) => Some(t),
                    _ => None,
                },
                _ => None,
            };
            let v = self.eval(x, w.as_ref())?;
            if matches!(v.ty, ValTy::Never) {
                return Ok(V::never());
            }
            let v = match &w {
                Some(w) => self.coerce(v, w, Some(loc))?,
                None => v,
            };
            if self.made(x, &v) {
                held.push(self.hold(&v)?);
            }
            let v = if k == 0 { self.tree_in(v)? } else { v };
            vals.push(v);
        }
        let Some(a) = vals.first().cloned() else {
            return refuse();
        };
        if name == "from" {
            let ValTy::List(e) = &a.ty else {
                return refuse();
            };
            let t = match (owner, &**e) {
                ("Map", ValTy::Tuple(kv)) => match kv.as_slice() {
                    [k, v] => ValTy::Map(Box::new(k.clone()), Box::new(v.clone())),
                    _ => return refuse(),
                },
                ("Set", e) => ValTy::Set(Box::new(e.clone())),
                _ => return refuse(),
            };
            let d = self.desc(&t, ord, loc)?;
            let r = self.t();
            self.line(&format!(
                "{r} = call ptr @agl_rt_table_from(ptr {}, ptr {d})",
                a.op
            ));
            return Ok(V { op: r, ty: t });
        }
        let Some((e, key, v)) = keyed(&a.ty) else {
            return refuse();
        };
        let (h, kind) = (a.op.clone(), kind(&a.ty));
        match (name, vals.get(1)) {
            ("len" | "is_empty", _) => {
                let n = self.t();
                self.line(&format!("{n} = call i64 @agl_rt_{kind}_len(ptr {h})"));
                if name == "len" {
                    return Ok(V { op: n, ty: INT });
                }
                let r = self.t();
                self.line(&format!("{r} = icmp eq i64 {n}, 0"));
                Ok(V {
                    op: r,
                    ty: ValTy::Bool,
                })
            }
            ("first" | "last", _) => self.tree_end(&a, name == "last"),
            ("get" | "has", Some(k)) => {
                let d = self.desc(&a.ty, ord, loc)?;
                let kp = self.spill(k)?;
                let at = self.t();
                self.line(&format!(
                    "{at} = call ptr @agl_rt_{kind}_get(ptr {h}, ptr {d}, ptr {kp})"
                ));
                let ok = self.t();
                self.line(&format!("{ok} = icmp ne ptr {at}, null"));
                match (name, v) {
                    ("has", _) => Ok(V {
                        op: ok,
                        ty: ValTy::Bool,
                    }),
                    (_, Some(vt)) => self.handed_out(&ok, &at, &e, &vt),
                    _ => refuse(),
                }
            }
            ("keys" | "values" | "entries" | "to_list", _) => {
                let whole = e.clone();
                let (part, off) = match (name, &v) {
                    ("keys", Some(_)) => (key, "0".to_string()),
                    ("values", Some(vt)) => {
                        let off = self.voff(&e, true)?;
                        (vt.clone(), off)
                    }
                    ("entries", Some(_)) | ("to_list", None) => (e, "0".to_string()),
                    _ => return refuse(),
                };
                let size = self.esize(&part)?;
                let r = self.retain_fn(&part);
                // A tree's nodes hold no size to step by.
                let step = match kind {
                    "table" => format!("i64 {}, ", self.esize(&whole)?),
                    _ => String::new(),
                };
                let out = self.t();
                self.line(&format!(
                    "{out} = call ptr @agl_rt_{kind}_list(ptr {h}, {step}i64 {off}, i64 {size}, ptr {r})"
                ));
                Ok(V {
                    op: out,
                    ty: ValTy::List(Box::new(part)),
                })
            }
            ("union" | "intersect" | "minus", Some(b)) if v.is_none() => {
                let d = self.desc(&a.ty, ord, loc)?;
                let out = self.t();
                let call = match name {
                    "union" => format!("@agl_rt_table_union(ptr {h}, ptr {}, ptr {d})", b.op),
                    _ => format!(
                        "@agl_rt_table_filter(ptr {h}, ptr {}, ptr {d}, i1 zeroext {})",
                        b.op,
                        name == "intersect"
                    ),
                };
                self.line(&format!("{out} = call ptr {call}"));
                Ok(V { op: out, ty: a.ty })
            }
            _ => refuse(),
        }
    }

    /// `insert`, `remove` or `pop` on the tree or table in the receiver's
    /// slot.
    fn tree_write(
        &mut self,
        owner: &str,
        name: &str,
        args: &[Arg],
        loc: Loc,
        ord: Option<OrdBy>,
    ) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let Some(recv) = args.first() else {
            return refuse();
        };
        let path = self.mut_path(recv, loc)?;
        // The place of a sorted type is the place of the tree in it.
        let Some(t) = self.m.tree_ty(&path.ty) else {
            return refuse();
        };
        let Some((_, key, v)) = keyed(&t) else {
            return refuse();
        };
        let mut vals = Vec::new();
        let mut held = Vec::new();
        for (k, a) in args.iter().enumerate().skip(1) {
            let Arg::Value(x) = a else {
                return refuse();
            };
            let w = match (k, &v) {
                (2, Some(vt)) => vt.clone(),
                _ => key.clone(),
            };
            let x_v = self.eval(x, Some(&w))?;
            if matches!(x_v.ty, ValTy::Never) {
                self.unhold_all(held, false)?;
                return Ok(V::never());
            }
            let x_v = self.coerce(x_v, &w, Some(loc))?;
            // `insert` owns its arguments; `remove` reads its key. Either
            // way one made here is held while a later argument runs.
            let x_v = if name == "insert" {
                let x_v = self.own(x, x_v)?;
                held.push(self.hold(&x_v)?);
                x_v
            } else {
                if self.made(x, &x_v) {
                    held.push(self.hold(&x_v)?);
                }
                x_v
            };
            vals.push(x_v);
        }
        // The place is walked once the arguments are made (BK-77), and
        // marked after the write when its last box is (GT-7).
        let (slot, last) = self.place_at(&path);
        let r = self.tree_put(owner, name, (&slot, &t), &vals, loc, ord);
        if r.as_ref().is_ok_and(|v| !matches!(v.ty, ValTy::Never)) {
            self.mark_place(last.as_deref(), &slot, &path.ty);
        }
        // What `insert` took is the receiver's; a key `remove` read goes.
        let live = name == "remove" && r.as_ref().is_ok_and(|v| !matches!(v.ty, ValTy::Never));
        self.unhold_all(held, live)?;
        r
    }

    /// `insert` or `remove` of `vals`, or `pop`, on the tree or table of
    /// type `t` in `slot`.
    fn tree_put(
        &mut self,
        owner: &str,
        name: &str,
        (slot, t): (&str, &ValTy),
        vals: &[V],
        loc: Loc,
        ord: Option<OrdBy>,
    ) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}`"), Some(loc));
        let Some((e, _, v)) = keyed(t) else {
            return refuse();
        };
        let (d, kind) = (self.desc(t, ord, loc)?, kind(t));
        let el = self.lty(&e)?;
        match (name, vals) {
            ("insert", [k, val]) => {
                let (a, b) = (self.t(), self.t());
                self.line(&format!(
                    "{a} = insertvalue {el} undef, {} {}, 0",
                    self.lty(&k.ty)?,
                    k.op
                ));
                self.line(&format!(
                    "{b} = insertvalue {el} {a}, {} {}, 1",
                    self.lty(&val.ty)?,
                    val.op
                ));
                let p = self.spill(&V { op: b, ty: e })?;
                self.line(&format!(
                    "call void @agl_rt_{kind}_insert(ptr {slot}, ptr {d}, ptr {p})"
                ));
                Ok(V::unit())
            }
            ("insert", [x]) => {
                let p = self.spill(x)?;
                self.line(&format!(
                    "call void @agl_rt_{kind}_insert(ptr {slot}, ptr {d}, ptr {p})"
                ));
                Ok(V::unit())
            }
            // A table's alone: the checker finds none on a sorted type. The
            // entry moves out of it, with the counts it had.
            ("pop", []) => {
                let out = self.alloca(&el);
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_{kind}_pop(ptr {slot}, ptr {d}, ptr {out})"
                ));
                let x = self.load(e.clone(), &out)?;
                self.option(e, &ok, &x)
            }
            ("remove", [k]) => {
                let kp = self.spill(k)?;
                let out = self.alloca(&el);
                let ok = self.t();
                self.line(&format!(
                    "{ok} = call i1 @agl_rt_{kind}_remove(ptr {slot}, ptr {d}, ptr {kp}, ptr {out})"
                ));
                // The entry moved out of it: its key is released, its
                // value handed out with the count it had.
                let (yes, join) = (self.label("removed"), self.label("removedend"));
                self.line(&format!("br i1 {ok}, label %{yes}, label %{join}"));
                self.start(&yes);
                let kt = match v {
                    Some(_) => match &e {
                        ValTy::Tuple(ts) => ts.first().cloned().unwrap_or(ValTy::Unit),
                        _ => ValTy::Unit,
                    },
                    None => e.clone(),
                };
                self.release_at(&out, &kt)?;
                self.br(&join);
                self.start(&join);
                match v {
                    Some(vt) => {
                        let vp = self.t();
                        self.line(&format!(
                            "{vp} = getelementptr {el}, ptr {out}, i32 0, i32 1"
                        ));
                        let x = self.load(vt.clone(), &vp)?;
                        self.option(vt, &ok, &x)
                    }
                    None => Ok(V::unit()),
                }
            }
            _ => refuse(),
        }
    }
}
