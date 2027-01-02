//! `std.net` (DOC-SPEC 8 "Simulation", 9, 13; designs 736, 848):
//! `Net.listen` and `Net.connect`, `Listener.accept` and `Listener.port`,
//! `Conn.split` and
//! `Conn.reader`, each a call into `agl-rt` that returns a code this
//! module turns into the `Result`, and `net.serve`, emitted inline as
//! `agl run` runs it. Under the simulated `Io` the calls are `sim/net.rs`'s
//! `agl_rt_net_*`; under the real one, `net.rs`'s `agl_rt_real_*` on host
//! sockets ([`Fn::net_sym`]). `Net.only` makes a view of the capability's
//! scope that both check hosts against (design 791). `std.http` is in
//! `http.rs`; its `serve` shares the loop here.

use super::closure::FN_LTY;
use super::stream::BUFFER;
use super::{Fn, R, Site, V, no};
use agl_ir::{IntTy, Loc, Shape, ValTy};
use std::fmt::Write as _;

/// `agl-rt` `net.rs`'s codes.
const OK: i32 = 0;
pub(super) const CANCELLED: i32 = 1;
pub(super) const REFUSED: i32 = 2;
pub(super) const UNREACHABLE: i32 = 3;
pub(super) const FAILED: i32 = 4;
pub(super) const RESET: i32 = 5;
pub(super) const DENIED: i32 = 6;
pub(super) const PROTOCOL: i32 = 7;

impl Fn<'_, '_> {
    /// `owner.name` of `Net`, `Listener`, `Conn` or `net.serve` on the
    /// evaluated arguments `vals`, receiver first. Arguments are only
    /// read: a `take` one is emptied, and its owner releases it.
    pub(super) fn net_member(&mut self, owner: &str, name: &str, vals: &[V], loc: Loc) -> R<V> {
        if owner == "http" {
            return self.http_member(name, vals, loc);
        }
        match (owner, name, vals) {
            ("Net", "only", [io, hosts]) => self.only("agl_rt_net_only", io, hosts),
            // The type refuses the other operation, so the value is the
            // same one.
            ("Net", "connect_only" | "listen_only", [io]) => Ok(io.clone()),
            ("Net", "listen" | "connect", [io, host, port]) => {
                self.net_open(name, io, host, port, loc)
            }
            ("Listener", "accept", [l]) => self.accept(l, None, loc),
            // The port captured at `listen`; not a switch point (AR-72).
            ("Listener", "port", [l]) => {
                let v = self.t();
                let f = self.net_sym("listener_port");
                self.line(&format!("{v} = call i64 {f}(ptr {})", l.op));
                Ok(V {
                    op: v,
                    ty: ValTy::Int(IntTy::Int),
                })
            }
            ("Conn", "split", [c]) => self.split(c, loc),
            ("Conn", "reader", [c]) => {
                let (reset, stopped, eb, _, _) = self.pipe_errors(loc)?;
                let r = self.t();
                let f = self.net_sym("net_reader");
                self.line(&format!(
                    "{r} = call ptr {f}(ptr {}, ptr {reset}, ptr {stopped}, i64 {eb}, i64 {BUFFER})",
                    c.op
                ));
                Ok(V {
                    op: r,
                    ty: ValTy::Reader,
                })
            }
            ("net", "serve", [io, l, handler]) => {
                self.serve_loop(io, l, handler, false, None, loc)?;
                let (res, err, cancelled) = self.net_result(ValTy::Unit, loc)?;
                let cv = self.build(&cancelled, Some(0), &[])?;
                let e = self.coerce(cv, &err, Some(loc))?;
                self.build(&res, Some(1), &[e])
            }
            _ => no(format!("`{owner}.{name}`"), Some(loc)),
        }
    }

    /// `net.only(names)` or `proc.only(names)`: the view `agl-rt`'s `make`
    /// gives of capability `io` limited to `names`.
    pub(super) fn only(&mut self, make: &str, io: &V, names: &V) -> R<V> {
        let es = self.esize(&ValTy::Str)?;
        let v = self.t();
        self.line(&format!(
            "{v} = call ptr @{make}(ptr {}, ptr {}, i64 {es})",
            io.op, names.op
        ));
        Ok(V {
            op: v,
            ty: io.ty.clone(),
        })
    }

    /// `agl-rt`'s symbol `base` of the `Io` `main` runs under: the
    /// simulated network's `@agl_rt_<base>`, or the host's
    /// `@agl_rt_real_<base>` (design 848).
    pub(super) fn net_sym(&self, base: &str) -> String {
        if !self.m.opts.simulated() {
            format!("@agl_rt_real_{base}")
        } else {
            format!("@agl_rt_{base}")
        }
    }

    /// `Result<ok, net.Error | Cancelled>`, its error type, and
    /// `Cancelled`.
    fn net_result(&self, ok: ValTy, loc: Loc) -> R<(ValTy, ValTy, ValTy)> {
        let Some(e) = self.m.prog.std_type("net.Error") else {
            return no("`net.Error`", Some(loc));
        };
        let cancelled = ValTy::Named {
            ty: self.m.prog.prelude.cancelled,
            args: Vec::new(),
        };
        let err = ValTy::Union(vec![
            cancelled.clone(),
            ValTy::Named {
                ty: e,
                args: Vec::new(),
            },
        ]);
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![ok, err.clone()],
        };
        Ok((res, err, cancelled))
    }

    /// `net.<variant>(fields)`, which it takes.
    pub(super) fn net_err(&mut self, variant: &str, fields: &[V], loc: Loc) -> R<V> {
        let Some(e) = self.m.prog.std_type("net.Error") else {
            return no("`net.Error`", Some(loc));
        };
        let info = self.m.type_info(e)?;
        let Shape::Sum(vs) = &info.shape else {
            return no("`net.Error`", Some(loc));
        };
        let Some(v) = vs.iter().position(|v| v.name == variant) else {
            return no(format!("`net.{variant}`"), Some(loc));
        };
        let et = ValTy::Named {
            ty: e,
            args: Vec::new(),
        };
        self.build(&et, Some(v), fields)
    }

    /// The `Result` of a call whose code is `st`, the object at slot
    /// `out` on `OK`: `Err` for each other code of `codes`, which starts
    /// a return trace at `site` (AR-2), with `Failed`'s reason at slot
    /// `why`.
    fn net_outcome(
        &mut self,
        st: &str,
        ok: ValTy,
        (out, why): (&str, Option<&str>),
        codes: &[i32],
        site: Site,
        loc: Loc,
    ) -> R<V> {
        let (res, err, cancelled) = self.net_result(ok.clone(), loc)?;
        let rl = self.lty(&res)?;
        let slot = self.alloca(&rl);
        let done = self.label("netdone");
        let labels: Vec<String> = codes.iter().map(|_| self.label("netcase")).collect();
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
        let trace = self.m.loc(loc).trace(site as usize);
        for (code, l) in codes.iter().zip(&labels) {
            self.start(l);
            let e = match *code {
                OK => None,
                CANCELLED => Some(self.build(&cancelled, Some(0), &[])?),
                REFUSED => Some(self.net_err("Refused", &[], loc)?),
                UNREACHABLE => Some(self.net_err("Unreachable", &[], loc)?),
                RESET => Some(self.net_err("Reset", &[], loc)?),
                DENIED => {
                    let Some(why) = why else {
                        return no("a net call's host", Some(loc));
                    };
                    let h = self.load(ValTy::Str, why)?;
                    Some(self.net_err("Denied", &[h], loc)?)
                }
                _ => {
                    let Some(why) = why else {
                        return no("a net call's reason", Some(loc));
                    };
                    let w = self.load(ValTy::Str, why)?;
                    Some(self.net_err("Failed", &[w], loc)?)
                }
            };
            let r = match e {
                None => {
                    let o = self.load(ok.clone(), out)?;
                    self.build(&res, Some(0), &[o])?
                }
                Some(e) => {
                    let e = self.coerce(e, &err, Some(loc))?;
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

    /// `n.listen(host, port)` or `n.connect(host, port)` (`name`) through
    /// the capability's scope.
    fn net_open(&mut self, name: &str, io: &V, host: &V, port: &V, loc: Loc) -> R<V> {
        if !self.m.opts.simulated() {
            return self.real_net_open(name, io, host, port, loc);
        }
        let (ok, site, codes): (_, _, &[i32]) = if name == "listen" {
            (
                ValTy::Listener,
                Site::Listen,
                &[OK, CANCELLED, FAILED, DENIED],
            )
        } else {
            (
                ValTy::Conn,
                Site::Connect,
                &[OK, CANCELLED, REFUSED, UNREACHABLE, FAILED, DENIED],
            )
        };
        let hp = self.spill(host)?;
        let out = self.alloca("ptr");
        let sl = self.lty(&ValTy::Str)?;
        let why = self.alloca(&sl);
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_net_{name}(ptr {}, ptr {hp}, i64 {}, ptr {out}, ptr {why})",
            io.op, port.op
        ));
        self.net_outcome(&st, ok, (&out, Some(&why)), codes, site, loc)
    }

    /// `n.listen(host, port)` or `n.connect(host, port)` (`name`) on host
    /// sockets (design 848), whose host lookup may wait at the call's
    /// site and whose failures are any of the error map's.
    fn real_net_open(&mut self, name: &str, io: &V, host: &V, port: &V, loc: Loc) -> R<V> {
        let (ok, site) = if name == "listen" {
            (ValTy::Listener, Site::Listen)
        } else {
            (ValTy::Conn, Site::Connect)
        };
        let hp = self.spill(host)?;
        let out = self.alloca("ptr");
        let sl = self.lty(&ValTy::Str)?;
        let why = self.alloca(&sl);
        let at = self.m.loc(loc);
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_real_net_{name}(ptr {}, ptr {hp}, i64 {}, ptr {out}, ptr {why}, i32 {at})",
            io.op, port.op
        ));
        let codes = [OK, CANCELLED, REFUSED, UNREACHABLE, FAILED, RESET, DENIED];
        self.net_outcome(&st, ok, (&out, Some(&why)), &codes, site, loc)
    }

    /// `l.accept()` through `scope`, the running task's when `None`.
    fn accept(&mut self, l: &V, scope: Option<&V>, loc: Loc) -> R<V> {
        let out = self.alloca("ptr");
        let at = self.m.loc(loc);
        let s = scope.map_or("null".to_string(), |s| s.op.clone());
        if !self.m.opts.simulated() {
            let sl = self.lty(&ValTy::Str)?;
            let why = self.alloca(&sl);
            let st = self.t();
            self.line(&format!(
                "{st} = call i32 @agl_rt_real_net_accept(ptr {}, ptr {s}, ptr {out}, ptr {why}, i32 {at})",
                l.op
            ));
            let codes = [OK, CANCELLED, REFUSED, UNREACHABLE, FAILED, RESET];
            return self.net_outcome(
                &st,
                ValTy::Conn,
                (&out, Some(&why)),
                &codes,
                Site::Accept,
                loc,
            );
        }
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_net_accept(ptr {}, ptr {s}, ptr {out}, i32 {at})",
            l.op
        ));
        let codes = [OK, CANCELLED];
        self.net_outcome(&st, ValTy::Conn, (&out, None), &codes, Site::Accept, loc)
    }

    /// The errors a connection's pipe gives, built here so the runtime
    /// builds no sum: `stream.Net(net.Reset)` and `Cancelled` as
    /// `stream.Error | Cancelled`, each in a slot; their size in bytes,
    /// and that type's retain and release.
    fn pipe_errors(&mut self, loc: Loc) -> R<(String, String, u64, String, String)> {
        let err = self.stream_error_ty(loc)?;
        let reset = self.net_err("Reset", &[], loc)?;
        let reset = self.stream_err("Net", &[reset], &err, loc)?;
        let rp = self.spill(&reset)?;
        let cancelled = ValTy::Named {
            ty: self.m.prog.prelude.cancelled,
            args: Vec::new(),
        };
        let c = self.build(&cancelled, Some(0), &[])?;
        let c = self.coerce(c, &err, Some(loc))?;
        let cp = self.spill(&c)?;
        let (_, eb) = self.m.layout(&err, 0)?;
        let (er, ed) = (self.retain_fn(&err), self.release_fn(&err));
        Ok((rp, cp, eb, er, ed))
    }

    /// `c.split()`: the reader over its incoming half and the writer over
    /// its outgoing half.
    fn split(&mut self, c: &V, loc: Loc) -> R<V> {
        let (reset, stopped, eb, er, ed) = self.pipe_errors(loc)?;
        let out = self.alloca("[2 x ptr]");
        let f = self.net_sym("net_split");
        self.line(&format!(
            "call void {f}(ptr {}, ptr {reset}, ptr {stopped}, i64 {eb}, ptr {er}, ptr {ed}, i64 {BUFFER}, ptr {out})",
            c.op
        ));
        let ty = ValTy::Tuple(vec![ValTy::Reader, ValTy::Writer]);
        let l = self.lty(&ty)?;
        let (r, wp, w, a, b) = (self.t(), self.t(), self.t(), self.t(), self.t());
        self.line(&format!("{r} = load ptr, ptr {out}"));
        self.line(&format!(
            "{wp} = getelementptr [2 x ptr], ptr {out}, i32 0, i32 1"
        ));
        self.line(&format!("{w} = load ptr, ptr {wp}"));
        self.line(&format!("{a} = insertvalue {l} undef, ptr {r}, 0"));
        self.line(&format!("{b} = insertvalue {l} {a}, ptr {w}, 1"));
        Ok(V { op: b, ty })
    }

    /// The loop of `net.serve(io, listener, handler)`, or of `http.serve`
    /// (`http`) once its listener is open, at `loc` (DOC-SPEC 9, 13;
    /// NS-5, NS-7; `agl-interp` `serve`): a group in `io`'s scope; a loop
    /// of `accept` through `io`, each connection or request a task of the
    /// group whose entry `@served<k>` calls `handler` with the task's `Io`
    /// and the connection (the request) behind an isolation boundary.
    /// Cancelled, it ends the group, waiting for the handlers, and closes
    /// the listener; the caller makes `Err(Cancelled)`, which starts no
    /// return trace: it never reaches `main` (NS-7).
    /// `real` holds an `http.serve`'s host and port under the real `Io`
    /// (design 849): its items are `agl-rt` `real_http.rs`'s.
    pub(super) fn serve_loop(
        &mut self,
        io: &V,
        l: &V,
        handler: &V,
        http: bool,
        real: Option<(&V, &V)>,
        loc: Loc,
    ) -> R<()> {
        let what = if http { "`http.serve`" } else { "`net.serve`" };
        let ValTy::Fn(ps, ret) = &handler.ty else {
            return no(format!("{what} of this handler"), Some(loc));
        };
        let [_, (mode, item_ty)] = ps.as_slice() else {
            return no(format!("{what} of this handler"), Some(loc));
        };
        let rl = self.lty(ret)?;
        let at = self.m.loc(loc);
        let k = self.m.spawns;
        self.m.spawns += 1;
        // A trap in the handler is caught here: it is logged, the frames
        // it unwound released what they held, the connection included
        // once the handler took it; the task then ends with `()`, so the
        // group goes on, its end never raising. A fresh task's depth is
        // 0, so the entry's push is within the call limit. An http
        // handler reads the request its item owns; its response, marked,
        // is boxed and queued as the item's reply. The item goes as the
        // task ends: with its reply unsent after a trap, the client reads
        // `Reset` (NS-5).
        let conn_drop = self.net_sym("conn_drop");
        let item_drop = match (http, real) {
            (true, Some(_)) => "@agl_rt_real_http_item_drop",
            (true, None) => "@agl_rt_http_item_drop",
            _ => conn_drop.as_str(),
        };
        if http && real.is_some() {
            if *mode == agl_ir::Mode::Take {
                return no(format!("{what} of this handler"), Some(loc));
            }
            self.real_http_served(k, item_ty, ret, at, loc)?;
        } else {
            let (slot, load_arg, arg, done, unsent) = if http {
                if *mode == agl_ir::Mode::Take {
                    return no(format!("{what} of this handler"), Some(loc));
                }
                let il = self.lty(item_ty)?;
                let rel = self.release_fn(ret);
                let (_, size) = self.m.layout(ret, 0)?;
                let gone = format!("  call void @agl_rt_release(ptr %c, ptr {item_drop})\n");
                (
                    format!("  %vs = alloca {rl}\n"),
                    format!(
                        "  %rp = call ptr @agl_rt_http_item_request(ptr %c)\n  %rq = load {il}, ptr %rp\n"
                    ),
                    format!("{il} %rq"),
                    format!(
                        "  store {rl} %v, ptr %vs\n  call void @agl_rt_mark_into(ptr %vs, ptr {rel})\n  %b = call ptr @agl_rt_box(ptr %vs, i64 {size}, ptr {rel})\n  call void @agl_rt_http_reply(ptr %c, ptr %b)\n{gone}"
                    ),
                    gone,
                )
            } else {
                (
                    String::new(),
                    String::new(),
                    String::from("ptr %c"),
                    String::new(),
                    String::new(),
                )
            };
            let _ = write!(
                self.m.out,
                "define i32 @served{k}(ptr %t, ptr %f, ptr %env, ptr %slot) #0 personality ptr @agl_rt_personality {{\nentry:\n{slot}  %c = load ptr, ptr %slot\n{load_arg}  call i1 @agl_rt_push(i32 {at})\n  %v = invoke {rl} %f(ptr %env, i32 {at}, ptr %t, {arg}) to label %ok unwind label %caught\nok:\n  call void @agl_rt_pop()\n{done}  call void @agl_rt_release_env(ptr %env)\n  ret i32 0\ncaught:\n  %lp = landingpad {{ ptr, i32 }} catch ptr null\n  call void @agl_rt_leave(ptr null)\n  call void @agl_rt_handler_trapped()\n{unsent}  call void @agl_rt_release_env(ptr %env)\n  ret i32 0\n}}\n\n"
            );
        }
        let g = self.t();
        self.line(&format!(
            "{g} = call ptr @agl_rt_group_open(ptr {}, i32 {at})",
            io.op
        ));
        let (fp, env) = (self.t(), self.t());
        self.line(&format!("{fp} = extractvalue {FN_LTY} {}, 0", handler.op));
        self.line(&format!("{env} = extractvalue {FN_LTY} {}, 1", handler.op));
        let out = self.alloca("ptr");
        let (next, start, nospawn, ended) = (
            self.label("serveaccept"),
            self.label("servestart"),
            self.label("servenospawn"),
            self.label("serveended"),
        );
        self.br(&next);
        self.start(&next);
        let st = self.t();
        // The host's accept waits out its other failures itself (NS-7),
        // so either gives `OK` or `CANCELLED`.
        if let Some((host, port)) = real {
            let hp = self.spill(host)?;
            self.line(&format!(
                "{st} = call i32 @agl_rt_real_http_accept(ptr {}, ptr {}, ptr {out}, ptr {hp}, i64 {}, i32 {at})",
                l.op, io.op, port.op
            ));
        } else {
            let accept = if !http && !self.m.opts.simulated() {
                "@agl_rt_real_net_serve_accept"
            } else {
                "@agl_rt_net_accept"
            };
            self.line(&format!(
                "{st} = call i32 {accept}(ptr {}, ptr {}, ptr {out}, i32 {at})",
                l.op, io.op
            ));
        }
        let got = self.t();
        self.line(&format!("{got} = icmp eq i32 {st}, {OK}"));
        self.line(&format!("br i1 {got}, label %{start}, label %{ended}"));
        self.start(&start);
        let c = self.t();
        self.line(&format!("{c} = load ptr, ptr {out}"));
        // The task holds an owner of the handler, which its entry
        // releases.
        self.retain(handler)?;
        let t = self.t();
        self.line(&format!(
            "{t} = call ptr @agl_rt_serve_spawn(ptr {g}, ptr @served{k}, ptr {fp}, ptr {env}, ptr {c}, i32 {at})"
        ));
        let bad = self.t();
        self.line(&format!("{bad} = icmp eq ptr {t}, null"));
        self.line(&format!("br i1 {bad}, label %{nospawn}, label %{next}"));
        // The runtime wrote the `OutOfMemory` report: the connection and
        // the handler's owner are still here; the group is cancelled and
        // waited for, then the trap goes on.
        self.start(&nospawn);
        self.line(&format!(
            "call void @agl_rt_release(ptr {c}, ptr {item_drop})"
        ));
        self.release(handler)?;
        self.line(&format!("call i1 @agl_rt_group_end(ptr {g}, i32 1)"));
        self.raise()?;
        self.start(&ended);
        self.line(&format!("call i1 @agl_rt_group_end(ptr {g}, i32 0)"));
        // The listener stayed open while the handlers ended, so a
        // connection queued meanwhile is reset with the backlog (NS-7).
        let close = if http && real.is_some() {
            "@agl_rt_real_net_close".to_string()
        } else if http {
            "@agl_rt_net_close".to_string()
        } else {
            self.net_sym("net_close")
        };
        self.line(&format!("call void {close}(ptr {})", l.op));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `agl-rt` `net.rs` returns these codes.
    #[test]
    fn codes_keep_the_numbers_the_runtime_returns() {
        assert_eq!(
            (OK, CANCELLED, REFUSED, UNREACHABLE, FAILED, RESET),
            (0, 1, 2, 3, 4, 5)
        );
    }
}
