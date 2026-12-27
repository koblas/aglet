//! `update` on `List` and `Map` (DOC-SPEC 13, "Changing an item in place";
//! design 999). The body, whose one parameter is `mut`, gets the address
//! of the item in the collection's buffer, which is this owner's alone by
//! then (DOC-SPEC 10 rule 3): nothing moves, so a trap leaves the item as
//! the body left it. The address stays good for the whole call: the place
//! is lent, and a body that names the collection captured an owner of its
//! own, whose buffer is another one.

use super::list::{PlacePath, Written};
use super::{Fn, R, V, no, table};
use agl_ir::{Arg, IntTy, Loc, ValTy};

const INT: ValTy = ValTy::Int(IntTy::Int);

impl Fn<'_, '_> {
    /// `List.update` or `Map.update` on the collection at `path`: `Some`
    /// of the body's result, or `None` for an index or a key that is
    /// missing, which copies nothing.
    pub(super) fn update_item(&mut self, path: &PlacePath, args: &[Arg], loc: Loc) -> R<V> {
        let refuse = || no("`update` with these arguments", Some(loc));
        let [_, Arg::Value(key), Arg::Value(body)] = args else {
            return refuse();
        };
        let (key_ty, item) = match &path.ty {
            ValTy::List(e) => (INT, (**e).clone()),
            ValTy::Map(k, v) => ((**k).clone(), (**v).clone()),
            _ => return refuse(),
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
        let read = self.place_read(path);
        let mut found = None;
        let ok = match &path.ty {
            ValTy::List(_) => {
                let l = self.t();
                self.line(&format!("{l} = load ptr, ptr {read}"));
                let n = self.list_len(&l);
                self.in_range(&k.op, &n)
            }
            t => {
                let entry = if path.boxed() {
                    let h = self.t();
                    self.line(&format!("{h} = load ptr, ptr {read}"));
                    self.entry("get", &h, t, &k, loc)?
                } else {
                    let e = self.entry("at", &read, t, &k, loc)?;
                    found = Some(e.clone());
                    e
                };
                let ok = self.t();
                self.line(&format!("{ok} = icmp ne ptr {entry}, null"));
                ok
            }
        };
        let rl = self.lty(&ret)?;
        let out = self.alloca(&rl);
        let (hit, join) = (self.label("update"), self.label("updated"));
        self.line(&format!("br i1 {ok}, label %{hit}, label %{join}"));
        self.start(&hit);
        let (slot, last) = self.place_at(path);
        let (buffer, at) = match &path.ty {
            ValTy::List(e) => {
                let l = self.unique(&slot, e, None)?;
                let at = self.elem_ptr_of(&l, e, &k.op)?;
                (l, at)
            }
            t => {
                let entry = match found {
                    Some(e) => e,
                    None => self.entry("at", &slot, t, &k, loc)?,
                };
                let (h, at) = (self.t(), self.t());
                self.line(&format!("{h} = load ptr, ptr {slot}"));
                let el = self.lty(&ValTy::Tuple(vec![key_ty, item.clone()]))?;
                self.line(&format!(
                    "{at} = getelementptr {el}, ptr {entry}, i32 0, i32 1"
                ));
                (h, at)
            }
        };
        // Marked now, a buffer under a marked box marks what the body
        // stores in it, on a trap too (GT-7).
        self.mark_place(last.as_deref(), &slot, &path.ty);
        let x = V {
            op: at.clone(),
            ty: item.clone(),
        };
        let written = [Written {
            at,
            last: Some(buffer),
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
