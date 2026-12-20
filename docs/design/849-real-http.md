# 849: HTTP/1.1 over real sockets under the real `Io`

**Implements:** DOC-SPEC 13 (`std.http`), capability table (`std.http` "1 simulated, 2 real").
**Status:** built

## Scope
`http.send`, `http.get` and `http.serve` speak HTTP/1.1 over #848's real sockets under the real
`Io`, in `agl run` and `agl build`, with the same output. `text` and `json` are pure and unchanged.
`https` is refused (ruling #879, default below). Not here: the provisional streaming calls `fetch`,
`upload`, `serve_streams`, `Responder.start` (no form exists in any mode, simulated included; they
wait on the streaming design, #217; #849's Not-in-scope says so); TLS (#879); connection reuse; `Listener.port` (#871).

## Design
**One codec, two users.** `crates/agl-rt/src/http1.rs`: pure, `no_std` + `alloc`, no I/O, no
platform code, unit-tested on the host. `agl-interp` compiles the same file with
`#[path = "../../agl-rt/src/http1.rs"] mod http1;` (agl-rt is built by a lone `rustc` in
`agl-llvm/build.rs` and cannot be a Cargo dependency). Every `Protocol` reason is a `const` there, so
both backends give the same words. API:
- `write_request(method, url, headers, body) -> Vec<u8>`; `write_response(status, headers, body, head) -> Vec<u8>`.
- `Head` parser: `feed(&mut self, bytes) -> Step` over a growing buffer: `More`, `Done { head, used }`
  or `Bad(reason)`; then a `Body` decoder from the head (`Length(n)`, `Chunked(state)`, `ToEnd`,
  `None`) fed the same way, giving body bytes, `More`, `End` or `Bad(reason)`.
- `parse_url(url) -> Target { host, port, authority, path_query, https }`, on top of NH-1's check
  (which stays where it is in each backend).

**Client (`send`, `get`).** NH-2's order, then: blocking check (switch point); URL (`BadUrl`) and
headers (NH-9); `https` → `Protocol`; narrowing (`Connect(Denied)`); #848's real connect (its error
→ `Connect(cause)`); write the request; read and parse the response to its end; release the
connection. Each read and write is #848's: parks on the socket in the caller's scope, so a deadline or
cancellation gives `Err(Cancelled)` and aborts the connection. A read or write failure after connect
is `Connect(Reset)` (AR-42 maps every established-socket failure to `Reset`). A `Head` request reads
no body (NH-6).

**Server (`serve`).** Blocking check; host rule; #848's real listen (error → `Connect(cause)`, as the
simulated `serve`); then #848's `net.serve` accept loop, which already runs each connection in its own
task behind an isolation boundary and returns only when cancelled (NS-7). Each connection task: read
and parse one request; a bad one is answered `400` (`501` for a method outside `http.Method`) and
closed, no handler call (statuses in AR-56); else build `http.Request` (URL below), call the
handler with that task's `Io` (NS-11), check its status (the simulated `served`'s existing check) and
headers, write the response, `finish`, close. A handler trap: the existing log line on stderr (AR-4)
and the connection aborted, so the client gets `Connect(Reset)`, as the simulated `serve` gives
(NS-5). A response whose header HTTP/1.1 cannot write (NH-9) is treated the same way (AR-60): no
made-up response is ever sent.

**Closing gracefully.** Every side that closes after writing (the server after any response, the
client never needs to) first `finish`es its write side, then reads and drops what the peer still
sends, up to its end, at most 64 KiB and 1 s, then closes. Closing with unread bytes would make the
host send a reset that can overtake the response (Linux). Raw test servers in cases do the same:
read to the blank line (and body), write, `finish`, read to the end.

**interp** (`natives/net.rs`, a new `natives/http_real.rs` if `net.rs` passes ~1400 lines):
`http_send` and the `http.serve` entry branch on `i.world.real` to the host path; the host path
reuses `host_connect`, `host_listen`, `host_fill`, `host_drain` and `serve`. `eval.rs`
`not_built_real` drops its `("http", _)` arm.
**agl-rt** (`net.rs` or a new `real_http.rs`): `agl_rt_real_http_send(scope, method, url, headers,
esize, body, out_status, out_headers, out_body, why, site) -> code` (blocking in place like the other
`agl_rt_real_net_*` calls) and `agl_rt_real_http_serve_conn(conn, handler-call shim …)`, or a
read-request / write-response pair the emitter drives around the handler call; the builder picks
whichever keeps the emitter smallest and says which. **Emitter** (`emit/http.rs`): drop the real-`Io`
gate at line 28; `serve`, `get`, `send` pick `agl_rt_real_http_*` when `opts.simulate` is `None`,
building `Response` and `Request` values as `http_text` does.

## Errors and recovery
No compile-time diagnostic changes. At run time every peer input reaches the program as an
`http.Error`, never a trap or a panic: the codec returns `Bad(reason)` for every malformed byte, a
size limit, or an early end. Unit tests feed it every prefix of good messages and a table of bad ones.

## Spec gaps (rows AR-51 … AR-62)
- AR-51 `https` (ruling #879, default, reversible): after the URL and header checks and before the
  narrowing, an `https` URL is `Err(Protocol("https is not supported"))`. `BadUrl` keeps NH-1's
  meaning: an `https` URL is valid.
- AR-52 Client wire form: `<METHOD> <target> HTTP/1.1`, where the target is the URL's path and
  query (a `/` put first when the path is empty, `http://h:1?x=1` → `/?x=1`), the fragment dropped,
  and every byte that is not printable ASCII written as `%XX` (upper-case hex, the
  UTF-8 bytes); then `host:
  <authority as written>` unless the program gave a `host` header, the program's headers in order with
  names as written, `content-length: <n>` when the body is non-empty or the method is `Post`, `Put`
  or `Patch`, and `connection: close`. A program's `content-length`, `transfer-encoding` or
  `connection` header (any case) is not written: framing is the runtime's. The fragment is not sent.
- AR-53 One request per connection, both ways (`connection: close`); no keep-alive, no pipelining.
  The server answers one request, then closes.
- AR-54 Reading a message: start line and headers at most 64 KiB and 100 headers; names compared
  ASCII case-insensitively, given to the program as received, values with surrounding spaces and tabs
  trimmed, except that the framing headers (`content-length`, `transfer-encoding`, `connection`, and
  on the server `host`) are not given: the mirror of AR-52, so a program sees the headers the peer
  program wrote (NH-6), not the runtime's; `HTTP/1.0` and `HTTP/1.1` accepted. Body: none for a `Head` request's response or status
  1xx, 204, 304; `transfer-encoding` whose last coding is `chunked` → chunked (extensions ignored,
  trailers discarded); any other `transfer-encoding` → `Protocol`; else `content-length` (all copies
  equal, digits only); else, for a response, to the end of the connection, and for a request, empty.
  A `content-length` above 16 MiB, or a body read to the end past 16 MiB, is too large (an
  overflowing number included); a chunk size of more than 16 hex digits is not valid chunked encoding.
  Interim 1xx responses are skipped.
- AR-55 `Protocol` reasons, fixed words: `https is not supported`, `the response is not HTTP/1.1`
  (status line), `a response header is not valid HTTP/1.1` (NH-9's words, reused for a bad received
  header), `the response head is too large`, `the response body is too large`, `the response body is
  not valid chunked encoding`, `the response ended early`, `the response status is out of range`
  (outside `http.Status`), `the response uses a transfer coding other than chunked`, `the response
  content-length is not valid` (not digits, or copies that differ). A request header NH-9 rejects
  keeps NH-9's own words.
- AR-56 Server-side URL: the handler's `Request.url` is `http://<host header><target>` for an
  origin-form target, the target itself for an absolute-form one; an HTTP/1.0 request with no `host`
  uses `<serve's host>:<port>`; an HTTP/1.1 one is `400`. This departs from NH-6's "the request as
  sent": an upper-case scheme reads back `http`, an empty path `/`, the fragment is gone, and AR-52's
  escapes stay escaped. Statuses for a request the server will not hand on: a request line or header
  line that does not parse, a bad `content-length` or chunked body → `400`; a head over 64 KiB or over
  100 headers → `431`; a `content-length` over 16 MiB → `413` (sent before the body is read); a
  method other than the seven of `http.Method`, written in upper case → `501` (`get` included); a
  `transfer-encoding` other than chunked → `501`. Server response: `HTTP/1.1 <status> <standard reason, or empty>`, the handler's headers in
  order (framing headers dropped as AR-52), `content-length`, `connection: close`; a `Head` request
  gets the headers and no body.
- AR-57 Deadlines: AR-44 holds for each read and write inside `send`/`get`; a cut-short exchange
  aborts its connection, so the server's next read or write is `Reset`.
- AR-59 Real-`Io` HTTP cases find a port as AR-46 does, then release that listener and start
  `serve` on the port in a task; the client retries `Connect(Refused)` up to 100 times, 10 ms apart,
  since `serve` binds inside its task. Cases print error variants, never ports or host wording.
- AR-60 A handler's response with a header NH-9 rejects: the serve logs `{"level":"error","message":
  "the handler's response is not valid HTTP/1.1"}` on stderr and aborts the connection; the client
  gets `Connect(Reset)`. Departure from the simulated `Protocol` (NH-9): the client cannot be told
  more over the wire, and NS-5 forbids a made-up response.
- AR-61 Departure from NS-6: over real sockets `get` to a raw listener speaks HTTP to it; the
  simulated network's `Refused` for a raw listener cannot be told apart on the wire.
- AR-62 `fetch`, `upload`, `serve_streams` and `Responder.start` under the real `Io` keep the checker's
  "not built yet … (step 5)" stop in `agl run` and BK-4's refusal in `agl build` (#217).
- AR-58 Supersedes AR-6 and AR-48 for `http.send`, `get` and `serve`, and BK-69's sentence that the
  build refuses them under the real `Io`. Cases `1013`, `1151`, `1152` are replaced (as 848 replaced
  1009, 1150, 1215) and leave `build-skip`.

## Conformance plan (agl-run; each runs under `agl run` and `agl build`)
Cases start a server in the same program on a loopback port found as AR-46 says (0320's shape).

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `0330-real-http-round-trip` | accepts | replaces 1013, 1151, 1152: `serve`; `get`; `send` `Post` with a header and body; the handler prints method, URL, its headers (no framing ones) and body; the client prints status and headers; `Head` has no body; `text` and `json` responses (AR-52, AR-53, AR-54, AR-56) |
| `0331-real-http-bodies` | accepts | raw `net.serve` answers: content-length, equal duplicate content-length, chunked (extension, trailer), read to end, HTTP/1.0, a 1xx before the answer, 204 and 304 with no body; a raw client posts a chunked body to `http.serve` (AR-54) |
| `0332-real-http-serve-trap` | accepts | a handler traps: log line on stderr, client `Connect(Reset)`, next request served |
| `0333-real-http-bad-request` | accepts | a raw client sends: garbage, `TRACE`, `get`, no `host` on 1.1, a bad header line, a 65 KiB head, 101 headers, `content-length: 20000000`, `transfer-encoding: gzip`; reads 400, 501, 501, 400, 400, 431, 431, 413, 501; HTTP/1.0 with no `host` is served (AR-56) |
| `0334-real-http-targets` | accepts | URLs `http://h:p?x=1`, `HTTP://h:p/a#f`, `http://h:p/é b`: the handler prints the URL it sees (AR-52, AR-56) |
| `0335-real-http-serve-cancel` | accepts | `serve` cancelled returns `Err(Cancelled)`, and the port listens again (NS-7) |
| `1281-http-https-real-io-refused` | rejects | `get("https://127.0.0.1/")` → `Protocol("https is not supported")`; under `only(["a"])`, `https://b/` is `Protocol`, not `Denied`; returned, status 1 (AR-51) |
| `1282-real-http-malformed-response` | rejects | raw servers send a non-HTTP line, a bad header, a short body, a bad chunk size, a 17-hex-digit chunk size, status 99, `transfer-encoding: gzip`, differing and non-digit content-lengths: each `Protocol` reason printed; the last returned, status 1 (AR-55) |
| `1283-real-http-connect-errors` | rejects | port 1 → `Connect(Refused)`; `only` → `Connect(Denied)`; bad URL → `BadUrl`; returned, status 1 |
| `1284-real-http-deadline` | rejects | `within(50 ms)` over `get` to a server that never answers → `TimedOut` (AR-57) |
| `1285-real-http-serve-address-in-use` | rejects | `serve` on a bound port → `Connect(Failed(_))`, variant printed only |
| `1286-real-http-request-header-invalid` | rejects | a request header `("a b","x")` → `Protocol("a request header is not valid HTTP/1.1")`, before connecting (NH-9) |
| `1287-real-http-too-large` | rejects | raw servers send a 65 KiB head and `content-length: 99999999999999999999`: head too large, body too large (AR-54, AR-55) |
| `1288-real-http-bad-response-header` | rejects | a handler returns header `("a b","x")`: stderr log line, client `Connect(Reset)` (AR-60) |
| `1289-http-fetch-real-io-not-built` | rejects | `http.fetch` under the real `Io` stops as not built, exit 2; in `build-skip` (AR-62) |

Codec unit tests (`http1.rs`, run in both crates' test builds): every prefix of good heads and
bodies gives `More`; a fed-one-byte-at-a-time message equals the whole; the AR-54 limits; each AR-55
reason.

## Departures in the build
- The codec is `no_std` without `alloc` (agl-rt has no global allocator): readers parse the caller's
  growing buffer, writers write into a `Sink` trait.
- `serve` in builds is a read/respond pair, `agl_rt_real_http_read` and `agl_rt_real_http_respond`,
  around emitted helpers that build the `Request` and take the `Response` apart; each accepted
  connection is an item carrying `host:port` for the HTTP/1.0 fallback. New runtime code `PROTOCOL`.
- The build's `serve` listens through `agl_rt_real_net_listen`, so its errors become `Connect(cause)`.
- A received header value that is not UTF-8 or holds a control byte other than tab is not valid
  (client `Protocol`, server `400`); added to AR-54.
- Fix pass: AR-54's held-bytes cap (64 KiB + 32 MiB of wire bytes), the 4096-byte chunk-size line,
  interim responses counted toward the head; the write-side control-byte check; a handler's 1xx
  is AR-60; 204/304 sent without a body; `505` for an unknown well-formed version; `not_built_real`
  deleted (unreachable: the checker's step-5 stop comes first); macOS `getpeername` EINVAL after a
  reset read as not yet connected (#848's `connected`, both backends). Recorded in AR-54, AR-56, AR-60.
- AR-62's stop is the existing "not built yet … `http.fetch` (step 5)", not AR-6's wording.
- `0331`'s raw replies `flush` before waiting for the peer's end (the case's writer buffers 8 KiB).

## Seen, not filed
- In a Linux arm64 container with clang 16, `build_suite` reports allocations live at exit for `1090`, `1102`, `1110`, `1117`, `1120`, `1171` (stream traps), and agl-rt unit test `stream::tests::a_top_up_over_one_byte_fills_is_linear_and_in_order` fails; both on `main` (d848572f) too; not seen on macOS.
- `emit/http.rs` line 6's module comment says `http.json` is refused in builds; `emit.rs` compiles it. Fixed in passing.

## Review
- spec-reviewer (design): fix-then-ship — 8 MAJOR fixed in the note (port race AR-59, framing headers hidden AR-54, bad handler header AR-60, target form AR-52, reasons AR-55, server statuses AR-56, graceful close, coverage); 3 MINOR fixed (HTTP/1.0 host, overflow, fetch pin AR-62)
- spec-reviewer (review, a34af5e0): fix-then-ship — 3 MAJOR fixed in fd802d96; round 2 (c675e524): ship
- rust-reviewer (review, edaffc88): fix-then-ship — 1 BLOCKER, 3 MAJOR fixed in fd802d96, 1 MINOR deferred (#880); round 2 (c675e524): ship
