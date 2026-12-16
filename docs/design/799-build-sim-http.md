# 799: compile simulated HTTP (`http.serve`, `get`, `send`, `text`)

**Implements:** DOC-SPEC 9, 13 `std.http`, 15 (BK-35). **Pitfalls:** IMP-20, IMP-21. **Status:** built

## Scope
`agl build` compiles `http.serve`, `http.get`, `http.send` and `http.text` for simulated builds, on
top of the compiled simulated network (design 736-build-sim-net, BK-68). Last part of #736.
- **Not here:** `http.json` (needs compiled JSON; stays refused), streaming HTTP (#217: `fetch`,
  `upload`, `serve_streams`, `Responder.start` stay refused in both builds), `Net.only`/`Denied`
  (#791), `testing.host` (test-only, SIM-6: a seeded `main` never reaches NH-7's scripted-host
  branch or NH-8).
- **Real `Io`:** each call refused at emit time (BK-4, AR-6); `agl-run/1013-http-serve-not-built`
  stays on build-skip and gains a `build-stderr`. `http.text` is pure and compiles in both.

## Design
Reference: `crates/agl-interp/src/natives/net.rs` — entries `http.serve/send/get/text`,
`http_send`, `request`, `response`, `served`, `status_of`, `headers_ok`, `url_host`, `url_port`,
`host_name`; rows NH-1..NH-9, NS-6, NS-7, NS-11.

**Runtime (`crates/agl-rt/src/sim/net.rs`, extended):**
- *URL and headers*: `url_host`, `url_port` (NH-1, NS-6: 80 for http, 443 for https) and
  `headers_ok` (NH-9) ported as pure Rust with the interpreter's unit tests. `headers_ok` reads a
  compiled `List<(String, String)>` as `agl_rt_log` does (two `Str`s per element).
- *Served listeners*: `http.serve` opens a table entry with `http = true` (the flag BK-68 left
  unused). `connect` to it is `Refused` (NS-2); `listen` at its address is `Failed "address in use"`.
- *Requests*: an http backlog item is a counted box `{ request, reply }`: `request` is a box holding
  the compiled `http.Request` value (the emitter writes and reads it; the runtime only moves and
  releases it through a drop function the emitter passes), `reply` the sender of a fresh one-slot
  runtime channel. Channel ids are taken in the interpreter's order (`request`: the reply channel
  when the request is queued).
- *`agl_rt_http_request(scope, host, port, req_box, drop) -> code`*, after the emitted URL and header
  checks: looks the (lowercased host, port) up — a served listener queues the item and waits on the
  reply; a raw listener there is `REFUSED`; no listener there but one at the host on another port is
  `REFUSED`; else `UNREACHABLE`. The wait is a new `NetWait::Http` ("for an HTTP response"), in the
  capability's scope (`net.scope`), switching each time it waits (NS-8); in the interpreter's
  order (`request` in net.rs): a reply already there → `OK` with the response box, a sender gone →
  `RESET`, else wait; after each wake, cancelled → `CANCELLED` before the reply is looked at again.

**Emitter (`crates/agl-llvm/src/emit/net.rs`, extended):** one dispatch arm for `("http", "serve" |
"send" | "get" | "text")`.
- `http.get(net, url)` builds `Request(Get, url, [], empty)` (NH-6) and goes through `send`.
- `http.send(net, req)`, in NH-2's order: `agl_rt_io_point(net)` → `Cancelled`; URL → `BadUrl(url)`;
  request headers → `Protocol("a request header is not valid HTTP/1.1")`; then
  `agl_rt_http_request`; codes become `Connect(Refused | Unreachable | Reset)` or `Cancelled`; on `OK`
  the response's headers → `Protocol("a response header is not valid HTTP/1.1")`; a `Head` request's
  response gets an empty body (NH-6). Return-trace sites `get` and `send` (new `Site` kinds, after
  `accept`).
- `http.text(status, body)`: `Response(status, [("content-type", "text/plain; charset=utf-8")],
  body.to_bytes())` (NH-5). The status is a refinement the checker proves (as `net.Port`, BK-68), so
  no runtime check.
- `http.serve(io; host, port, handler)`: `agl_rt_io_point(io)` → `Cancelled`; a host that is not a
  name → `Connect(Failed("not a host name: <host>"))`; address in use → `Connect(Failed("address in
  use: <host>:<port>"))` (host as written, NS-1); then BK-68's serve loop unchanged except the item and
  the task thunk: the connection task calls `handler(task io, request)` and sends the boxed response on
  `reply`. A trap is caught, logged with the same line (NS-5), and `reply` is dropped unsent, so the
  client gets `Connect(Reset)`. Return-trace site `serve` for its `Err(Connect …)`; its `Err(Cancelled)`
  never reaches `main` (NS-7). A response status out of range cannot reach `serve`: `Response.status`
  is a proved refinement.
- The handler's `Io` is the handler task's scope under serve's group (NS-11): a client's deadline does
  not reach it. Cancelled, serve waits for running handlers (their responses reach their clients),
  then releases the listener, resetting queued requests (NS-7).

## Errors and recovery
No new diagnostic. Build refusals: "`http.<name>` under the real `Io` is not compiled yet";
`http.json` stays "`http.json` is not compiled yet".

## Spec gaps
None open: DOC-SPEC 13 and NH/NS rows fix the behaviour. BK-69 records the compiled form (boxed
request/response through runtime channels, `NetWait::Http`, emitter-built errors, URL/header checks
ported to the runtime, real `Io` refused at emit time) and amends SIM-5 and BK-31 for `http`.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0063-sim-http-serve` | accepts: `get`, `send` Post with headers and body, `Head` drops the body, handler trap → `Reset` and logged, next served; another port `Refused`, raw listener `Refused`, `Unreachable`, `BadUrl` | NH-1, NH-5, NH-6, NS-2, NS-5, NS-6 |
| `run/0064-sim-http-serve-edges` | accepts: client deadline does not reach the handler; cancel finishes the in-flight request, resets the queued one; raw/served address clash `Failed` both ways; bad host `Failed`; raw `connect` to served `Refused`; https at 443 | NS-1, NS-2, NS-6, NS-7, NS-11 |
| `run/0065-sim-http-protocol` | accepts: NH-2 order (`BadUrl` before a bad header); request header not a token / CR / LF → `Protocol` before lookup; response header invalid → `Protocol`; header-free response passes | NH-2, NH-9 |
| `run/1026-sim-http-error` | rejects: `Connect(Unreachable)` through `?` to `main`, exit 1, trace `get`, `?` | return trace |
| `run/1027-sim-http-deadlock` | rejects: deadlock, `main` "for an HTTP response", 101 | NS-8 |
| `run/0066-sim-http-cancel` | accepts: a deadline during the handler's work gives the client `Cancelled` (cancel checked before the reply); a cancelled scope's `get` and `serve` give `Cancelled`; raw `listen` at a served address `Failed`; an unshielded handler sees serve's cancel and its `503` reaches the client | NH-2, NS-1, NS-7 |
| `run/1028-sim-http-send-error` | rejects: `BadUrl` through `?` to `main`, trace `send`, `?` | NH-1, return trace |
| `run/1029-sim-http-serve-error` | rejects: `Connect(Failed)` from `serve` through `?`, trace `serve`, `?` | NS-1, return trace |
| `run/0067-sim-http-urls` | accepts: URLs and headers both builds must parse alike — upper-case scheme, default and explicit ports, port 0, IPv6 with and without a port, `BadUrl` for an empty port, `:99999`, user info, non-ASCII host, space, broken brackets; header names with a colon, empty, non-ASCII, lone CR, LF | NH-1, NH-3, NH-9, NS-6 |
| `run/0068-sim-http-serve-queue` | accepts: serve cancelled with requests queued (in flight answered, queued `Reset`), a handler that serves, a closure handler, `Unreachable` after serve returns | NS-7 |
| `agl-run/1013-http-serve-not-built` | rejects: real `Io` `http.serve` refused by `agl build`, `build-stderr` | AR-6, BK-4 |
| `agl-run/1151-http-get-real-io-not-built`, `1152-http-send-real-io-not-built` | reject: real `Io` `get`/`send` refused with the new wording, `build-stderr` | AR-6, BK-4 |
| `agl-run/0180-build-http-text` | accepts: `http.text` under the real `Io` in both builds | NH-5, BK-4 |
| `agl-run/0181-build-http-json-not-built` | rejects (build only): `http.json` stays refused, `build-stderr` | BK-4 |

## Seen, not filed

- Filed #800: `agl check <file>` on a single file does no type checking (`let x: Int = "s"` passes).

## Review

- spec-reviewer (design, 3452924a): fix-then-ship — 7 MAJOR (cases and the wake order) fixed in the next commit, 1 MINOR (`http.json` pin) fixed
- spec-reviewer (review, 0804591c): fix-then-ship — 1 MAJOR (BK-69 row) fixed; 1 MINOR (URL/header parity cases) fixed with run/0067, 0068 from its probes; out-of-slice unsound accept filed #800
- rust-reviewer (review, 0804591c): ship — 3 MINOR (one box-value accessor instead of BOX_HEAD in two crates, one URL target parser, `unhold` through `drop_queued` with a wrapped-ring test) fixed in the fix pass
