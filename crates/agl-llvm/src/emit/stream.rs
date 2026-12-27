//! `std.stream` readers over memory, package sources and other readers
//! (DOC-SPEC 13, "Streams"; designs 743, 749), each a call into `agl-rt`'s `stream.rs`. A
//! `Reader` and a `Memory` are pointers to counted runtime objects; the
//! buffer and line logic is the runtime's. A package source is boxed into
//! a stepped reader: a member over it runs in a driver loop that calls
//! the fill thunk of the reader's innermost source directly whenever the
//! runtime gives `NEED` (design 759). The thunk calls the package `fill`
//! and catches a trap in it (design 712); `boxed()` hands it to the
//! runtime instead, the one indirect call DOC-SPEC 13 allows. A member's
//! `Err` starts its return trace at the call (AR-2).

use super::helper::Helper;
use super::task::CALL_STRIP;
use super::{Fn, R, Site, V, no};
use agl_ir::{Arg, FuncId, IntTy, Loc, Shape, StreamImpl, ValTy};

/// Runtime codes (`agl-rt` `stream.rs`).
const NONE: i32 = 0;
const SOME: i32 = 1;
const ERR: i32 = 2;
const CONTRACT: i32 = 3;
const NOT_UTF8: i32 = 4;
const TRAP: i32 = 5;
const ENDED: i32 = 6;
const TOO_LONG: i32 = 7;
/// A writer member's `Ok`, and its kept error copied out (design 757).
const OK: i32 = 0;
const KEPT: i32 = 8;
/// A stepped package reader needs its `fill` called (design 759).
const NEED: i32 = 16;

/// The stop for a [`NEED`] that reaches a call with no driver.
const UNDRIVEN: &str = "internal error: a stream read needs a fill no code calls";

/// The step driver of a reader call: the reader, and the `fill` of its
/// innermost package source, which the driver calls directly.
type Drive<'a> = Option<(&'a str, FuncId)>;

/// The `fill` of a package source, if `stream` is one.
fn source_fill(stream: Option<StreamImpl>) -> Option<FuncId> {
    match stream {
        Some(StreamImpl::Source { fill }) => Some(fill),
        _ => None,
    }
}

const INT: ValTy = ValTy::Int(IntTy::Int);

/// What a read's `SOME` and `NONE` give as its `Ok` value.
enum Got<'a> {
    /// `Option<payload>`, the payload read from `out`.
    Maybe(ValTy),
    /// The `Bytes` read from `out`; the read never gives `NONE`.
    Bytes,
    /// `Option<Int>`, the count: the bytes replace the `Bytes` at `slot`,
    /// released first when the slot is `owned`, and `NONE` empties it.
    Into { slot: &'a str, owned: bool },
}

/// What a read's codes past `NOT_UTF8` mean.
#[derive(Clone, Copy)]
enum Short<'a> {
    Never,
    /// `ENDED`: `stream.Ended` (ST-11).
    Ended,
    /// `TOO_LONG`: `Failed("more than <max> bytes")` (ST-9).
    Past(&'a V),
}

/// The `stream.Failed` reasons for `CONTRACT` and `NOT_UTF8`, shared by
/// `Reader.read` and the reading tasks.
const CONTRACT_REASON: &[u8] = b"fill broke its contract";
pub(super) const NOT_UTF8_REASON: &[u8] = b"not UTF-8 text";

/// What a fill thunk returns besides a buffer length.
const FILL_NONE: i64 = -1;
const FILL_ERR: i64 = -2;
const FILL_TRAP: i64 = -3;

/// The buffer a reader or writer has unless `sized` says (ST-3), and the
/// most `copy_to` reads at a time, passed to `agl_rt_copy_to`.
pub(super) const BUFFER: i64 = 8192;

/// The environment of a reading task: count, drop function, `taken`, the
/// reader and the `Sender` (the captures [`Helper::TakenEnvDrop`] sees),
/// then `max:` and the call's location index.
const PUMP_ENV: &str = "{ i64, ptr, i8, ptr, ptr, i64, i32 }";

/// [`PUMP_ENV`]'s fields.
const ENV_TAKEN: usize = 2;
const ENV_READER: usize = 3;
const ENV_SENDER: usize = 4;
const ENV_MAX: usize = 5;
const ENV_SITE: usize = 6;

impl Fn<'_, '_> {
    /// `owner.name` of `stream`, `Reader`, `Memory` or `Writer` on the
    /// evaluated arguments `vals`; `source` is the package source a maker
    /// is made over, or for a reader member the reader's innermost one,
    /// whose `fill` the member's driver calls. Other members are refused.
    pub(super) fn stream_member(
        &mut self,
        owner: &str,
        name: &str,
        vals: &[V],
        loc: Loc,
        source: Option<StreamImpl>,
    ) -> R<V> {
        let fill = source_fill(source);
        let drive = match vals.first() {
            Some(r) if owner == "Reader" && r.ty == ValTy::Reader => {
                fill.map(|f| (r.op.as_str(), f))
            }
            _ => None,
        };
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
                self.reader_read(
                    &call,
                    Got::Maybe(ValTy::Bytes),
                    Short::Never,
                    Site::Read,
                    loc,
                    drive,
                )
            }
            ("Reader", "read_line", [r]) if r.ty == ValTy::Reader => {
                let call = format!("@agl_rt_reader_read_line(ptr {}", r.op);
                self.reader_read(
                    &call,
                    Got::Maybe(ValTy::Str),
                    Short::Never,
                    Site::ReadLine,
                    loc,
                    drive,
                )
            }
            ("Reader", "peek", [r, count]) if r.ty == ValTy::Reader => {
                let call = format!("@agl_rt_reader_peek(ptr {}, i64 {}", r.op, count.op);
                self.reader_read(&call, Got::Bytes, Short::Never, Site::Peek, loc, drive)
            }
            ("Reader", "read_exact", [r, count]) if r.ty == ValTy::Reader => {
                let call = format!("@agl_rt_reader_read_exact(ptr {}, i64 {}", r.op, count.op);
                let short = Short::Ended;
                self.reader_read(&call, Got::Bytes, short, Site::ReadExact, loc, drive)
            }
            ("Reader", "read_until", [r, d, max]) if r.ty == ValTy::Reader => {
                let ValTy::Int(it) = d.ty else {
                    return no("`Reader.read_until` with this delimiter", Some(loc));
                };
                let d = self.widen64(d, it)?;
                let call = format!(
                    "@agl_rt_reader_read_until(ptr {}, i64 {d}, i64 {}",
                    r.op, max.op
                );
                let got = Got::Maybe(ValTy::Bytes);
                self.reader_read(&call, got, Short::Never, Site::ReadUntil, loc, drive)
            }
            ("Reader", "read_all", [r, max]) if r.ty == ValTy::Reader => {
                let call = format!("@agl_rt_reader_read_all(ptr {}, i64 {}", r.op, max.op);
                let short = Short::Past(max);
                self.reader_read(&call, Got::Bytes, short, Site::ReadAll, loc, drive)
            }
            // A boxed reader is the reader, its innermost package source
            // given its fill thunk to call from now on: the one indirect
            // call per refill (BK-51). The result is one more owner.
            ("Reader", "boxed", [r]) if r.ty == ValTy::Reader => {
                if let Some(fill) = fill {
                    let thunk = self.fill_thunk(fill)?;
                    self.line(&format!(
                        "call void @agl_rt_reader_boxed(ptr {}, ptr {thunk})",
                        r.op
                    ));
                }
                self.retain(r)?;
                Ok(r.clone())
            }
            ("Reader", "close", [r]) if r.ty == ValTy::Reader => {
                self.line(&format!("call void @agl_rt_reader_close(ptr {})", r.op));
                Ok(V::unit())
            }
            ("Reader", "copy_to", [r, w]) if r.ty == ValTy::Reader && w.ty == ValTy::Writer => {
                // Read a default buffer at a time (`agl-rt` `agl_rt_copy_to`).
                let call = format!("@agl_rt_copy_to(ptr {}, ptr {}, i64 {BUFFER}", r.op, w.op);
                self.writer_call(&call, true, Site::CopyTo, loc, drive)
            }
            ("Writer", "over", [snk]) => self.writer_over(snk, source, loc),
            ("Writer", "write" | "write_string", [w, data])
                if w.ty == ValTy::Writer && matches!(data.ty, ValTy::Bytes | ValTy::Str) =>
            {
                let site = match name {
                    "write" => Site::Write,
                    _ => Site::WriteString,
                };
                let p = self.spill(data)?;
                let call = format!("@agl_rt_writer_write(ptr {}, ptr {p}", w.op);
                self.writer_call(&call, false, site, loc, None)
            }
            ("Writer", "flush", [w]) if w.ty == ValTy::Writer => {
                let call = format!("@agl_rt_writer_flush(ptr {}", w.op);
                self.writer_call(&call, false, Site::Flush, loc, None)
            }
            ("Writer", "finish", [w]) if w.ty == ValTy::Writer => {
                let call = format!("@agl_rt_writer_finish(ptr {}", w.op);
                self.writer_call(&call, false, Site::Finish, loc, None)
            }
            // As `Reader.boxed`: every package drain is already an
            // indirect call (BK-51, BK-52).
            ("Writer", "boxed", [w]) if w.ty == ValTy::Writer => {
                self.retain(w)?;
                Ok(w.clone())
            }
            _ => no(format!("`{owner}.{name}`"), Some(loc)),
        }
    }

    /// The body of a [`Helper::Maker`] of function type `t`, and its
    /// signature: the stream made over the taken `%a0` as the direct call
    /// makes it, which takes an owner of its own, then `%a0` released, as
    /// the thunk owned it (BK-55). The makers cannot trap once checked.
    pub(super) fn maker_body(
        &mut self,
        t: &ValTy,
        writer: bool,
        sized: bool,
        stream: Option<StreamImpl>,
    ) -> R<String> {
        let Some((_, src)) = (match t {
            ValTy::Fn(ps, _) => ps.first(),
            _ => None,
        }) else {
            return no("a stream maker of this type as a value", None);
        };
        let sl = self.lty(src)?;
        let v = V {
            op: "%a0".into(),
            ty: src.clone(),
        };
        let loc = self.f.loc;
        let made = match (writer, sized) {
            (true, _) => self.writer_over(&v, stream, loc)?,
            (false, true) => self.reader_over("sized", &v, "%a1", stream, loc)?,
            (false, false) => self.reader_over("over", &v, &BUFFER.to_string(), stream, loc)?,
        };
        self.release(&v)?;
        self.line(&format!("store ptr {}, ptr %r", made.op));
        let size = if sized { ", i64 %a1" } else { "" };
        Ok(format!("ptr @h{{k}}(ptr %env, i32 %site, {sl} %a0{size})"))
    }

    /// `Writer.over` of `snk`: a `Writer`, or a package value boxed into
    /// the writer with an owner of its own and its type's drain and finish
    /// thunks. Any other sink is refused, never read as a package (BK-4).
    fn writer_over(&mut self, snk: &V, sink: Option<StreamImpl>, loc: Loc) -> R<V> {
        let err = self.stream_error_ty(loc)?;
        let (_, eb) = self.m.layout(&err, 0)?;
        let (er, ed) = (self.retain_fn(&err), self.release_fn(&err));
        let tail = format!("i64 {BUFFER}, i64 {eb}, ptr {er}, ptr {ed}");
        let w = self.t();
        match (&snk.ty, sink) {
            (ValTy::Writer, _) => {
                self.line(&format!(
                    "{w} = call ptr @agl_rt_writer_writer(ptr {}, {tail})",
                    snk.op
                ));
            }
            (ValTy::Named { .. }, Some(StreamImpl::Sink { drain, finish })) => {
                let t = snk.ty.clone();
                let d = self.m.helper(Helper::Drain(drain), &t);
                let f = self.m.helper(Helper::Finish(finish), &t);
                let (b, drop) = self.box_value(snk)?;
                self.line(&format!(
                    "{w} = call ptr @agl_rt_writer_package(ptr {b}, ptr {drop}, ptr {d}, ptr {f}, {tail})"
                ));
            }
            (t, _) => {
                let t = self.m.show_ty(t);
                return no(format!("`Writer.over` over a `{t}` sink"), Some(loc));
            }
        }
        Ok(V {
            op: w,
            ty: ValTy::Writer,
        })
    }

    /// A box `{ i64 count, payload }` holding a new owner of package value
    /// `v`, and the drop of its payload (`null` when it holds no count).
    fn box_value(&mut self, v: &V) -> R<(String, String)> {
        let t = v.ty.clone();
        self.retain(v)?;
        let (l, bytes) = self.m.layout(&t, 0)?;
        let b = self.t();
        self.line(&format!("{b} = call ptr @agl_rt_alloc(i64 {})", bytes + 8));
        self.line(&format!("store i64 1, ptr {b}"));
        let pay = self.t();
        self.line(&format!("{pay} = getelementptr i8, ptr {b}, i64 8"));
        self.line(&format!("store {l} {}, ptr {pay}", v.op));
        let drop = if self.m.counted(&t) {
            self.m.helper(Helper::BoxDrop, &t)
        } else {
            "null".into()
        };
        Ok((b, drop))
    }

    /// A writer member through runtime call `call` (its arguments before
    /// `err` and the site), giving `Result<(), stream.Error | Cancelled>`,
    /// or with `count` (`copy_to`) `Result<Natural, …>`, the count read
    /// from an `out` slot passed before `err`. A kept error (`KEPT`) is a
    /// copy this result takes an owner of; a trap in a package `fill`,
    /// `drain` or `finish` is raised again here. `copy_to`'s reads run
    /// under `drive`. Not a switch point.
    fn writer_call(
        &mut self,
        call: &str,
        count: bool,
        site: Site,
        loc: Loc,
        drive: Drive<'_>,
    ) -> R<V> {
        let err = self.stream_error_ty(loc)?;
        let el = self.lty(&err)?;
        let out = if count {
            Some(self.alloca("i64"))
        } else {
            None
        };
        let errp = self.alloca(&el);
        let at = self.m.loc(loc);
        let outarg = out
            .as_ref()
            .map(|o| format!("ptr {o}, "))
            .unwrap_or_default();
        let full = format!("call i32 {call}, {outarg}ptr {errp}, i32 {at})");
        // `copy_to` reads: a `NEED` no driver took stops the program; a
        // driven call loops until its code is not `NEED`.
        let undriven = (count && drive.is_none()).then(|| self.label("undriven"));
        let st = self.driven(&full, drive, &errp, &at.to_string())?;
        let trapped = self.t();
        self.line(&format!("{trapped} = icmp eq i32 {st}, {TRAP}"));
        let (bad, fine) = (self.label("sinktrap"), self.label("wrote"));
        self.line(&format!("br i1 {trapped}, label %{bad}, label %{fine}"));
        self.start(&bad);
        let p = self.t();
        self.line(&format!("{p} = call i1 @agl_rt_pending()"));
        self.raise()?;
        self.start(&fine);
        let ok = if count { INT } else { ValTy::Unit };
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![ok, err.clone()],
        };
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let done = self.label("wrotedone");
        // The first code is the switch's default.
        let mut codes = vec![OK, ERR, KEPT];
        if count {
            codes.push(CONTRACT);
        }
        let labels: Vec<String> = codes.iter().map(|_| self.label("writecase")).collect();
        let mut cases: Vec<String> = codes
            .iter()
            .zip(&labels)
            .skip(1)
            .map(|(c, l)| format!("i32 {c}, label %{l}"))
            .collect();
        if let Some(u) = &undriven {
            cases.push(format!("i32 {NEED}, label %{u}"));
        }
        let first = labels.first().cloned().unwrap_or_default();
        self.line(&format!(
            "switch i32 {st}, label %{first} [ {} ]",
            cases.join(" ")
        ));
        if let Some(u) = &undriven {
            self.start(u);
            self.undriven(&at.to_string());
        }
        let trace = at * super::SITE_KINDS + site as usize;
        for (code, l) in codes.iter().zip(&labels) {
            self.start(l);
            let r = match (*code, &out) {
                (OK, Some(o)) => {
                    let n = self.t();
                    self.line(&format!("{n} = load i64, ptr {o}"));
                    self.build(&res, Some(0), &[V { op: n, ty: INT }])?
                }
                (OK, None) => self.build(&res, Some(0), &[V::unit()])?,
                (code, _) => {
                    let e = match code {
                        CONTRACT => self.failed(CONTRACT_REASON, &err, loc)?,
                        _ => self.load(err.clone(), &errp)?,
                    };
                    if code == KEPT {
                        self.retain(&e)?;
                    }
                    self.build(&res, Some(1), &[e])?
                }
            };
            self.line(&format!("store {rl} {}, ptr {slot}", r.op));
            if *code != OK {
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

    /// `Reader.over` or `Reader.sized` (`name`) of `src` with a buffer of
    /// `size` bytes: a `Memory`, a `Reader`, or a package value boxed into
    /// the reader with an owner of its own. Any other source is refused,
    /// never read as a `Memory`.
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
            (ValTy::Reader, _) => {
                self.line(&format!(
                    "{r} = call ptr @agl_rt_reader_reader(ptr {}, i64 {size})",
                    src.op
                ));
            }
            // Stepped: each member's driver calls the `fill` (design 759).
            (ValTy::Named { .. }, Some(StreamImpl::Source { .. })) => {
                let (b, drop) = self.box_value(src)?;
                self.line(&format!(
                    "{r} = call ptr @agl_rt_reader_package(ptr {b}, ptr {drop}, i64 {size})"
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

    /// The fill thunk of the package source type whose `fill` is `fill`,
    /// keyed by that function's receiver type: one thunk per type.
    fn fill_thunk(&mut self, fill: FuncId) -> R<String> {
        let callee = self.m.func(fill)?;
        let Some(t) = callee
            .types
            .as_ref()
            .and_then(|ts| ts.slots.first().cloned())
        else {
            return no(
                format!("`{}`, which lowering does not type", callee.name),
                None,
            );
        };
        Ok(self.m.helper(Helper::Fill(fill), &t))
    }

    /// Emits `call` (an `i32` runtime call) and gives its code. Under
    /// `drive`, reader `r` and its innermost source's `fill`, the call
    /// is a step loop: on [`NEED`] the stepped reader's value and `max`
    /// are asked for, the fill thunk is called directly with the call's
    /// `err` slot `errp` and location `site`, its result is supplied, and
    /// the call is made again (design 759). The loop has the preemption
    /// check of one that calls a function (BK-122). A task switch there, as
    /// in the `fill` itself, finds the member half done: a reader is a
    /// resource, with one owner, so no other task can call a member on it.
    fn driven(&mut self, call: &str, drive: Drive<'_>, errp: &str, site: &str) -> R<String> {
        let Some((r, fill)) = drive else {
            let st = self.t();
            self.line(&format!("{st} = {call}"));
            return Ok(st);
        };
        let thunk = self.fill_thunk(fill)?;
        let (maxp, buf) = (self.alloca("i64"), self.alloca("%str"));
        let (again, need, go) = (
            self.label("step"),
            self.label("need"),
            self.label("stepped"),
        );
        let strip = self.strip_open(CALL_STRIP);
        self.br(&again);
        self.start(&again);
        let st = self.t();
        self.line(&format!("{st} = {call}"));
        let asks = self.t();
        self.line(&format!("{asks} = icmp eq i32 {st}, {NEED}"));
        self.line(&format!("br i1 {asks}, label %{need}, label %{go}"));
        self.start(&need);
        self.strip_quiet(&strip)?;
        let (v, max, n) = (self.t(), self.t(), self.t());
        self.line(&format!(
            "{v} = call ptr @agl_rt_reader_needy(ptr {r}, ptr {maxp})"
        ));
        self.line(&format!("{max} = load i64, ptr {maxp}"));
        self.line(&format!(
            "{n} = call i64 {thunk}(ptr {v}, ptr {buf}, i64 {max}, ptr {errp}, i32 {site})"
        ));
        self.line(&format!(
            "call void @agl_rt_reader_supply(ptr {r}, i64 {n}, ptr {buf})"
        ));
        self.br(&again);
        self.start(&go);
        Ok(st)
    }

    /// A [`NEED`] that reached a call with no driver at location index
    /// `site`: an internal error, never read as a result.
    fn undriven(&mut self, site: &str) {
        let msg = self.m.cstr(UNDRIVEN);
        self.line(&format!("call void @agl_rt_stop(ptr {msg}, i32 {site})"));
        self.line("unreachable");
    }

    /// `stream.Error | Cancelled`, in the checker's order.
    pub(super) fn stream_error_ty(&self, loc: Loc) -> R<ValTy> {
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
    pub(super) fn failed(&mut self, reason: &[u8], err: &ValTy, loc: Loc) -> R<V> {
        let s = self.lit(reason);
        self.stream_err("Failed", &[s], err, loc)
    }

    /// `stream.<variant>(fields)`, which it takes, as `stream.Error |
    /// Cancelled`.
    pub(super) fn stream_err(
        &mut self,
        variant: &str,
        fields: &[V],
        err: &ValTy,
        loc: Loc,
    ) -> R<V> {
        let Some(e) = self.m.prog.std_type("stream.Error") else {
            return no("`stream.Error`", Some(loc));
        };
        let info = self.m.type_info(e)?;
        let Shape::Sum(vs) = &info.shape else {
            return no("`stream.Error`", Some(loc));
        };
        let Some(v) = vs.iter().position(|v| v.name == variant) else {
            return no(format!("`stream.{variant}`"), Some(loc));
        };
        let et = ValTy::Named {
            ty: e,
            args: Vec::new(),
        };
        let ev = self.build(&et, Some(v), fields)?;
        self.coerce(ev, err, Some(loc))
    }

    /// `Reader.read_into`, `Reader.fill` or `Memory.fill` (`owner.name`)
    /// on `args`: receiver, `mut` buffer, `max:`. A read whose bytes
    /// replace the buffer's, which `None` empties and an `Err` leaves as
    /// it was (ST-4); gives the count. A reader's read runs under the
    /// driver of `stream`, its innermost package source, if any.
    pub(super) fn stream_into(
        &mut self,
        owner: &str,
        name: &str,
        args: &[Arg],
        loc: Loc,
        stream: Option<StreamImpl>,
    ) -> R<V> {
        let refuse = || no(format!("`{owner}.{name}` with these arguments"), Some(loc));
        let [recv, buf @ Arg::Mut(p), Arg::Value(max)] = args else {
            return refuse();
        };
        // `fill` is the `Source` member, whose receiver is `mut`: the
        // reader or memory is read where it is.
        let (r, held) = match recv {
            Arg::Mut(_) => {
                let (s, t) = self.place_slot(recv, loc)?;
                (self.load(t, &s)?, None)
            }
            Arg::Value(x) => {
                let r = self.expr(x, None)?;
                if matches!(r.ty, ValTy::Never) {
                    return Ok(V::never());
                }
                let held = if self.made(x, &r) {
                    self.hold(&r)?
                } else {
                    None
                };
                (r, held)
            }
        };
        let m = self.expr(max, Some(&INT))?;
        if matches!(m.ty, ValTy::Never) {
            self.unhold(held, false)?;
            return Ok(V::never());
        }
        let (func, site) = match (owner, &r.ty) {
            ("Reader", ValTy::Reader) if name == "fill" => ("agl_rt_reader_read", Site::Fill),
            ("Reader", ValTy::Reader) => ("agl_rt_reader_read", Site::ReadInto),
            ("Memory", ValTy::Memory) => ("agl_rt_memory_fill", Site::Fill),
            _ => return refuse(),
        };
        let path = self.mut_path(buf, loc)?;
        if path.ty != ValTy::Bytes {
            return refuse();
        }
        let (slot, last) = self.place_at(&path);
        let owned = self.owned.contains(&p.root);
        let call = format!("@{func}(ptr {}, i64 {}", r.op, m.op);
        let got = Got::Into { slot: &slot, owned };
        let drive = match r.ty {
            ValTy::Reader => source_fill(stream).map(|f| (r.op.as_str(), f)),
            _ => None,
        };
        let v = self.reader_read(&call, got, Short::Never, site, loc, drive);
        let live = v.as_ref().is_ok_and(|v| !matches!(v.ty, ValTy::Never));
        // A fresh buffer is unmarked: marked when its last box is (GT-7).
        if live {
            self.mark_place(last.as_deref(), &slot, &ValTy::Bytes);
        }
        self.unhold(held, live)?;
        v
    }

    /// `Writer.drain(data)` on `args`, the `Sink` member, whose receiver
    /// is `mut`: the writer is used where it is. The same as `write`.
    pub(super) fn writer_drain(&mut self, args: &[Arg], loc: Loc) -> R<V> {
        let refuse = || no("`Writer.drain` with these arguments", Some(loc));
        let [recv, Arg::Value(data)] = args else {
            return refuse();
        };
        let (w, held) = match recv {
            Arg::Mut(_) => {
                let (s, t) = self.place_slot(recv, loc)?;
                (self.load(t, &s)?, None)
            }
            Arg::Value(x) => {
                let w = self.expr(x, None)?;
                if matches!(w.ty, ValTy::Never) {
                    return Ok(V::never());
                }
                let held = if self.made(x, &w) {
                    self.hold(&w)?
                } else {
                    None
                };
                (w, held)
            }
        };
        let d = self.expr(data, Some(&ValTy::Bytes))?;
        if matches!(d.ty, ValTy::Never) {
            self.unhold(held, false)?;
            return Ok(V::never());
        }
        let dheld = if self.made(data, &d) {
            self.hold(&d)?
        } else {
            None
        };
        if w.ty != ValTy::Writer || d.ty != ValTy::Bytes {
            return refuse();
        }
        let p = self.spill(&d)?;
        let call = format!("@agl_rt_writer_write(ptr {}, ptr {p}", w.op);
        let v = self.writer_call(&call, false, Site::Drain, loc, None);
        let live = v.as_ref().is_ok_and(|v| !matches!(v.ty, ValTy::Never));
        self.unhold(dheld, live)?;
        self.unhold(held, live)?;
        v
    }

    /// A read through runtime call `call` (its arguments before `out`,
    /// `err` and the site), giving `Result<ok, stream.Error | Cancelled>`
    /// where `got` says what `ok` is and `short` what codes past
    /// `NOT_UTF8` mean; a trap in a package `fill` is raised again here.
    /// The call runs under `drive`, if any.
    fn reader_read(
        &mut self,
        call: &str,
        got: Got<'_>,
        short: Short<'_>,
        site: Site,
        loc: Loc,
        drive: Drive<'_>,
    ) -> R<V> {
        let err = self.stream_error_ty(loc)?;
        let el = self.lty(&err)?;
        let out = self.alloca("%str");
        let errp = self.alloca(&el);
        let at = self.m.loc(loc);
        let full = format!("call i32 {call}, ptr {out}, ptr {errp}, i32 {at})");
        // A driven call loops until its code is not `NEED`.
        let undriven = drive.is_none().then(|| self.label("undriven"));
        let st = self.driven(&full, drive, &errp, &at.to_string())?;
        let trapped = self.t();
        self.line(&format!("{trapped} = icmp eq i32 {st}, {TRAP}"));
        let (bad, fine) = (self.label("filltrap"), self.label("read"));
        self.line(&format!("br i1 {trapped}, label %{bad}, label %{fine}"));
        self.start(&bad);
        let p = self.t();
        self.line(&format!("{p} = call i1 @agl_rt_pending()"));
        self.raise()?;
        self.start(&fine);
        let payload = match &got {
            Got::Maybe(p) => p.clone(),
            Got::Bytes => ValTy::Bytes,
            Got::Into { .. } => INT,
        };
        let opt = ValTy::Named {
            ty: self.m.prog.prelude.option,
            args: vec![payload.clone()],
        };
        let ok = match got {
            Got::Bytes => ValTy::Bytes,
            _ => opt.clone(),
        };
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![ok, err.clone()],
        };
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let done = self.label("readdone");
        // The first code is the switch's default.
        let mut codes = match got {
            Got::Bytes => vec![SOME, ERR, CONTRACT],
            _ => vec![NONE, SOME, ERR, CONTRACT],
        };
        if payload == ValTy::Str {
            codes.push(NOT_UTF8);
        }
        match short {
            Short::Never => {}
            Short::Ended => codes.push(ENDED),
            Short::Past(_) => codes.push(TOO_LONG),
        }
        let labels: Vec<String> = codes.iter().map(|_| self.label("readcase")).collect();
        let mut cases: Vec<String> = codes
            .iter()
            .zip(&labels)
            .skip(1)
            .map(|(c, l)| format!("i32 {c}, label %{l}"))
            .collect();
        if let Some(u) = &undriven {
            cases.push(format!("i32 {NEED}, label %{u}"));
        }
        let first = labels.first().cloned().unwrap_or_default();
        self.line(&format!(
            "switch i32 {st}, label %{first} [ {} ]",
            cases.join(" ")
        ));
        if let Some(u) = &undriven {
            self.start(u);
            self.undriven(&at.to_string());
        }
        let trace = at * super::SITE_KINDS + site as usize;
        for (code, l) in codes.iter().zip(&labels) {
            self.start(l);
            let r = match (*code, &got) {
                (NONE, _) => {
                    if let Got::Into { slot: b, owned } = got {
                        if owned {
                            self.release_at(b, &ValTy::Bytes)?;
                        }
                        self.line(&format!("store %str zeroinitializer, ptr {b}"));
                    }
                    let o = self.build(&opt, Some(1), &[])?;
                    self.build(&res, Some(0), &[o])?
                }
                (SOME, Got::Bytes) => {
                    let v = self.load(ValTy::Bytes, &out)?;
                    self.build(&res, Some(0), &[v])?
                }
                (SOME, Got::Into { slot: b, owned }) => {
                    let v = self.load(ValTy::Bytes, &out)?;
                    if *owned {
                        self.release_at(b, &ValTy::Bytes)?;
                    }
                    self.line(&format!("store %str {}, ptr {b}", v.op));
                    let n = self.t();
                    self.line(&format!("{n} = extractvalue %str {}, 2", v.op));
                    let o = self.build(&opt, Some(0), &[V { op: n, ty: INT }])?;
                    self.build(&res, Some(0), &[o])?
                }
                (SOME, Got::Maybe(_)) => {
                    let v = self.load(payload.clone(), &out)?;
                    let o = self.build(&opt, Some(0), &[v])?;
                    self.build(&res, Some(0), &[o])?
                }
                (code, _) => {
                    let e = match (code, short) {
                        (ERR, _) => self.load(err.clone(), &errp)?,
                        (CONTRACT, _) => self.failed(CONTRACT_REASON, &err, loc)?,
                        (ENDED, _) => self.stream_err("Ended", &[], &err, loc)?,
                        (TOO_LONG, Short::Past(max)) => {
                            let a = self.lit(b"more than ");
                            let n = self.show(max, Some(loc))?;
                            let a = self.concat(&a, &n)?;
                            let b = self.lit(b" bytes");
                            let reason = self.concat(&a, &b)?;
                            self.stream_err("Failed", &[reason], &err, loc)?
                        }
                        _ => self.failed(NOT_UTF8_REASON, &err, loc)?,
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

    /// `g.lines(take reader)`, or `g.chunks(take reader, max:)` when
    /// `max` is given, at `loc` (DOC-SPEC 11; TK-19, TK-20): a channel of
    /// capacity 1, then a task of group `g` that pumps `reader` into it,
    /// spawned at `loc` (not a switch point, TK-3); gives the `Receiver`.
    /// The task's environment holds an owner of the reader and the
    /// `Sender`, both taken by the task; when the task cannot start (TK-13a)
    /// the reader is closed here and the trap goes on. The task calls
    /// the `fill` of `stream`, the reader's innermost package source, if
    /// any, directly.
    pub(super) fn group_reader(
        &mut self,
        g: &V,
        reader: &V,
        max: Option<&V>,
        loc: Loc,
        stream: Option<StreamImpl>,
    ) -> R<V> {
        let chunks = max.is_some();
        if reader.ty != ValTy::Reader {
            let name = if chunks { "chunks" } else { "lines" };
            return no(format!("`Group.{name}` of this value"), Some(loc));
        }
        let msg = self.pump_msg(chunks, loc)?;
        let at = self.m.loc(loc);
        let size = self.size_of(&msg)?;
        let rel = self.release_fn(&msg);
        let ends = self.alloca("[2 x ptr]");
        self.line(&format!(
            "call void @agl_rt_channel(i64 1, i64 {size}, ptr {rel}, ptr {ends})"
        ));
        let (tx, rp, rx) = (self.t(), self.t(), self.t());
        self.line(&format!("{tx} = load ptr, ptr {ends}"));
        self.line(&format!("{rp} = getelementptr ptr, ptr {ends}, i64 1"));
        self.line(&format!("{rx} = load ptr, ptr {rp}"));
        self.retain(reader)?;
        let (sz, n, env) = (self.t(), self.t(), self.t());
        self.line(&format!("{sz} = getelementptr {PUMP_ENV}, ptr null, i32 1"));
        self.line(&format!("{n} = ptrtoint ptr {sz} to i64"));
        self.line(&format!("{env} = call ptr @agl_rt_alloc(i64 {n})"));
        self.line(&format!("store i64 1, ptr {env}"));
        let caps = ValTy::Tuple(vec![ValTy::Reader, ValTy::Sender(Box::new(msg.clone()))]);
        let drop = self.m.helper(Helper::TakenEnvDrop(0b11), &caps);
        let max = max.map_or_else(|| "0".to_string(), |m| m.op.clone());
        let fields = [
            (1, "ptr", drop),
            (ENV_TAKEN, "i8", "0".to_string()),
            (ENV_READER, "ptr", reader.op.clone()),
            (ENV_SENDER, "ptr", tx),
            (ENV_MAX, "i64", max),
            (ENV_SITE, "i32", at.to_string()),
        ];
        for (i, l, v) in fields {
            let p = self.t();
            self.line(&format!(
                "{p} = getelementptr {PUMP_ENV}, ptr {env}, i32 0, i32 {i}"
            ));
            self.line(&format!("store {l} {v}, ptr {p}"));
        }
        // The opener's owner and the task's, as a spawned closure's: the
        // spawn crosses the environment with all it reaches (GT-8).
        self.inc(&env);
        let entry = self
            .m
            .helper(Helper::Pump(chunks, source_fill(stream)), &msg);
        let t = self.t();
        self.line(&format!(
            "{t} = call ptr @agl_rt_spawn_detached(ptr {}, ptr {entry}, ptr null, ptr {env}, i64 0, i32 {at})",
            g.op
        ));
        let bad = self.t();
        self.line(&format!("{bad} = icmp eq ptr {t}, null"));
        let (oom, ok) = (self.label("nopump"), self.label("pumping"));
        self.line(&format!("br i1 {bad}, label %{oom}, label %{ok}"));
        let rx = V {
            op: rx,
            ty: ValTy::Receiver(Box::new(msg)),
        };
        // No task took the environment: it goes with `taken` 0, so
        // abandoning the reader and the `Sender` (ST-1).
        self.start(&oom);
        self.line(&format!(
            "call void @agl_rt_reader_close(ptr {})",
            reader.op
        ));
        self.line(&format!("call void @agl_rt_release_env(ptr {env})"));
        self.line(&format!("call void @agl_rt_release_env(ptr {env})"));
        self.release(&rx)?;
        self.raise()?;
        self.start(&ok);
        self.line(&format!("call void @agl_rt_release_env(ptr {env})"));
        Ok(rx)
    }

    /// The message type of a reading task: `Result<String, stream.Error>`,
    /// or `Result<Bytes, stream.Error>` for `chunks`.
    fn pump_msg(&self, chunks: bool, loc: Loc) -> R<ValTy> {
        let Some(e) = self.m.prog.std_type("stream.Error") else {
            return no("`stream.Error`", Some(loc));
        };
        let payload = if chunks { ValTy::Bytes } else { ValTy::Str };
        Ok(ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![
                payload,
                ValTy::Named {
                    ty: e,
                    args: Vec::new(),
                },
            ],
        })
    }

    /// The body of [`Helper::Pump`], messages `msg`: the task `g.lines`
    /// (or `g.chunks`) starts, run as `agl-interp`'s `pump` (TK-20). It
    /// reads one item at a time through the runtime, sends `Ok` of it, and
    /// stops at `Ok(None)` or `Err(Cancelled)`, after sending another
    /// `Err` (its trace started at the call, TR-4), or when a send gives
    /// `Cancelled` or `Closed` (the item lost). On stopping, and on a trap
    /// in a package `fill`, it closes the reader and the channel. Its one
    /// frame is the call's; a read's fill thunk opens that frame itself,
    /// so it is closed around each read. With `fill`, each read runs
    /// under the driver that calls it directly.
    pub(super) fn pump_body(&mut self, msg: &ValTy, chunks: bool, fill: Option<FuncId>) -> R<()> {
        let ValTy::Named { args, .. } = msg else {
            return no("a reading task of this message type", None);
        };
        let (Some(payload), Some(et)) = (args.first().cloned(), args.get(1).cloned()) else {
            return no("a reading task of this message type", None);
        };
        let cancelled = ValTy::Named {
            ty: self.m.prog.prelude.cancelled,
            args: Vec::new(),
        };
        let err = ValTy::Union(vec![cancelled, et.clone()]);
        let (el, rl, sl) = (self.lty(&err)?, self.lty(msg)?, self.lty(&et)?);
        let field = |me: &mut Self, i: usize, l: &str| {
            let (p, v) = (me.t(), me.t());
            me.line(&format!(
                "{p} = getelementptr {PUMP_ENV}, ptr %env, i32 0, i32 {i}"
            ));
            me.line(&format!("{v} = load {l}, ptr {p}"));
            v
        };
        let site = field(self, ENV_SITE, "i32");
        let max = field(self, ENV_MAX, "i64");
        let r = field(self, ENV_READER, "ptr");
        let tx = field(self, ENV_SENDER, "ptr");
        let (out, errp, ep, mp) = (
            self.alloca("%str"),
            self.alloca(&el),
            self.alloca(&sl),
            self.alloca(&rl),
        );
        let kind = if chunks { Site::Chunks } else { Site::Lines };
        let (base, trace) = (self.t(), self.t());
        self.line(&format!("{base} = mul i32 {site}, {}", super::SITE_KINDS));
        self.line(&format!("{trace} = add i32 {base}, {}", kind as usize));
        // A task starts at depth 0, below any call limit: never raises.
        self.line(&format!("call i1 @agl_rt_push(i32 {site})"));
        let (next, done) = (self.label("pumpread"), self.label("pumpdone"));
        let tp = self.t();
        self.line(&format!(
            "{tp} = getelementptr {PUMP_ENV}, ptr %env, i32 0, i32 {ENV_TAKEN}"
        ));
        self.line(&format!("store i8 1, ptr {tp}"));
        self.br(&next);
        self.start(&next);
        self.line("call void @agl_rt_pop()");
        let call = if chunks {
            format!("@agl_rt_reader_read(ptr {r}, i64 {max}")
        } else {
            format!("@agl_rt_reader_read_line(ptr {r}")
        };
        let full = format!("call i32 {call}, ptr {out}, ptr {errp}, i32 {site})");
        let st = self.driven(&full, fill.map(|f| (r.as_str(), f)), &errp, &site)?;
        // The frame popped just before: never past the call limit.
        self.line(&format!("call i1 @agl_rt_push(i32 {site})"));
        let labels = [
            self.label("pumpsome"),
            self.label("pumperr"),
            self.label("pumpcontract"),
            self.label("pumputf8"),
            self.label("pumptrap"),
            self.label("pumpstop"),
            self.label("pumpfailed"),
            self.label("undriven"),
        ];
        let [some, error, contract, utf8, trap, stop, failed, undriven] = labels;
        self.line(&format!(
            "switch i32 {st}, label %{stop} [ i32 {SOME}, label %{some} i32 {ERR}, label %{error} i32 {CONTRACT}, label %{contract} i32 {NOT_UTF8}, label %{utf8} i32 {TRAP}, label %{trap} i32 {NEED}, label %{undriven} ]"
        ));
        self.start(&undriven);
        self.undriven(&site);
        let loc = self.f.loc;
        self.start(&some);
        let v = self.load(payload, &out)?;
        let ok = self.build(msg, Some(0), &[v])?;
        self.line(&format!("store {rl} {}, ptr {mp}", ok.op));
        self.pump_send(&mp, msg, &tx, &site, &next, &stop)?;
        // `Err(Cancelled)` sends nothing; another error is narrowed to
        // `stream.Error`.
        self.start(&error);
        let pay = self.union_member(&errp, &err, 1, &stop)?;
        let e = self.t();
        self.line(&format!("{e} = load {sl}, ptr {pay}"));
        self.line(&format!("store {sl} {e}, ptr {ep}"));
        self.br(&failed);
        for (l, why) in [(&contract, CONTRACT_REASON), (&utf8, NOT_UTF8_REASON)] {
            self.start(l);
            let e = self.failed(why, &et, loc)?;
            self.line(&format!("store {sl} {}, ptr {ep}", e.op));
            self.br(&failed);
        }
        self.start(&failed);
        let e = self.load(et, &ep)?;
        let bad = self.build(msg, Some(1), &[e])?;
        self.line(&format!("store {rl} {}, ptr {mp}", bad.op));
        let tr = self.t();
        self.line(&format!(
            "{tr} = getelementptr {rl}, ptr {mp}, i32 0, i32 2"
        ));
        self.line(&format!("call void @agl_trace_push(ptr {tr}, i32 {trace})"));
        self.pump_send(&mp, msg, &tx, &site, &stop, &stop)?;
        // A trap in `fill`, caught by its thunk: the task ends trapped.
        self.start(&trap);
        let p = self.t();
        self.line(&format!("{p} = call i1 @agl_rt_pending()"));
        self.pump_close(&r, &tx, msg)?;
        self.line("store i32 1, ptr %r");
        self.br(&done);
        self.start(&stop);
        self.pump_close(&r, &tx, msg)?;
        self.line("store i32 0, ptr %r");
        self.br(&done);
        self.start(&done);
        Ok(())
    }

    /// Sends the message at `mp` (type `msg`) on `tx` at location index
    /// `site`, then goes to `then`; a send that gives `Cancelled` or
    /// `Closed` releases the message and goes to `stop`.
    fn pump_send(
        &mut self,
        mp: &str,
        msg: &ValTy,
        tx: &str,
        site: &str,
        then: &str,
        stop: &str,
    ) -> R<()> {
        let rel = self.release_fn(msg);
        self.line(&format!("call void @agl_rt_mark_into(ptr {mp}, ptr {rel})"));
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_send(ptr {tx}, ptr %t, ptr {mp}, i32 {site})"
        ));
        let (bad, unsent) = (self.t(), self.label("unsent"));
        self.line(&format!("{bad} = icmp ne i32 {st}, 0"));
        self.line(&format!("br i1 {bad}, label %{unsent}, label %{then}"));
        self.start(&unsent);
        self.release_at(mp, msg)?;
        self.br(stop);
        Ok(())
    }

    /// A reading task's end: the reader `r` closed (ST-1) and released,
    /// the channel of `Sender` `tx` closed and the `Sender` released, then
    /// the task's owner of its environment.
    fn pump_close(&mut self, r: &str, tx: &str, msg: &ValTy) -> R<()> {
        self.line(&format!("call void @agl_rt_reader_close(ptr {r})"));
        self.release(&V {
            op: r.to_string(),
            ty: ValTy::Reader,
        })?;
        self.line(&format!("call void @agl_rt_close(ptr {tx})"));
        self.release(&V {
            op: tx.to_string(),
            ty: ValTy::Sender(Box::new(msg.clone())),
        })?;
        self.line("call void @agl_rt_release_env(ptr %env)");
        Ok(())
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

    /// The body of package sink type `t`'s drain thunk (`drain`) or
    /// finish thunk, `func` its member: `i64 (ptr %v, ptr %data, ptr %err,
    /// i32 %site)` or `i64 (ptr %v, ptr %err, i32 %site)` to `%r`. It
    /// calls `func` with the value at `%v`, by pointer for `drain` (`mut
    /// self`) and moved out for `finish` (`take self`), and for a drain
    /// the bytes at `%data`, in a frame opened at `%site`; it gives `0`
    /// for `Ok(())` or `-2` with the error at `%err`. A trap is caught,
    /// noted pending, and gives `-3` (design 712).
    pub(super) fn sink_body(&mut self, t: &ValTy, func: FuncId, drain: bool) -> R<()> {
        let callee = self.m.func(func)?;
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
            return no(format!("the sink of `{}`", self.m.show_ty(t)), Some(loc));
        };
        if args.get(1) != Some(&err) {
            return no(
                format!("the sink of `{}` with this error type", self.m.show_ty(t)),
                Some(loc),
            );
        }
        let rl = self.lty(&rt)?;
        let el = self.lty(&err)?;
        let extra = if contracted { ", i32 %site, i64 0" } else { "" };
        let deep = self.t();
        self.line(&format!("{deep} = call i1 @agl_rt_push(i32 %site)"));
        let (go, ok, caught) = (self.label("go"), self.label("ok"), self.label("caught"));
        let (shallow, failed, done) = (
            self.label("shallow"),
            self.label("failed"),
            self.label("done"),
        );
        self.line(&format!("br i1 {deep}, label %{shallow}, label %{go}"));
        self.start(&go);
        let args = if drain {
            let d = self.t();
            self.line(&format!("{d} = load %str, ptr %data"));
            format!("ptr %v, %str {d}")
        } else {
            let l = self.lty(t)?;
            let x = self.t();
            self.line(&format!("{x} = load {l}, ptr %v"));
            format!("{l} {x}")
        };
        let o = self.t();
        self.line(&format!(
            "{o} = invoke {rl} @f{func}({args}{extra}) to label %{ok} unwind label %{caught}"
        ));
        self.start(&ok);
        self.line("call void @agl_rt_pop()");
        let res = V { op: o, ty: rt };
        let tag = self.tag(&res)?;
        let (okl, errl) = (self.label("drained"), self.label("drainerr"));
        let is_ok = self.t();
        self.line(&format!("{is_ok} = icmp eq i32 {tag}, 0"));
        self.line(&format!("br i1 {is_ok}, label %{okl}, label %{errl}"));
        self.start(&okl);
        self.line("store i64 0, ptr %r");
        self.br(&done);
        self.start(&errl);
        let e = self.payload(&res, 1)?;
        self.line(&format!("store {el} {}, ptr %err", e.op));
        self.line(&format!("store i64 {FILL_ERR}, ptr %r"));
        self.br(&done);
        self.start(&caught);
        let lp = self.t();
        self.line(&format!("{lp} = landingpad {{ ptr, i32 }} catch ptr null"));
        self.br(&failed);
        // Past the call limit `finish` never ran: its value is dropped here.
        self.start(&shallow);
        if !drain {
            self.release_at("%v", t)?;
        }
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
            (NONE, SOME, ERR, CONTRACT, NOT_UTF8, TRAP, ENDED, TOO_LONG),
            (0, 1, 2, 3, 4, 5, 6, 7)
        );
        assert_eq!((FILL_NONE, FILL_ERR, FILL_TRAP), (-1, -2, -3));
        assert_eq!((OK, KEPT, NEED), (0, 8, 16));
    }
}
