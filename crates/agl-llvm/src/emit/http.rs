//! `std.http` (DOC-SPEC 9, 13 `std.http`; design 799): `http.text`,
//! pure, in both builds; under the simulated `Io`, `http.get` and
//! `http.send`, whose request `agl-rt`'s `net.rs` queues at an
//! `http.serve` and waits on the reply of, and `http.serve`, the
//! `net.serve` loop over a listener of requests. Under the real `Io`
//! those three are refused at build time (BK-4, AR-6); `http.json` and
//! the streaming members always (#217).

use super::net::{CANCELLED, FAILED, REFUSED, RESET, UNREACHABLE};
use super::{Fn, R, SITE_KINDS, Site, V, no};
use agl_ir::{Loc, Shape, ValTy};

/// Where a failed call's `Result` goes: its slot and type, the type of
/// its error, the trace entry it starts and the label after.
struct Out {
    slot: String,
    res: ValTy,
    err: ValTy,
    trace: usize,
    done: String,
}

impl Fn<'_, '_> {
    /// `http.name` on the evaluated arguments `vals`, which it only reads.
    pub(super) fn http_member(&mut self, name: &str, vals: &[V], loc: Loc) -> R<V> {
        match (name, vals) {
            ("text", [status, body]) => return self.http_text(status, body, loc),
            ("serve" | "get" | "send", _) if self.m.opts.simulate.is_none() => {
                return no(format!("`http.{name}` under the real `Io`"), Some(loc));
            }
            _ => {}
        }
        match (name, vals) {
            ("serve", [io, host, port, handler]) => self.http_serve(io, host, port, handler, loc),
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
            trace: self.m.loc(loc) * SITE_KINDS + site as usize,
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
        self.start(&cancel);
        let e = self.cancelled_value()?;
        self.http_fail(&out, e, loc)?;
        self.start(&bad_url);
        self.retain(&url)?;
        let e = self.http_err("BadUrl", &[url], loc)?;
        self.http_fail(&out, e, loc)?;
        self.start(&bad_hdr);
        let why = self.lit(b"a request header is not valid HTTP/1.1");
        let e = self.http_err("Protocol", &[why], loc)?;
        self.http_fail(&out, e, loc)?;
        for (l, cause) in [
            (&refused, "Refused"),
            (&unreachable, "Unreachable"),
            (&reset, "Reset"),
        ] {
            self.start(l);
            let e = self.connect_err(cause, loc)?;
            self.http_fail(&out, e, loc)?;
        }
        self.start(&out.done);
        self.load(out.res, &out.slot)
    }

    /// `http.serve(io, host, port, handler)` (`agl-interp` `http.serve`):
    /// an `http` listener opened as `Net.listen` opens one, a host that is
    /// no name or an address in use giving `Connect(Failed(…))` (NS-1);
    /// then the `net.serve` loop over its requests, after which the
    /// listener goes and the call gives `Err(Cancelled)` with no trace
    /// (NS-7). The handler's `Io` is its task's, under serve's group
    /// (NS-11).
    fn http_serve(&mut self, io: &V, host: &V, port: &V, handler: &V, loc: Loc) -> R<V> {
        let out = self.http_out(ValTy::Unit, Site::Serve, loc)?;
        let hp = self.spill(host)?;
        let lp = self.alloca("ptr");
        let sl = self.lty(&ValTy::Str)?;
        let why = self.alloca(&sl);
        let st = self.t();
        self.line(&format!(
            "{st} = call i32 @agl_rt_http_listen(ptr {}, ptr {hp}, i64 {}, ptr {lp}, ptr {why})",
            io.op, port.op
        ));
        let [serve, cancel, failed] =
            ["httpserve", "httpservecancel", "httpservefailed"].map(|l| self.label(l));
        self.line(&format!(
            "switch i32 {st}, label %{serve} [ i32 {CANCELLED}, label %{cancel} i32 {FAILED}, label %{failed} ]"
        ));
        self.start(&serve);
        let l = self.load(ValTy::Listener, &lp)?;
        self.serve_loop(io, &l, handler, true, loc)?;
        self.line(&format!(
            "call void @agl_rt_release(ptr {}, ptr @agl_rt_listener_drop)",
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
        self.start(&out.done);
        self.load(out.res, &out.slot)
    }
}
