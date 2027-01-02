//! `std.http` (DOC-SPEC 9, 13 `std.http`; designs 799 and 849):
//! `http.text` and `http.json`, pure, in both builds; under the simulated
//! `Io`, `http.get` and `http.send`, whose request `agl-rt`'s
//! `sim/net.rs` queues at an `http.serve` and waits on the reply of, and
//! `http.serve`, the `net.serve` loop over a listener of requests; under
//! the real `Io` the same three over host sockets, through `agl-rt`'s
//! `real_http.rs`. The streaming members are refused (#217).

use super::net::{CANCELLED, DENIED, FAILED, PROTOCOL, REFUSED, RESET, UNREACHABLE};
use super::{At, Fn, R, Site, V, no};
use agl_ir::{Loc, Shape, ValTy};
use std::fmt::Write as _;

/// Where a failed call's `Result` goes: its slot and type, the type of
/// its error, the trace entry it starts and the label after.
struct Out {
    slot: String,
    res: ValTy,
    err: ValTy,
    trace: At,
    done: String,
}

impl Fn<'_, '_> {
    /// `http.name` on the evaluated arguments `vals`, which it only reads.
    pub(super) fn http_member(&mut self, name: &str, vals: &[V], loc: Loc) -> R<V> {
        if let ("text", [status, body]) = (name, vals) {
            return self.http_text(status, body, loc);
        }
        match (name, vals) {
            ("serve", [io, net, host, port, handler]) => {
                self.http_serve([io, net], host, port, handler, loc)
            }
            ("get", [net, url]) => self.http_get(net, url, loc),
            ("send", [net, req]) => self.http_send(net, req, Site::HttpSend, loc),
            _ => no(format!("`http.{name}`"), Some(loc)),
        }
    }

    /// Std type `http.name`.
    fn http_ty(&self, name: &str, loc: Loc) -> R<ValTy> {
        match self.m.prog.std_type(&format!("http.{name}")) {
            Some(ty) => Ok(ValTy::Named {
                ty,
                args: Vec::new(),
            }),
            None => no(format!("`http.{name}`"), Some(loc)),
        }
    }

    /// The index of variant `name` of std sum `t`.
    fn http_variant(&self, t: &ValTy, name: &str, loc: Loc) -> R<usize> {
        let ValTy::Named { ty, .. } = t else {
            return no(format!("`{name}`"), Some(loc));
        };
        let info = self.m.type_info(*ty)?;
        let Shape::Sum(vs) = &info.shape else {
            return no(format!("`{name}`"), Some(loc));
        };
        match vs.iter().position(|v| v.name == name) {
            Some(i) => Ok(i),
            None => no(format!("`{name}`"), Some(loc)),
        }
    }

    /// `http.<variant>(fields)`, which it takes.
    fn http_err(&mut self, variant: &str, fields: &[V], loc: Loc) -> R<V> {
        let et = self.http_ty("Error", loc)?;
        let v = self.http_variant(&et, variant, loc)?;
        self.build(&et, Some(v), fields)
    }

    /// The declaration of record `t`.
    fn decl_of(t: &ValTy, loc: Loc) -> R<agl_ir::TypeId> {
        match t {
            ValTy::Named { ty, .. } => Ok(*ty),
            _ => no("an `http` record of this type", Some(loc)),
        }
    }

    /// A `Result<ok, http.Error | Cancelled>` in a fresh slot, its trace
    /// site `site`.
    fn http_out(&mut self, ok: ValTy, site: Site, loc: Loc) -> R<Out> {
        let cancelled = ValTy::Named {
            ty: self.m.prog.prelude.cancelled,
            args: Vec::new(),
        };
        let err = ValTy::Union(vec![cancelled, self.http_ty("Error", loc)?]);
        let res = ValTy::Named {
            ty: self.m.prog.prelude.result,
            args: vec![ok, err.clone()],
        };
        let rl = self.lty(&res)?;
        Ok(Out {
            slot: self.alloca(&rl),
            res,
            err,
            trace: self.m.loc(loc).trace(site as usize),
            done: self.label("httpdone"),
        })
    }

    /// Stores `Err(e)` at `out`, its trace started, and goes to the end.
    fn http_fail(&mut self, out: &Out, e: V, loc: Loc) -> R<()> {
        let e = self.coerce(e, &out.err, Some(loc))?;
        let r = self.build(&out.res, Some(1), &[e])?;
        let rl = self.lty(&out.res)?;
        self.line(&format!("store {rl} {}, ptr {}", r.op, out.slot));
        let tp = self.t();
        self.line(&format!(
            "{tp} = getelementptr {rl}, ptr {}, i32 0, i32 2",
            out.slot
        ));
        self.line(&format!(
            "call void @agl_trace_push(ptr {tp}, i32 {})",
            out.trace
        ));
        self.br(&out.done);
        Ok(())
    }

    /// Stores `Ok(v)` at `out` and goes to the end.
    fn http_ok(&mut self, out: &Out, v: V) -> R<()> {
        let r = self.build(&out.res, Some(0), &[v])?;
        let rl = self.lty(&out.res)?;
        self.line(&format!("store {rl} {}, ptr {}", r.op, out.slot));
        self.br(&out.done);
        Ok(())
    }

    /// `Cancelled` as a value.
    fn cancelled_value(&mut self) -> R<V> {
        let c = ValTy::Named {
            ty: self.m.prog.prelude.cancelled,
            args: Vec::new(),
        };
        self.build(&c, Some(0), &[])
    }

    /// `http.Connect(net.<cause>)`.
    fn connect_err(&mut self, cause: &str, loc: Loc) -> R<V> {
        let c = self.net_err(cause, &[], loc)?;
        self.http_err("Connect", &[c], loc)
    }

    /// `http.text(status, body)` (NH-5): a `Response` of `status`, one
    /// `content-type` header and `body`'s bytes. `Status` is a refinement
    /// the checker proved.
    fn http_text(&mut self, status: &V, body: &V, loc: Loc) -> R<V> {
        // A view of the same buffer, one more owner of it.
        self.retain(body)?;
        self.http_response(status, b"text/plain; charset=utf-8", body, loc)
    }

    /// `http.json(status, value)` (JS-11, NH-5): a `Response` of `status`,
    /// its content type JSON, its body `json.encode(value)`'s bytes.
    pub(super) fn http_json(
        &mut self,
        status: &V,
        value: &V,
        codec: Option<agl_ir::CodecId>,
        loc: Loc,
    ) -> R<V> {
        let text = self.json_encode(value, codec, loc)?;
        self.http_response(status, b"application/json", &text, loc)
    }

    /// A `Response` of `status`, one `content-type` header of `kind`, and
    /// `body`, whose owner it takes.
    fn http_response(&mut self, status: &V, kind: &[u8], body: &V, loc: Loc) -> R<V> {
        let resp = self.http_ty("Response", loc)?;
        let pair = ValTy::Tuple(vec![ValTy::Str, ValTy::Str]);
        let pl = self.lty(&pair)?;
        let (k, v) = (self.lit(b"content-type"), self.lit(kind));
        let (a, b) = (self.t(), self.t());
        self.line(&format!("{a} = insertvalue {pl} undef, %str {}, 0", k.op));
        self.line(&format!("{b} = insertvalue {pl} {a}, %str {}, 1", v.op));
        let l = self.new_list(&pair, "1")?;
        self.put(
            &l,
            &pair,
            "0",
            &V {
                op: b,
                ty: pair.clone(),
            },
        )?;
        self.set_len(&l, "1");
        let headers = V {
            op: l,
            ty: ValTy::List(Box::new(pair)),
        };
        let bytes = V {
            op: body.op.clone(),
            ty: ValTy::Bytes,
        };
        self.build(&resp, None, &[status.clone(), headers, bytes])
    }

    /// `http.get(net, url)` (NH-6): `send` of `Request(Get, url, [],
    /// empty)`, its trace site `get`.
    fn http_get(&mut self, net: &V, url: &V, loc: Loc) -> R<V> {
        let method = self.http_ty("Method", loc)?;
        let get = self.http_variant(&method, "Get", loc)?;
        let m = self.build(&method, Some(get), &[])?;
        let pair = ValTy::Tuple(vec![ValTy::Str, ValTy::Str]);
        let hs = self.new_list(&pair, "0")?;
        self.set_len(&hs, "0");
        let headers = V {
            op: hs,
            ty: ValTy::List(Box::new(pair)),
        };
        let body = V {
            op: self.lit(b"").op,
            ty: ValTy::Bytes,
        };
        self.retain(url)?;
        let rt = self.http_ty("Request", loc)?;
        let req = self.build(&rt, None, &[m, url.clone(), headers, body])?;
        let r = self.http_send(net, &req, Site::Get, loc)?;
        self.release(&req)?;
        Ok(r)
    }

    /// `http.send(net, req)` (`agl-interp` `http_send`), its checks in
    /// NH-2's order: the call's one switch point, the URL, the request's
    /// headers; then the request, boxed and marked, goes to the runtime,
    /// which queues it and waits for the reply; then the response's
    /// headers, and no body for `Head` (NH-6). Each `Err` starts a trace
    /// at `site`.
    fn http_send(&mut self, net: &V, req: &V, site: Site, loc: Loc) -> R<V> {
        let rq_ty = req.ty.clone();
        let rq = Self::decl_of(&rq_ty, loc)?;
        let rs_ty = self.http_ty("Response", loc)?;
        let rs = Self::decl_of(&rs_ty, loc)?;
        let method = self.http_ty("Method", loc)?;
        let head_ix = self.http_variant(&method, "Head", loc)?;
        let pair = ValTy::Tuple(vec![ValTy::Str, ValTy::Str]);
        let hl = ValTy::List(Box::new(pair.clone()));
        let out = self.http_out(rs_ty.clone(), site, loc)?;
        let at = self.m.loc(loc);
        let [cancel, url_l, bad_url, hdr_l, bad_hdr, go] = [
            "httpcancel",
            "httpurl",
            "httpbadurl",
            "httphdr",
            "httpbadhdr",
            "httpgo",
        ]
        .map(|l| self.label(l));
        let c = self.t();
        self.line(&format!("{c} = call i1 @agl_rt_io_point(ptr {})", net.op));
        self.line(&format!("br i1 {c}, label %{cancel}, label %{url_l}"));
        self.start(&url_l);
        let url = self.field_of(req, 1, &ValTy::Str, rq)?;
        let up = self.spill(&url)?;
        let ok = self.t();
        self.line(&format!("{ok} = call i1 @agl_rt_http_url_ok(ptr {up})"));
        self.line(&format!("br i1 {ok}, label %{hdr_l}, label %{bad_url}"));
        self.start(&hdr_l);
        let hs = self.field_of(req, 2, &hl, rq)?;
        let es = self.esize(&pair)?;
        let ok = self.t();
        self.line(&format!(
            "{ok} = call i1 @agl_rt_http_headers_ok(ptr {}, i64 {es})",
            hs.op
        ));
        self.line(&format!("br i1 {ok}, label %{go}, label %{bad_hdr}"));
        self.start(&go);
        if !self.m.opts.simulated() {
            return self.real_send(
                net,
                req,
                out,
                (url, &up),
                [&cancel, &bad_url, &bad_hdr],
                loc,
            );
        }
        // NH-2's narrowing step (NH-4): a host a narrowed `Net` may not
        // reach is `Connect(Denied(host))`, the host as the URL writes it.
        let sl = self.lty(&ValTy::Str)?;
        let host = self.alloca(&sl);
        let (denied, allowed) = (self.label("httpdenied"), self.label("httpallowed"));
        let ok = self.t();
        self.line(&format!(
            "{ok} = call i1 @agl_rt_http_allows(ptr {}, ptr {up}, ptr {host})",
            net.op
        ));
        self.line(&format!("br i1 {ok}, label %{allowed}, label %{denied}"));
        self.start(&denied);
        let h = self.load(ValTy::Str, &host)?;
        let cause = self.net_err("Denied", &[h], loc)?;
        let e = self.http_err("Connect", &[cause], loc)?;
        self.http_fail(&out, e, loc)?;
        self.start(&allowed);
        let m = self.field_of(req, 0, &method, rq)?;
        let ml = self.lty(&method)?;
        let tag = self.t();
        self.line(&format!("{tag} = extractvalue {ml} {}, 0", m.op));
        let head = self.t();
        self.line(&format!("{head} = icmp eq i32 {tag}, {head_ix}"));
        // The box takes an owner of the request; it crosses tasks.
        self.retain(req)?;
        let rp = self.spill(req)?;
        let rel = self.release_fn(&rq_ty);
        self.line(&format!("call void @agl_rt_mark_into(ptr {rp}, ptr {rel})"));
        let (_, size) = self.m.layout(&rq_ty, 0)?;
        let bx = self.t();
        self.line(&format!(
            "{bx} = call ptr @agl_rt_box(ptr {rp}, i64 {size}, ptr {rel})"
        ));
        let got = self.alloca("ptr");
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_http_request(ptr {}, ptr {up}, ptr {bx}, ptr {got}, i32 {at})",
            net.op
        ));
        let [
            ok_l,
            refused,
            unreachable,
            reset,
            bad_resp,
            good,
            empty,
            answered,
        ] = [
            "httpok",
            "httprefused",
            "httpunreachable",
            "httpreset",
            "httpbadresp",
            "httpgood",
            "httphead",
            "httpanswered",
        ]
        .map(|l| self.label(l));
        self.line(&format!(
            "switch i32 {st}, label %{ok_l} [ i32 {CANCELLED}, label %{cancel} i32 {REFUSED}, label %{refused} i32 {UNREACHABLE}, label %{unreachable} i32 {RESET}, label %{reset} ]"
        ));
        // The response: the box's value, one more owner of it, then the
        // box goes.
        self.start(&ok_l);
        let b = self.t();
        self.line(&format!("{b} = load ptr, ptr {got}"));
        let pay = self.t();
        self.line(&format!("{pay} = call ptr @agl_rt_box_value(ptr {b})"));
        let resp = self.load(rs_ty.clone(), &pay)?;
        self.retain(&resp)?;
        self.line(&format!(
            "call void @agl_rt_release(ptr {b}, ptr @agl_rt_box_drop)"
        ));
        let rh = self.field_of(&resp, 1, &hl, rs)?;
        let ok = self.t();
        self.line(&format!(
            "{ok} = call i1 @agl_rt_http_headers_ok(ptr {}, i64 {es})",
            rh.op
        ));
        self.line(&format!("br i1 {ok}, label %{good}, label %{bad_resp}"));
        self.start(&good);
        let rsl = self.lty(&rs_ty)?;
        let kept = self.spill(&resp)?;
        self.line(&format!("br i1 {head}, label %{empty}, label %{answered}"));
        // NH-6: a response to `Head` carries no body.
        self.start(&empty);
        let body = self.field_of(&resp, 2, &ValTy::Bytes, rs)?;
        self.release(&body)?;
        let none = self.lit(b"");
        let r = self.t();
        self.line(&format!(
            "{r} = insertvalue {rsl} {}, %str {}, 2",
            resp.op, none.op
        ));
        self.line(&format!("store {rsl} {r}, ptr {kept}"));
        self.br(&answered);
        self.start(&answered);
        let r = self.load(rs_ty, &kept)?;
        self.http_ok(&out, r)?;
        self.start(&bad_resp);
        self.release(&resp)?;
        let why = self.lit(b"a response header is not valid HTTP/1.1");
        let e = self.http_err("Protocol", &[why], loc)?;
        self.http_fail(&out, e, loc)?;
        let causes = [
            (refused.as_str(), "Refused"),
            (unreachable.as_str(), "Unreachable"),
            (reset.as_str(), "Reset"),
        ];
        self.send_tail(out, url, [&cancel, &bad_url, &bad_hdr], &causes, loc)
    }

    /// The end of `http.send`: the blocks of a cancelled call, a bad URL,
    /// a bad request header and each `Connect(cause)` at its label, then
    /// the call's `Result`.
    fn send_tail(
        &mut self,
        out: Out,
        url: V,
        [cancel, bad_url, bad_hdr]: [&str; 3],
        causes: &[(&str, &str)],
        loc: Loc,
    ) -> R<V> {
        self.start(cancel);
        let e = self.cancelled_value()?;
        self.http_fail(&out, e, loc)?;
        self.start(bad_url);
        self.retain(&url)?;
        let e = self.http_err("BadUrl", &[url], loc)?;
        self.http_fail(&out, e, loc)?;
        self.start(bad_hdr);
        let why = self.lit(b"a request header is not valid HTTP/1.1");
        let e = self.http_err("Protocol", &[why], loc)?;
        self.http_fail(&out, e, loc)?;
        for (l, cause) in causes {
            self.start(l);
            let e = self.connect_err(cause, loc)?;
            self.http_fail(&out, e, loc)?;
        }
        self.start(&out.done);
        self.load(out.res, &out.slot)
    }

    /// `http.serve(io, net, host, port, handler)` (`agl-interp`
    /// `http.serve`): an `http` listener opened through `net` as
    /// `Net.listen` opens one, each of its errors a `Connect(cause)`
    /// (NS-1, NC-5); then the `net.serve` loop over its requests, after which the
    /// listener goes and the call gives `Err(Cancelled)` with no trace
    /// (NS-7). The handler's `Io` is its task's, under serve's group
    /// (NS-11).
    fn http_serve(
        &mut self,
        [io, net]: [&V; 2],
        host: &V,
        port: &V,
        handler: &V,
        loc: Loc,
    ) -> R<V> {
        let out = self.http_out(ValTy::Unit, Site::Serve, loc)?;
        let hp = self.spill(host)?;
        let lp = self.alloca("ptr");
        let sl = self.lty(&ValTy::Str)?;
        let why = self.alloca(&sl);
        let st = self.t();
        let real = !self.m.opts.simulated();
        let [serve, cancel, failed, denied, refused, unreachable, reset] = [
            "httpserve",
            "httpservecancel",
            "httpservefailed",
            "httpservedenied",
            "httpserverefused",
            "httpserveunreachable",
            "httpservereset",
        ]
        .map(|l| self.label(l));
        if real {
            // `Net.listen`'s checks and errors (design 848), each
            // `Connect(cause)`.
            let at = self.m.loc(loc);
            self.line(&format!(
                "{st} = call i32 @agl_rt_real_http_listen(ptr {}, ptr {}, ptr {hp}, i64 {}, ptr {lp}, ptr {why}, i32 {at})",
                io.op, net.op, port.op
            ));
            self.line(&format!(
                "switch i32 {st}, label %{serve} [ i32 {CANCELLED}, label %{cancel} i32 {FAILED}, label %{failed} i32 {DENIED}, label %{denied} i32 {REFUSED}, label %{refused} i32 {UNREACHABLE}, label %{unreachable} i32 {RESET}, label %{reset} ]"
            ));
        } else {
            self.line(&format!(
                "{st} = call i32 @agl_rt_http_listen(ptr {}, ptr {}, ptr {hp}, i64 {}, ptr {lp}, ptr {why})",
                io.op, net.op, port.op
            ));
            self.line(&format!(
                "switch i32 {st}, label %{serve} [ i32 {CANCELLED}, label %{cancel} i32 {FAILED}, label %{failed} i32 {DENIED}, label %{denied} ]"
            ));
        }
        self.start(&serve);
        let l = self.load(ValTy::Listener, &lp)?;
        self.serve_loop(io, &l, handler, true, real.then_some((host, port)), loc)?;
        let drop = if real {
            "@agl_rt_real_listener_drop"
        } else {
            "@agl_rt_listener_drop"
        };
        self.line(&format!(
            "call void @agl_rt_release(ptr {}, ptr {drop})",
            l.op
        ));
        let cv = self.cancelled_value()?;
        let e = self.coerce(cv, &out.err, Some(loc))?;
        let r = self.build(&out.res, Some(1), &[e])?;
        let rl = self.lty(&out.res)?;
        self.line(&format!("store {rl} {}, ptr {}", r.op, out.slot));
        self.br(&out.done);
        self.start(&cancel);
        let e = self.cancelled_value()?;
        self.http_fail(&out, e, loc)?;
        self.start(&failed);
        let w = self.load(ValTy::Str, &why)?;
        let cause = self.net_err("Failed", &[w], loc)?;
        let e = self.http_err("Connect", &[cause], loc)?;
        self.http_fail(&out, e, loc)?;
        self.start(&denied);
        let w = self.load(ValTy::Str, &why)?;
        let cause = self.net_err("Denied", &[w], loc)?;
        let e = self.http_err("Connect", &[cause], loc)?;
        self.http_fail(&out, e, loc)?;
        if real {
            for (l, cause) in [
                (&refused, "Refused"),
                (&unreachable, "Unreachable"),
                (&reset, "Reset"),
            ] {
                self.start(l);
                let e = self.connect_err(cause, loc)?;
                self.http_fail(&out, e, loc)?;
            }
        }
        self.start(&out.done);
        self.load(out.res, &out.slot)
    }
    /// `http.send` under the real `Io` (design 849), after NH-2's switch
    /// point and its URL and header checks: `agl-rt`'s
    /// `agl_rt_real_http_send` makes the `https` check, the narrowing, the
    /// connect and the exchange; its code picks the `Result`.
    fn real_send(
        &mut self,
        net: &V,
        req: &V,
        out: Out,
        (url, up): (V, &str),
        labels: [&str; 3],
        loc: Loc,
    ) -> R<V> {
        let rq = Self::decl_of(&req.ty, loc)?;
        let rs_ty = self.http_ty("Response", loc)?;
        let method = self.http_ty("Method", loc)?;
        let pair = ValTy::Tuple(vec![ValTy::Str, ValTy::Str]);
        let hl = ValTy::List(Box::new(pair.clone()));
        let at = self.m.loc(loc);
        let m = self.field_of(req, 0, &method, rq)?;
        let ml = self.lty(&method)?;
        let tag = self.t();
        self.line(&format!("{tag} = extractvalue {ml} {}, 0", m.op));
        let hs = self.field_of(req, 2, &hl, rq)?;
        let es = self.esize(&pair)?;
        let body = self.field_of(req, 3, &ValTy::Bytes, rq)?;
        let bp = self.spill(&body)?;
        let sl = self.lty(&ValTy::Str)?;
        let (st, rh) = (self.alloca("i64"), self.alloca("ptr"));
        let (rb, why) = (self.alloca(&sl), self.alloca(&sl));
        let code = self.t();
        self.line(&format!(
            "{code} = call i32 @agl_rt_real_http_send(ptr {}, i32 {tag}, ptr {up}, ptr {}, i64 {es}, ptr {bp}, ptr {st}, ptr {rh}, ptr {rb}, ptr {why}, i32 {at})",
            net.op, hs.op
        ));
        let [ok, failed, denied, protocol, refused, unreachable, reset] = [
            "httprealok",
            "httprealfailed",
            "httprealdenied",
            "httprealprotocol",
            "httprealrefused",
            "httprealunreachable",
            "httprealreset",
        ]
        .map(|l| self.label(l));
        let [cancel, ..] = labels;
        self.line(&format!(
            "switch i32 {code}, label %{ok} [ i32 {CANCELLED}, label %{cancel} i32 {REFUSED}, label %{refused} i32 {UNREACHABLE}, label %{unreachable} i32 {RESET}, label %{reset} i32 {FAILED}, label %{failed} i32 {DENIED}, label %{denied} i32 {PROTOCOL}, label %{protocol} ]"
        ));
        self.start(&ok);
        let Some(status_ty) = self.m.fields(&rs_ty, None)?.first().cloned() else {
            return no("an `http.Response` with no status", Some(loc));
        };
        let s = self.load(status_ty, &st)?;
        let h = self.load(hl, &rh)?;
        let b = self.load(ValTy::Bytes, &rb)?;
        let r = self.build(&rs_ty, None, &[s, h, b])?;
        self.http_ok(&out, r)?;
        for (l, variant) in [(&failed, "Failed"), (&denied, "Denied")] {
            self.start(l);
            let w = self.load(ValTy::Str, &why)?;
            let cause = self.net_err(variant, &[w], loc)?;
            let e = self.http_err("Connect", &[cause], loc)?;
            self.http_fail(&out, e, loc)?;
        }
        self.start(&protocol);
        let w = self.load(ValTy::Str, &why)?;
        let e = self.http_err("Protocol", &[w], loc)?;
        self.http_fail(&out, e, loc)?;
        let causes = [
            (refused.as_str(), "Refused"),
            (unreachable.as_str(), "Unreachable"),
            (reset.as_str(), "Reset"),
        ];
        self.send_tail(out, url, labels, &causes, loc)
    }

    /// The task entry `@served<k>` of a real `http.serve` (design 849),
    /// for a handler from `item` (`http.Request`) to `ret`
    /// (`http.Response`): `agl-rt` reads the request, `@hrq<k>` builds
    /// it, the handler runs behind the isolation boundary (as
    /// `serve_loop`'s entry), `@hrs<k>` takes the response apart and
    /// `agl-rt` writes it. A request not read, or a trap, leaves the
    /// connection to the item's drop.
    pub(super) fn real_http_served(
        &mut self,
        k: usize,
        item: &ValTy,
        ret: &ValTy,
        at: At,
        loc: Loc,
    ) -> R<()> {
        let method = self.http_ty("Method", loc)?;
        let pair = ValTy::Tuple(vec![ValTy::Str, ValTy::Str]);
        let hl = ValTy::List(Box::new(pair.clone()));
        let pl = self.lty(&pair)?;
        let (il, rl) = (self.lty(item)?, self.lty(ret)?);
        let (rel_q, rel_r) = (self.release_fn(item), self.release_fn(ret));
        let rs = Self::decl_of(ret, loc)?;
        let Some(status_ty) = self.m.fields(ret, None)?.first().cloned() else {
            return no("an `http.Response` with no status", Some(loc));
        };
        let sl = self.lty(&status_ty)?;
        let mut helpers = String::new();
        {
            let mut me = Fn::blank(&mut *self.m, self.id, self.f, Vec::new(), ValTy::Unit);
            let m0 = me.build(&method, Some(0), &[])?;
            let ml = me.lty(&method)?;
            let mv = me.t();
            me.line(&format!("{mv} = insertvalue {ml} {}, i32 %m, 0", m0.op));
            let url = me.load(ValTy::Str, "%u")?;
            let hs = V {
                op: "%h".into(),
                ty: hl.clone(),
            };
            let body = me.load(ValTy::Bytes, "%b")?;
            let m = V { op: mv, ty: method };
            let rq = me.build(item, None, &[m, url, hs, body])?;
            me.line(&format!("ret {il} {}", rq.op));
            let _ = write!(
                helpers,
                "define private {il} @hrq{k}(i32 %m, ptr %u, ptr %h, ptr %b) {} {{\nentry:\n{}{}}}\n\n",
                me.attrs(),
                me.allocas,
                me.body
            );
        }
        {
            let mut me = Fn::blank(&mut *self.m, self.id, self.f, Vec::new(), ValTy::Unit);
            let v = me.load(ret.clone(), "%v")?;
            let s = me.field_of(&v, 0, &status_ty, rs)?;
            me.line(&format!("store {sl} {}, ptr %st", s.op));
            let h = me.field_of(&v, 1, &hl, rs)?;
            me.line(&format!("store ptr {}, ptr %h", h.op));
            let b = me.field_of(&v, 2, &ValTy::Bytes, rs)?;
            let bl = me.lty(&ValTy::Bytes)?;
            me.line(&format!("store {bl} {}, ptr %b", b.op));
            me.line("ret void");
            let _ = write!(
                helpers,
                "define private void @hrs{k}(ptr %v, ptr %st, ptr %h, ptr %b) {} {{\nentry:\n{}{}}}\n\n",
                me.attrs(),
                me.allocas,
                me.body
            );
        }
        let drop = "call void @agl_rt_release(ptr %c, ptr @agl_rt_real_http_item_drop)";
        let _ = write!(
            self.m.out,
            "{helpers}define i32 @served{k}(ptr %t, ptr %f, ptr %env, ptr %slot) #0 personality ptr @agl_rt_personality {{\nentry:\n  %c = load ptr, ptr %slot\n  %m = alloca i32\n  %u = alloca %str\n  %h = alloca ptr\n  %b = alloca %str\n  %rqs = alloca {il}\n  %vs = alloca {rl}\n  %st = alloca {sl}\n  %rh = alloca ptr\n  %rb = alloca %str\n  %esp = getelementptr {pl}, ptr null, i32 1\n  %es = ptrtoint ptr %esp to i64\n  %got = call i1 @agl_rt_real_http_read(ptr %c, ptr %m, ptr %u, ptr %h, i64 %es, ptr %b, i32 {at})\n  br i1 %got, label %call, label %skip\nskip:\n  {drop}\n  call void @agl_rt_release_env(ptr %env)\n  ret i32 0\ncall:\n  %mv = load i32, ptr %m\n  %hv = load ptr, ptr %h\n  %rq = call {il} @hrq{k}(i32 %mv, ptr %u, ptr %hv, ptr %b)\n  store {il} %rq, ptr %rqs\n  call i1 @agl_rt_push(i32 {at})\n  %v = invoke {rl} %f(ptr %env, i32 {at}, ptr %t, {il} %rq) to label %ok unwind label %caught\nok:\n  call void @agl_rt_pop()\n  call void {rel_q}(ptr %rqs)\n  store {rl} %v, ptr %vs\n  call void @hrs{k}(ptr %vs, ptr %st, ptr %rh, ptr %rb)\n  %sv = load {sl}, ptr %st\n  %rhv = load ptr, ptr %rh\n  call void @agl_rt_real_http_respond(ptr %c, i32 %mv, i64 %sv, ptr %rhv, i64 %es, ptr %rb, i32 {at})\n  call void {rel_r}(ptr %vs)\n  {drop}\n  call void @agl_rt_release_env(ptr %env)\n  ret i32 0\ncaught:\n  %lp = landingpad {{ ptr, i32 }} catch ptr null\n  call void @agl_rt_leave(ptr null)\n  call void @agl_rt_handler_trapped()\n  call void {rel_q}(ptr %rqs)\n  {drop}\n  call void @agl_rt_release_env(ptr %env)\n  ret i32 0\n}}\n\n"
        );
        Ok(())
    }
}
