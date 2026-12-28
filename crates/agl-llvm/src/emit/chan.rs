//! Channels, `Clock.after` and `Locked` (DOC-SPEC 11 "Channels",
//! "Timers", "Shared state"; DOC-SPEC 15 rows `Sender`/`Receiver`,
//! `Locked`; design 711 part 2), each a call into `agl-rt`'s `chan.rs`.
//! `Sender`, `Receiver` and `Locked` are pointers to counted runtime
//! objects. A message is passed by pointer and copied by the runtime; it
//! is marked before it is queued (DOC-SPEC 10 rule 4). An operation's
//! `Err` starts its return trace at the call (AR-2).

use super::closure::FN_LTY;
use super::{Fn, Join, R, Site, V, no};
use agl_ir::{Expr, Loc, SelectArm, ValTy};

/// Runtime status codes (`agl-rt` `chan.rs`).
const CANCELLED: i32 = 1;
const CLOSED: i32 = 2;

impl Fn<'_, '_> {
    /// `owner.name` of `task`, `Sender`, `Receiver`, `Locked` or `Clock.after`
    /// on the evaluated arguments `vals`; `want` is the type the caller
    /// expects, which gives `task.channel` its message type.
    pub(super) fn chan_member(
        &mut self,
        owner: &str,
        name: &str,
        vals: &[V],
        loc: Loc,
        want: Option<&ValTy>,
    ) -> R<V> {
        match (owner, name, vals) {
            ("task", "channel", [_, cap]) => self.channel(cap, want, loc),
            ("task", "each", [io, items, body, limit]) => {
                self.each_task(io, items, body, limit, loc)
            }
            ("Sender", "send", [tx, io, m]) => self.send(tx, io, m, loc),
            ("Sender", "close", [tx, _]) => {
                self.line(&format!("call void @agl_rt_close(ptr {})", tx.op));
                Ok(V::unit())
            }
            ("Receiver", "recv", [rx, io]) => self.recv(rx, io, loc),
            ("Clock", "after", [_, span]) => self.after(span, loc),
            ("task", "locked", [_, v]) => self.locked(v, loc),
            ("Locked", "read", [cell, io]) => self.read(cell, io, loc),
            ("Locked", "with", [cell, io, f]) => self.with(cell, io, f, loc),
            _ => no(format!("`{owner}.{name}`"), Some(loc)),
        }
    }

    /// `Cancelled` or `task.Closed` as a type.
    fn error_ty(&self, name: &str, loc: Loc) -> R<ValTy> {
        let ty = if name == "Cancelled" {
            Some(self.m.prog.prelude.cancelled)
        } else {
            self.m.prog.std_type(name)
        };
        match ty {
            Some(ty) => Ok(ValTy::Named {
                ty,
                args: Vec::new(),
            }),
            None => no(format!("`{name}`"), Some(loc)),
        }
    }

    /// Marks value `v` and everything it reaches: it crosses tasks
    /// (DOC-SPEC 15 row Value crossing tasks; GT-7).
    pub(super) fn mark(&mut self, v: &V) -> R<()> {
        if !self.m.counted(&v.ty) {
            return Ok(());
        }
        let p = self.spill(v)?;
        let rel = self.release_fn(&v.ty.clone());
        self.line(&format!("call void @agl_rt_mark_into(ptr {p}, ptr {rel})"));
        Ok(())
    }

    /// The size in bytes of a value of `t`, as an `i64` operand.
    pub(super) fn size_of(&mut self, t: &ValTy) -> R<String> {
        let l = self.lty(t)?;
        let (sz, n) = (self.t(), self.t());
        self.line(&format!("{sz} = getelementptr {l}, ptr null, i32 1"));
        self.line(&format!("{n} = ptrtoint ptr {sz} to i64"));
        Ok(n)
    }

    /// The `Result<payload, E>` of an operation whose runtime status is
    /// `st`: each code of `errs` is `Err` of its error (`E` is the one
    /// error, or the union of them in the checker's order), its trace
    /// started at `site`; any other code is `Ok` of what `ok` makes.
    fn op_result(
        &mut self,
        st: &str,
        payload: ValTy,
        errs: &[(i32, ValTy)],
        site: (Site, Loc),
        ok: &mut dyn FnMut(&mut Self) -> R<V>,
    ) -> R<V> {
        let err_ty = match errs {
            [(_, e)] => e.clone(),
            _ => ValTy::Union(errs.iter().map(|(_, e)| e.clone()).collect()),
        };
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![payload, err_ty.clone()],
        };
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let (okl, done) = (self.label("opok"), self.label("opdone"));
        let labels: Vec<String> = errs.iter().map(|_| self.label("operr")).collect();
        let cases: Vec<String> = errs
            .iter()
            .zip(&labels)
            .map(|((c, _), l)| format!("i32 {c}, label %{l}"))
            .collect();
        self.line(&format!(
            "switch i32 {st}, label %{okl} [ {} ]",
            cases.join(" ")
        ));
        self.start(&okl);
        let v = ok(self)?;
        if matches!(v.ty, ValTy::Never) {
            self.line("unreachable");
        } else {
            let r = self.build(&res, Some(0), &[v])?;
            self.line(&format!("store {rl} {}, ptr {slot}", r.op));
            self.br(&done);
        }
        let at = self.m.loc(site.1) * super::SITE_KINDS + site.0 as usize;
        for ((_, e), l) in errs.iter().zip(&labels) {
            self.start(l);
            let ev = self.build(e, Some(0), &[])?;
            let ev = self.coerce(ev, &err_ty, Some(site.1))?;
            let r = self.build(&res, Some(1), &[ev])?;
            self.line(&format!("store {rl} {}, ptr {slot}", r.op));
            let tp = self.t();
            self.line(&format!(
                "{tp} = getelementptr {rl}, ptr {slot}, i32 0, i32 2"
            ));
            self.line(&format!("call void @agl_trace_push(ptr {tp}, i32 {at})"));
            self.br(&done);
        }
        self.start(&done);
        self.load(res, &slot)
    }

    /// `task.channel(io, capacity: cap)`, its message type read from
    /// `want`, a tuple naming the `Sender`, the `Receiver` or both.
    fn channel(&mut self, cap: &V, want: Option<&ValTy>, loc: Loc) -> R<V> {
        let msg = match want {
            Some(ValTy::Tuple(ts)) => ts.iter().find_map(|t| match t {
                ValTy::Sender(m) | ValTy::Receiver(m) => Some((**m).clone()),
                _ => None,
            }),
            _ => None,
        };
        let Some(msg) = msg.or_else(|| self.chan_msg.clone()) else {
            return no(
                "`task.channel` where no end is named and no `Sender` or `Receiver` type is expected",
                Some(loc),
            );
        };
        let size = self.size_of(&msg)?;
        let rel = self.release_fn(&msg);
        let out = self.alloca("[2 x ptr]");
        self.line(&format!(
            "call void @agl_rt_channel(i64 {}, i64 {size}, ptr {rel}, ptr {out})",
            cap.op
        ));
        let ty = ValTy::Tuple(vec![
            ValTy::Sender(Box::new(msg.clone())),
            ValTy::Receiver(Box::new(msg)),
        ]);
        self.load(ty, &out)
    }

    /// `tx.send(io, m)`: the channel takes an owner of `m` when it queues
    /// it; otherwise the owner taken here goes again.
    fn send(&mut self, tx: &V, io: &V, m: &V, loc: Loc) -> R<V> {
        let ValTy::Sender(t) = &tx.ty else {
            return no("`Sender.send` of this value", Some(loc));
        };
        let t = (**t).clone();
        self.retain(m)?;
        let p = self.alloca(&self.lty(&t)?);
        let l = self.lty(&t)?;
        self.line(&format!("store {l} {}, ptr {p}", m.op));
        let counted = self.m.counted(&t);
        if counted {
            let rel = self.release_fn(&t);
            self.line(&format!("call void @agl_rt_mark_into(ptr {p}, ptr {rel})"));
        }
        let at = self.m.loc(loc);
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_send(ptr {}, ptr {}, ptr {p}, i32 {at})",
            tx.op, io.op
        ));
        if counted {
            let (back, sent) = (self.label("unsent"), self.label("sent"));
            let bad = self.t();
            self.line(&format!("{bad} = icmp ne i32 {st}, 0"));
            self.line(&format!("br i1 {bad}, label %{back}, label %{sent}"));
            self.start(&back);
            self.release_at(&p, &t)?;
            self.br(&sent);
            self.start(&sent);
        }
        let errs = [
            (CANCELLED, self.error_ty("Cancelled", loc)?),
            (CLOSED, self.error_ty("task.Closed", loc)?),
        ];
        self.op_result(&st, ValTy::Unit, &errs, (Site::Send, loc), &mut |_| {
            Ok(V::unit())
        })
    }

    /// `rx.recv(io)`: `Ok(Some(m))`, `Ok(None)` or `Err(Cancelled)`.
    fn recv(&mut self, rx: &V, io: &V, loc: Loc) -> R<V> {
        let ValTy::Receiver(t) = &rx.ty else {
            return no("`Receiver.recv` of this value", Some(loc));
        };
        let t = (**t).clone();
        let out = self.alloca(&self.lty(&t)?);
        let at = self.m.loc(loc);
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_recv(ptr {}, ptr {}, ptr {out}, i32 {at})",
            rx.op, io.op
        ));
        let opt = self.option_at(&st, &t, &out)?;
        let errs = [(CANCELLED, self.error_ty("Cancelled", loc)?)];
        let oty = opt.ty.clone();
        self.op_result(&st, oty, &errs, (Site::Recv, loc), &mut |_| Ok(opt.clone()))
    }

    /// The `Option<t>` a receive with status `st` gives: `Some` of the
    /// message at `out` for 0, else `None`.
    pub(super) fn option_at(&mut self, st: &str, t: &ValTy, out: &str) -> R<V> {
        let oty = ValTy::Named {
            ty: self.m.prog.prelude.option,
            args: vec![t.clone()],
        };
        let ol = self.lty(&oty)?;
        let slot = self.alloca(&ol);
        let (some, none, done) = (
            self.label("got"),
            self.label("gotnone"),
            self.label("gotdone"),
        );
        let is = self.t();
        self.line(&format!("{is} = icmp eq i32 {st}, 0"));
        self.line(&format!("br i1 {is}, label %{some}, label %{none}"));
        self.start(&some);
        let m = self.load(t.clone(), out)?;
        let o = self.build(&oty, Some(0), &[m])?;
        self.line(&format!("store {ol} {}, ptr {slot}", o.op));
        self.br(&done);
        self.start(&none);
        let o = self.build(&oty, Some(1), &[])?;
        self.line(&format!("store {ol} {}, ptr {slot}", o.op));
        self.br(&done);
        self.start(&done);
        self.load(oty, &slot)
    }

    /// `io.clock.after(span)`: a `Receiver<Instant>` whose timer is
    /// pending; `Overflow` past `Instant`'s range, as `sleep` traps.
    fn after(&mut self, span: &V, loc: Loc) -> R<V> {
        if span.ty != ValTy::Duration {
            return no("`Clock.after` of this value", Some(loc));
        }
        let rx = self.t();
        self.line(&format!("{rx} = call ptr @agl_rt_after(i64 {})", span.op));
        let past = self.t();
        self.line(&format!("{past} = icmp eq ptr {rx}, null"));
        let (ovf, fits) = (self.label("ovf"), self.label("fits"));
        self.line(&format!("br i1 {past}, label %{ovf}, label %{fits}"));
        self.start(&ovf);
        self.trap("Overflow", "the clock would pass the last `Instant`", loc)?;
        self.start(&fits);
        Ok(V {
            op: rx,
            ty: ValTy::Receiver(Box::new(ValTy::Instant)),
        })
    }

    /// `task.locked(io, v)`: the cell takes an owner of `v`.
    fn locked(&mut self, v: &V, loc: Loc) -> R<V> {
        if !agl_ir::own::releases_at_last_use(&v.ty, &self.m.prog.types) {
            return no("a `Locked` value holding a handle", Some(loc));
        }
        self.retain(v)?;
        let t = v.ty.clone();
        let l = self.lty(&t)?;
        let p = self.alloca(&l);
        self.line(&format!("store {l} {}, ptr {p}", v.op));
        let size = self.size_of(&t)?;
        let rel = self.release_fn(&t);
        let c = self.t();
        self.line(&format!(
            "{c} = call ptr @agl_rt_locked(ptr {p}, i64 {size}, ptr {rel})"
        ));
        Ok(V {
            op: c,
            ty: ValTy::Locked(Box::new(t)),
        })
    }

    /// `cell.read(io)`: a shared copy of the value, or the error.
    fn read(&mut self, cell: &V, io: &V, loc: Loc) -> R<V> {
        let ValTy::Locked(t) = &cell.ty else {
            return no("`Locked.read` of this value", Some(loc));
        };
        let t = (**t).clone();
        let out = self.alloca(&self.lty(&t)?);
        // The runtime adds the copy's owner: once the cell is let go, another
        // task's `with` may release the value in it.
        let retain = self.retain_fn(&t);
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_read(ptr {}, ptr {}, ptr {out}, ptr {retain})",
            cell.op, io.op
        ));
        let errs = [(CANCELLED, self.error_ty("Cancelled", loc)?)];
        self.op_result(&st, t.clone(), &errs, (Site::Read, loc), &mut |f| {
            f.load(t.clone(), &out)
        })
    }

    /// `select` (DOC-SPEC 11 "Select"; design 711): the arms whose guard
    /// holds are evaluated on entry in written order into the runtime's
    /// arm array, `agl_rt_select` makes one, and the chosen arm binds its
    /// outcome and runs its body. Its value is `Ok` of the body, or
    /// `Err(Cancelled)` with its trace started at the `select`. The arms'
    /// handles and unsent messages are held to the `select`'s end.
    pub(super) fn select(
        &mut self,
        arms: &[SelectArm],
        els: Option<&Expr>,
        loc: Loc,
        body_want: Option<&ValTy>,
    ) -> R<V> {
        // `agl-rt` `chan::Arm`: end, scope, slot, send, status, and the
        // arm's place as written.
        const ARM: &str = "{ ptr, ptr, ptr, i32, i32, i32 }";
        let n = arms.len();
        let arr = self.alloca(&format!("[{n} x {ARM}]"));
        let k = self.alloca("i64");
        self.line(&format!("store i64 0, ptr {k}"));
        // The handles and messages held to the end, released by any exit.
        let depth = self.scopes.len();
        self.scopes.push(Vec::new());
        // Per arm: the message type and the slot its operation uses.
        let mut info: Vec<(ValTy, String)> = Vec::new();
        for (i, a) in arms.iter().enumerate() {
            let (on, off, next) = (
                self.label("selon"),
                self.label("seloff"),
                self.label("selnext"),
            );
            match &a.guard {
                Some(g) => {
                    let c = self.eval(g, Some(&ValTy::Bool))?;
                    self.line(&format!("br i1 {}, label %{on}, label %{off}", c.op));
                }
                None => self.br(&on),
            }
            self.start(&on);
            let ch = self.eval(&a.chan, None)?;
            let t = match (&ch.ty, a.message.is_some()) {
                (ValTy::Receiver(t), false) | (ValTy::Sender(t), true) => (**t).clone(),
                _ => return no("a `select` arm on this value", Some(loc)),
            };
            let held = self.made(&a.chan, &ch).then(|| self.alloca("ptr"));
            if let Some(h) = &held {
                self.line(&format!("store ptr {}, ptr {h}", ch.op));
                self.own_place(h.clone(), ch.ty.clone());
            }
            let io = self.eval(&a.io, None)?;
            let l = self.lty(&t)?;
            let slot = self.alloca(&l);
            if let Some(m) = &a.message {
                let v = self.eval(m, Some(&t))?;
                let v = self.own(m, v)?;
                self.line(&format!("store {l} {}, ptr {slot}", v.op));
                if self.m.counted(&t) {
                    let rel = self.release_fn(&t);
                    self.line(&format!(
                        "call void @agl_rt_mark_into(ptr {slot}, ptr {rel})"
                    ));
                    self.own_place(slot.clone(), t.clone());
                }
            }
            let at = self.t();
            self.line(&format!("{at} = load i64, ptr {k}"));
            let ap = self.t();
            self.line(&format!(
                "{ap} = getelementptr [{n} x {ARM}], ptr {arr}, i64 0, i64 {at}"
            ));
            let send = i32::from(a.message.is_some());
            for (f, val) in [(0, &ch.op), (1, &io.op), (2, &slot)] {
                let fp = self.t();
                self.line(&format!(
                    "{fp} = getelementptr {ARM}, ptr {ap}, i32 0, i32 {f}"
                ));
                self.line(&format!("store ptr {val}, ptr {fp}"));
            }
            let sp = self.t();
            self.line(&format!(
                "{sp} = getelementptr {ARM}, ptr {ap}, i32 0, i32 3"
            ));
            self.line(&format!("store i32 {send}, ptr {sp}"));
            let wp = self.t();
            self.line(&format!(
                "{wp} = getelementptr {ARM}, ptr {ap}, i32 0, i32 5"
            ));
            self.line(&format!("store i32 {i}, ptr {wp}"));
            let up = self.t();
            self.line(&format!("{up} = add i64 {at}, 1"));
            self.line(&format!("store i64 {up}, ptr {k}"));
            self.br(&next);
            // An arm whose guard is false holds nothing.
            self.start(&off);
            if let Some(h) = &held {
                self.line(&format!("store ptr null, ptr {h}"));
            }
            if a.message.is_some() && self.m.counted(&t) {
                self.zero_at(&slot, &t)?;
            }
            self.br(&next);
            self.start(&next);
            info.push((t, slot));
        }
        let live = self.t();
        self.line(&format!("{live} = load i64, ptr {k}"));
        let at = self.m.loc(loc);
        let r = self.t();
        self.line(&format!(
            "{r} = call i64 @agl_rt_select(ptr {arr}, i64 {live}, i32 {at})"
        ));
        let (chosen, els_l, cancel, bad) = (
            self.label("selarm"),
            self.label("selelse"),
            self.label("selcancel"),
            self.label("selbad"),
        );
        self.line(&format!(
            "switch i64 {r}, label %{chosen} [ i64 -1, label %{els_l} i64 -2, label %{cancel} ]"
        ));
        self.start(&chosen);
        let (wp, sp) = (self.t(), self.t());
        self.line(&format!(
            "{wp} = getelementptr [{n} x {ARM}], ptr {arr}, i64 0, i64 {r}, i32 5"
        ));
        let w = self.t();
        self.line(&format!("{w} = load i32, ptr {wp}"));
        self.line(&format!(
            "{sp} = getelementptr [{n} x {ARM}], ptr {arr}, i64 0, i64 {r}, i32 4"
        ));
        let st = self.t();
        self.line(&format!("{st} = load i32, ptr {sp}"));
        let labels: Vec<String> = arms.iter().map(|_| self.label("selpick")).collect();
        let cases: Vec<String> = labels
            .iter()
            .enumerate()
            .map(|(i, l)| format!("i32 {i}, label %{l}"))
            .collect();
        self.line(&format!(
            "switch i32 {w}, label %{bad} [ {} ]",
            cases.join(" ")
        ));
        let end = self.label("selend");
        let mut out = Join::new(body_want, false);
        for ((a, (t, slot)), l) in arms.iter().zip(&info).zip(&labels) {
            self.start(l);
            let outcome = if a.message.is_some() {
                if self.m.counted(t) {
                    // A message sent is the channel's now.
                    let (sent, kept) = (self.label("selsent"), self.label("selkept"));
                    let ok = self.t();
                    self.line(&format!("{ok} = icmp eq i32 {st}, 0"));
                    self.line(&format!("br i1 {ok}, label %{sent}, label %{kept}"));
                    self.start(&sent);
                    self.zero_at(slot, t)?;
                    self.br(&kept);
                    self.start(&kept);
                }
                let errs = [(CLOSED, self.error_ty("task.Closed", loc)?)];
                self.op_result(&st, ValTy::Unit, &errs, (Site::Select, loc), &mut |_| {
                    Ok(V::unit())
                })?
            } else {
                self.option_at(&st, t, slot)?
            };
            self.scopes.push(Vec::new());
            let p = self.spill(&outcome)?;
            self.own_place(p.clone(), outcome.ty.clone());
            let fail = self.label("selpat");
            self.pat(&a.pat, &p, &outcome.ty, &fail)?;
            // With no type wanted, an earlier arm's gives a later one its
            // own (a `None` beside `m`).
            let w = body_want.cloned().or_else(|| out.ty.clone());
            let v = self.expr(&a.body, w.as_ref())?;
            if super::list::reads_place(&a.body) && !matches!(v.ty, ValTy::Never) {
                self.retain(&v)?;
            }
            self.close_scope()?;
            self.join_arm(&mut out, v, &end)?;
            self.start(&fail);
            self.line("unreachable");
        }
        self.start(&els_l);
        match els {
            Some(e) => {
                let w = body_want.cloned().or_else(|| out.ty.clone());
                let v = self.expr(e, w.as_ref())?;
                if super::list::reads_place(e) && !matches!(v.ty, ValTy::Never) {
                    self.retain(&v)?;
                }
                self.join_arm(&mut out, v, &end)?;
            }
            None => {
                let msg = self
                    .m
                    .cstr("internal error: a `select` with every arm off and no `else`");
                self.line(&format!("call void @agl_rt_stop(ptr {msg}, i32 {at})"));
                self.line("unreachable");
            }
        }
        self.start(&bad);
        self.line("unreachable");
        self.start(&end);
        let v = self.join_end(out)?;
        let payload = match (&v.ty, body_want) {
            (ValTy::Never, Some(t)) => t.clone(),
            (ValTy::Never, None) => ValTy::Unit,
            (t, _) => t.clone(),
        };
        let vp = if matches!(v.ty, ValTy::Never) {
            None
        } else {
            Some(self.spill(&v)?)
        };
        let code = self.alloca("i32");
        let post = self.label("selpost");
        self.release_scopes(depth)?;
        self.line(&format!("store i32 0, ptr {code}"));
        self.br(&post);
        self.start(&cancel);
        self.release_scopes(depth)?;
        self.line(&format!("store i32 {CANCELLED}, ptr {code}"));
        self.br(&post);
        self.scopes.pop();
        self.start(&post);
        let c = self.t();
        self.line(&format!("{c} = load i32, ptr {code}"));
        let errs = [(CANCELLED, self.error_ty("Cancelled", loc)?)];
        let pt = payload.clone();
        self.op_result(
            &c,
            payload,
            &errs,
            (Site::Select, loc),
            &mut |f| match &vp {
                Some(p) => f.load(pt.clone(), p),
                None if pt == ValTy::Unit => Ok(V::unit()),
                None => no("a `select` whose every arm leaves", Some(loc)),
            },
        )
    }

    /// `cell.with(io, f)`: the value is taken out of the cell, `f` runs on
    /// it through a pointer (its `mut` parameter), and it is stored back.
    /// A trap stores it back too, as `f` left it (DOC-SPEC 11, "A trap
    /// inside `with`").
    fn with(&mut self, cell: &V, io: &V, f: &V, loc: Loc) -> R<V> {
        let (ValTy::Locked(t), ValTy::Fn(_, ret)) = (&cell.ty, &f.ty) else {
            return no("`Locked.with` of this value", Some(loc));
        };
        let (t, ret) = ((**t).clone(), (**ret).clone());
        let out = self.alloca(&self.lty(&t)?);
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_with_take(ptr {}, ptr {}, ptr {out})",
            cell.op, io.op
        ));
        let errs = [(CANCELLED, self.error_ty("Cancelled", loc)?)];
        let (c, fv) = (cell.op.clone(), f.op.clone());
        self.op_result(&st, ret.clone(), &errs, (Site::With, loc), &mut |me| {
            me.with_call(&c, &fv, &out, &ret, loc)
        })
    }

    /// The call of `with`'s function `f` on the value taken from cell `c`
    /// into `out`, then the store back: also when the call passes the call
    /// limit, or `f` traps.
    fn with_call(&mut self, c: &str, f: &str, out: &str, ret: &ValTy, loc: Loc) -> R<V> {
        let at = self.m.loc(loc).to_string();
        let (fp, env) = (self.t(), self.t());
        self.line(&format!("{fp} = extractvalue {FN_LTY} {f}, 0"));
        self.line(&format!("{env} = extractvalue {FN_LTY} {f}, 1"));
        let rl = self.lty(ret)?;
        // In memory for the pad, as `save_depth`'s value is: `out` too,
        // whose address the sanitizer computes.
        let (cell, value) = (self.take("ptr"), self.take("ptr"));
        self.line(&format!("store volatile ptr {c}, ptr {cell}"));
        self.line(&format!("store volatile ptr {out}, ptr {value}"));
        let put = format!("call void @agl_rt_with_put(ptr {c}, ptr {out})");
        self.push_or(&at, Some(&put))?;
        let (r, ok, pad) = (self.t(), self.label("withok"), self.label("withpad"));
        self.line(&format!(
            "{r} = invoke {rl} {fp}(ptr {env}, i32 {at}, ptr {out}) to label %{ok} unwind label %{pad}"
        ));
        self.eh = true;
        self.start(&pad);
        let lp = self.t();
        self.line(&format!("{lp} = landingpad {{ ptr, i32 }} cleanup"));
        let (back, left) = (self.t(), self.t());
        self.line(&format!("{back} = load volatile ptr, ptr {cell}"));
        self.line(&format!("{left} = load volatile ptr, ptr {value}"));
        self.line(&format!(
            "call void @agl_rt_with_put(ptr {back}, ptr {left})"
        ));
        self.release_frame()?;
        self.line(&format!("resume {{ ptr, i32 }} {lp}"));
        self.give("ptr".into(), cell);
        self.give("ptr".into(), value);
        self.start(&ok);
        if matches!(ret, ValTy::Never) {
            return Ok(V::never());
        }
        self.line("call void @agl_rt_pop()");
        self.line(&put);
        Ok(V {
            op: r,
            ty: ret.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `agl-rt` `chan.rs` returns these: `OK` 0, `CANCELLED` 1, `CLOSED`
    /// 2, `NONE` 3.
    #[test]
    fn status_codes_keep_the_numbers_the_runtime_returns() {
        assert_eq!((CANCELLED, CLOSED), (1, 2));
    }
}
