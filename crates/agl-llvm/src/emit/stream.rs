//! `std.stream` readers over memory and package sources (DOC-SPEC 13,
//! "Streams"; design 743), each a call into `agl-rt`'s `stream.rs`. A
//! `Reader` and a `Memory` are pointers to counted runtime objects; the
//! buffer and line logic is the runtime's. A package source is boxed into
//! the reader with its type's fill thunk, a helper that calls the
//! package `fill` and catches a trap in it (design 712). A member's `Err`
//! starts its return trace at the call (AR-2).

use super::helper::Helper;
use super::{Fn, R, Site, V, no};
use agl_ir::{FuncId, Loc, Shape, StreamImpl, ValTy};

/// Runtime codes (`agl-rt` `stream.rs`).
const NONE: i32 = 0;
const SOME: i32 = 1;
const ERR: i32 = 2;
const CONTRACT: i32 = 3;
const NOT_UTF8: i32 = 4;
const TRAP: i32 = 5;

/// What a fill thunk returns besides a buffer length.
const FILL_NONE: i64 = -1;
const FILL_ERR: i64 = -2;
const FILL_TRAP: i64 = -3;

/// The buffer a reader has unless `sized` says (ST-3).
const BUFFER: i64 = 8192;

impl Fn<'_, '_> {
    /// `owner.name` of `stream`, `Reader` or `Memory` on the evaluated
    /// arguments `vals`; `source` is the package source a maker is made
    /// over. The members outside design 743 are refused (#749).
    pub(super) fn stream_member(
        &mut self,
        owner: &str,
        name: &str,
        vals: &[V],
        loc: Loc,
        source: Option<StreamImpl>,
    ) -> R<V> {
        match (owner, name, vals) {
            ("stream", "memory", [data]) if data.ty == ValTy::Bytes => {
                let p = self.spill(data)?;
                let m = self.t();
                self.line(&format!("{m} = call ptr @agl_rt_memory(ptr {p})"));
                Ok(V {
                    op: m,
                    ty: ValTy::Memory,
                })
            }
            ("Reader", "over", [src]) => {
                self.reader_over(name, src, &BUFFER.to_string(), source, loc)
            }
            ("Reader", "sized", [src, size]) => {
                let size = size.op.clone();
                self.reader_over(name, src, &size, source, loc)
            }
            ("Reader", "read", [r, max]) if r.ty == ValTy::Reader => {
                let call = format!("@agl_rt_reader_read(ptr {}, i64 {}", r.op, max.op);
                self.reader_read(&call, ValTy::Bytes, Site::Read, loc)
            }
            ("Reader", "read_line", [r]) if r.ty == ValTy::Reader => {
                let call = format!("@agl_rt_reader_read_line(ptr {}", r.op);
                self.reader_read(&call, ValTy::Str, Site::ReadLine, loc)
            }
            ("Reader", "close", [r]) if r.ty == ValTy::Reader => {
                self.line(&format!("call void @agl_rt_reader_close(ptr {})", r.op));
                Ok(V::unit())
            }
            _ => no(format!("`{owner}.{name}`"), Some(loc)),
        }
    }

    /// `Reader.over` or `Reader.sized` (`name`) of `src` with a buffer of
    /// `size` bytes: a `Memory`, or a package value boxed into the reader
    /// with an owner of its own. Any other source is refused, never read
    /// as a `Memory`.
    fn reader_over(
        &mut self,
        name: &str,
        src: &V,
        size: &str,
        source: Option<StreamImpl>,
        loc: Loc,
    ) -> R<V> {
        let r = self.t();
        match (&src.ty, source) {
            (ValTy::Memory, _) => {
                self.line(&format!(
                    "{r} = call ptr @agl_rt_reader_memory(ptr {}, i64 {size})",
                    src.op
                ));
            }
            (ValTy::Named { .. }, Some(StreamImpl::Source { fill })) => {
                let t = src.ty.clone();
                let thunk = self.m.helper(Helper::Fill(fill), &t);
                self.retain(src)?;
                let (l, bytes) = self.m.layout(&t, 0)?;
                let b = self.t();
                // A box is `{ i64 count, payload }`, owned by the reader.
                self.line(&format!("{b} = call ptr @agl_rt_alloc(i64 {})", bytes + 8));
                self.line(&format!("store i64 1, ptr {b}"));
                let pay = self.t();
                self.line(&format!("{pay} = getelementptr i8, ptr {b}, i64 8"));
                self.line(&format!("store {l} {}, ptr {pay}", src.op));
                let drop = if self.m.counted(&t) {
                    self.m.helper(Helper::BoxDrop, &t)
                } else {
                    "null".into()
                };
                self.line(&format!(
                    "{r} = call ptr @agl_rt_reader_package(ptr {b}, ptr {drop}, ptr {thunk}, i64 {size})"
                ));
            }
            (t, _) => {
                let t = self.m.show_ty(t);
                return no(format!("`Reader.{name}` over a `{t}` source"), Some(loc));
            }
        }
        Ok(V {
            op: r,
            ty: ValTy::Reader,
        })
    }

    /// `stream.Error | Cancelled`, in the checker's order.
    fn stream_error_ty(&self, loc: Loc) -> R<ValTy> {
        let Some(e) = self.m.prog.std_type("stream.Error") else {
            return no("`stream.Error`", Some(loc));
        };
        Ok(ValTy::Union(vec![
            ValTy::Named {
                ty: self.m.prog.prelude.cancelled,
                args: Vec::new(),
            },
            ValTy::Named {
                ty: e,
                args: Vec::new(),
            },
        ]))
    }

    /// `stream.Failed(reason)` as `stream.Error | Cancelled`.
    fn failed(&mut self, reason: &[u8], err: &ValTy, loc: Loc) -> R<V> {
        let Some(e) = self.m.prog.std_type("stream.Error") else {
            return no("`stream.Error`", Some(loc));
        };
        let info = self.m.type_info(e)?;
        let Shape::Sum(vs) = &info.shape else {
            return no("`stream.Error`", Some(loc));
        };
        let Some(v) = vs.iter().position(|v| v.name == "Failed") else {
            return no("`stream.Failed`", Some(loc));
        };
        let et = ValTy::Named {
            ty: e,
            args: Vec::new(),
        };
        let s = self.lit(reason);
        let ev = self.build(&et, Some(v), &[s])?;
        self.coerce(ev, err, Some(loc))
    }

    /// A read through runtime call `call` (its arguments before `out`,
    /// `err` and the site), giving `Result<Option<payload>, stream.Error |
    /// Cancelled>`; a trap in a package `fill` is raised again here.
    fn reader_read(&mut self, call: &str, payload: ValTy, site: Site, loc: Loc) -> R<V> {
        let err = self.stream_error_ty(loc)?;
        let el = self.lty(&err)?;
        let out = self.alloca("%str");
        let errp = self.alloca(&el);
        let at = self.m.loc(loc);
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 {call}, ptr {out}, ptr {errp}, i32 {at})"
        ));
        let trapped = self.t();
        self.line(&format!("{trapped} = icmp eq i32 {st}, {TRAP}"));
        let (bad, fine) = (self.label("filltrap"), self.label("read"));
        self.line(&format!("br i1 {trapped}, label %{bad}, label %{fine}"));
        self.start(&bad);
        let p = self.t();
        self.line(&format!("{p} = call i1 @agl_rt_pending()"));
        self.raise()?;
        self.start(&fine);
        let opt = ValTy::Named {
            ty: self.m.prog.prelude.option,
            args: vec![payload.clone()],
        };
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![opt.clone(), err.clone()],
        };
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let done = self.label("readdone");
        let codes = [NONE, SOME, ERR, CONTRACT, NOT_UTF8];
        let labels: Vec<String> = codes.iter().map(|_| self.label("readcase")).collect();
        let cases: Vec<String> = codes
            .iter()
            .zip(&labels)
            .skip(1)
            .map(|(c, l)| format!("i32 {c}, label %{l}"))
            .collect();
        let first = labels.first().cloned().unwrap_or_default();
        self.line(&format!(
            "switch i32 {st}, label %{first} [ {} ]",
            cases.join(" ")
        ));
        let trace = at * super::SITE_KINDS + site as usize;
        for (code, l) in codes.iter().zip(&labels) {
            self.start(l);
            let r = match *code {
                NONE => {
                    let o = self.build(&opt, Some(1), &[])?;
                    self.build(&res, Some(0), &[o])?
                }
                SOME => {
                    let v = self.load(payload.clone(), &out)?;
                    let o = self.build(&opt, Some(0), &[v])?;
                    self.build(&res, Some(0), &[o])?
                }
                _ => {
                    let e = match *code {
                        ERR => self.load(err.clone(), &errp)?,
                        CONTRACT => self.failed(b"fill broke its contract", &err, loc)?,
                        _ => self.failed(b"not UTF-8 text", &err, loc)?,
                    };
                    self.build(&res, Some(1), &[e])?
                }
            };
            self.line(&format!("store {rl} {}, ptr {slot}", r.op));
            if !matches!(*code, NONE | SOME) {
                let tp = self.t();
                self.line(&format!(
                    "{tp} = getelementptr {rl}, ptr {slot}, i32 0, i32 2"
                ));
                self.line(&format!("call void @agl_trace_push(ptr {tp}, i32 {trace})"));
            }
            self.br(&done);
        }
        self.start(&done);
        self.load(res, &slot)
    }

    /// The body of the fill thunk of package source type `t`, whose
    /// `fill` is `fill`: `i64 (ptr %v, ptr %out, i64 %max, ptr %err, i32
    /// %site)` to `%r`. It calls `fill` with the value at `%v`, an empty
    /// buffer (ST-4) and `%max` in a frame opened at `%site`, the member's
    /// call, and gives the buffer's length with the buffer at `%out`
    /// (ST-5), `-1` for `Ok(None)`, or `-2` with the error at `%err`. The
    /// runtime calls it and no trap unwinds through the runtime: a trap is
    /// caught here, noted pending, and gives `-3` (design 712).
    pub(super) fn fill_body(&mut self, t: &ValTy, fill: FuncId) -> R<()> {
        let callee = self.m.func(fill)?;
        let contracted = callee.contract.is_some();
        let Some(rt) = callee.types.as_ref().map(|ts| ts.ret.clone()) else {
            return no(
                format!("`{}`, which lowering does not type", callee.name),
                None,
            );
        };
        let loc = callee.loc;
        let err = self.stream_error_ty(loc)?;
        let ValTy::Named { args, .. } = &rt else {
            return no(format!("the `fill` of `{}`", self.m.show_ty(t)), Some(loc));
        };
        if args.get(1) != Some(&err) {
            return no(
                format!("the `fill` of `{}` with this error type", self.m.show_ty(t)),
                Some(loc),
            );
        }
        let rl = self.lty(&rt)?;
        let el = self.lty(&err)?;
        let buf = self.alloca("%str");
        self.line(&format!("store %str zeroinitializer, ptr {buf}"));
        let extra = if contracted { ", i32 %site, i64 0" } else { "" };
        let deep = self.t();
        self.line(&format!("{deep} = call i1 @agl_rt_push(i32 %site)"));
        let (go, ok) = (self.label("go"), self.label("ok"));
        let (caught, failed, done) = (
            self.label("caught"),
            self.label("failed"),
            self.label("done"),
        );
        self.line(&format!("br i1 {deep}, label %{failed}, label %{go}"));
        self.start(&go);
        let o = self.t();
        self.line(&format!(
            "{o} = invoke {rl} @f{fill}(ptr %v, ptr {buf}, i64 %max{extra}) to label %{ok} unwind label %{caught}"
        ));
        self.start(&ok);
        self.line("call void @agl_rt_pop()");
        let res = V { op: o, ty: rt };
        let tag = self.tag(&res)?;
        let (okl, errl, some, none) = (
            self.label("filled"),
            self.label("fillerr"),
            self.label("fillsome"),
            self.label("fillnone"),
        );
        let is_ok = self.t();
        self.line(&format!("{is_ok} = icmp eq i32 {tag}, 0"));
        self.line(&format!("br i1 {is_ok}, label %{okl}, label %{errl}"));
        self.start(&okl);
        let opt = self.payload(&res, 0)?;
        let otag = self.tag(&opt)?;
        let is_some = self.t();
        self.line(&format!("{is_some} = icmp eq i32 {otag}, 0"));
        self.line(&format!("br i1 {is_some}, label %{some}, label %{none}"));
        self.start(&some);
        let b = self.t();
        self.line(&format!("{b} = load %str, ptr {buf}"));
        self.line(&format!("store %str {b}, ptr %out"));
        let n = self.t();
        self.line(&format!("{n} = extractvalue %str {b}, 2"));
        self.line(&format!("store i64 {n}, ptr %r"));
        self.br(&done);
        self.start(&none);
        self.release_at(&buf, &ValTy::Bytes)?;
        self.line(&format!("store i64 {FILL_NONE}, ptr %r"));
        self.br(&done);
        self.start(&errl);
        let e = self.payload(&res, 1)?;
        self.line(&format!("store {el} {}, ptr %err", e.op));
        self.release_at(&buf, &ValTy::Bytes)?;
        self.line(&format!("store i64 {FILL_ERR}, ptr %r"));
        self.br(&done);
        self.start(&caught);
        let lp = self.t();
        self.line(&format!("{lp} = landingpad {{ ptr, i32 }} catch ptr null"));
        self.release_at(&buf, &ValTy::Bytes)?;
        self.br(&failed);
        self.start(&failed);
        self.line("call void @agl_rt_set_pending()");
        self.line(&format!("store i64 {FILL_TRAP}, ptr %r"));
        self.br(&done);
        self.start(&done);
        self.eh = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `agl-rt` `stream.rs` returns these codes.
    #[test]
    fn codes_keep_the_numbers_the_runtime_returns() {
        assert_eq!(
            (NONE, SOME, ERR, CONTRACT, NOT_UTF8, TRAP),
            (0, 1, 2, 3, 4, 5)
        );
        assert_eq!((FILL_NONE, FILL_ERR, FILL_TRAP), (-1, -2, -3));
    }
}
