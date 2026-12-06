# 047: `std.http` and `testing.host` in `agl test`

**Implements:** DOC-SPEC (rev 440) 8 ("Narrowing", "Scope", "Simulation and the real world"),
9 (trap boundaries), 12 (simulation), 13 ("Files and network": `std.net`, `std.http`; "Other
capabilities and test controls": `testing.host`; convention 1). Builds on 037 (the simulated
world, SM-8's scripted programs), 038 (`http.json`) and 045 (scopes and tasks). **Issues:**
#159 (STD-1d3), the last part of #156. **Status:** built

## Scope

The slice is too large for one reviewable PR, so it splits in two. This note covers part 1.

| Part 1: this PR | Part 2: STD-1d5 (#216) | Deferred |
| --- | --- | --- |
| `testing.host`; `http.get`, `http.send`, `http.text` (`http.json` landed in #169) | `Net.listen`, `Listener.accept` and a loopback `Net.connect` that succeeds | `http.fetch`, `upload`, `serve_streams`, `Responder.start`: provisional in DOC-SPEC 13 and 16 (#217) |
| `Net.only`, and narrowing for every `Net` call | `Conn.split`, `Conn.reader` over an in-memory duplex pipe, on #206's streams | `testing.stand_in` (#160) |
| `Net.connect`'s outcomes: `Denied`, `Unreachable`, `Refused`, `Cancelled` | `net.serve`, `http.serve` on #212's groups, as isolation boundaries | |
| | The ST-1 release walk (#204): an abandoned connection is seen by its peer | |

Why the cut falls here: a `Conn` can exist only when something accepts it. In the simulation that
something is a `listen` in the same world (DOC-SPEC 13 has no other way to script a raw peer). A
loopback pipe needs a new scheduler wait (accept, and a read on an empty pipe), and the peer of a
connection that is abandoned must see the end. That is the moment #204 says the release walk
becomes due. Part 2 is that whole package. In part 1 `Net.connect` runs but never succeeds, so
`Conn.*` cannot be reached and stays not built with `listen`, `accept` and the two `serve`s.

## Design

**Capability.** `Cap` gains `hosts: Option<Arc<[String]>>`: `None` for every host, else the
allowed names, ASCII-lowercased (NH-4). `net.only(hosts)` gives a `Net` with the same scope whose
list is the given one, intersected with the existing one when there is one, so a narrowed `Net`
never widens (DOC-SPEC 8: "An operation outside the limit returns a `Denied` error").

**World.** `hosts: BTreeMap<String, Value>`: the lowercased name and its handler.
`testing.host(io, name; handler)` checks the name (NH-3) and inserts, replacing an earlier
handler of the same name (as `testing.program`, SM-8).

**One request path.** `http.send(net, request)`; `http.get(net, url)` builds
`Request(method: Get, url: url, headers: [], body: <empty>)` and sends it (NH-6). The checks run
in this order (NH-2), each giving the first failure:

1. the blocking check, `io_point(net.scope)`: `Err(Cancelled)`. This is the call's one switch
   point (TK-3);
2. parse `request.url` (NH-1): `Err(BadUrl(url))`, the URL as written; then the request's headers
   (NH-9): `Err(Protocol(reason))`;
3. narrowing: a host outside `net.hosts` is `Err(Connect(Denied(host)))`, the host as written;
4. lookup: a host no `testing.host` scripted is `Err(Connect(Unreachable))` (DOC-SPEC 13);
5. the handler runs: a child scope of `net.scope` is pushed, and the handler is called with
   `Io` of that scope and the request unchanged, on the calling task (NH-7);
6. after it returns, the blocking check again, with no switch: a scope cancelled or past its
   deadline while the handler ran gives `Err(Cancelled)`, and the response is dropped;
7. the response: a status outside `100..=599` ends the test as not built (#106), and a bad header
   is `Err(Protocol(reason))` (NH-9);
8. otherwise `Ok(response)`, with no header added. A response to `Head` loses its body (NH-6).

`Net.connect(host:, port:)` runs step 1, then a host that fails NH-1's host rule is
`Err(Failed("not a host name: <host>"))`, then steps 3 and 4, with a scripted host giving
`Err(Refused)` (NH-8). `only`, `testing.host` and `http.text` are not switch points. A port outside `0..=65535` ends the test as not built, as every unchecked
refinement argument does (#106).

**`http.text(status, body)`** (a status outside `100..=599` is not built, #106) is `Response(status, [("content-type", "text/plain; charset=utf-8")],
body.to_bytes())` (NH-5).

**Natives.** A new `natives/net.rs` holds `Net.connect`, `Net.only`, `http.send`, `http.get`,
`http.text`, `testing.host` and the URL parser (a pure function with unit tests). `NOT_BUILT`
drops those six; `std_natives` keeps the table and the list in step.

## Errors and recovery

No diagnostics. No native panics. Every network fault is a value. A trap in a handler is a trap
in the test (NH-7), and `testing.host` with a name that is not a host fails the test with a
message, as `testing.file` does for a bad path. A handler that calls its own host recurses until
the call limit traps `StackOverflow` (design 035).

Part 1 produces `BadUrl`, `Protocol` (NH-9 only), `Connect(Denied)`, `Connect(Unreachable)`,
`net.Refused` and `net.Failed` (a bad `connect` host). `net.Reset` and other `Failed` reasons need a
peer that can fail mid-stream, so they arrive with STD-1d5's connections.

## Spec gaps (decisions NH-1 to NH-9)

1. **NH-1 URLs.** `scheme://authority[path][?query][#fragment]`.
   - The scheme is `http` or `https`, matched case-insensitively (RFC 3986).
   - The authority runs to the first `/`, `?` or `#`. It is `host` or `host:port`. A `@`
     (user info) is `BadUrl`.
   - The host is one or more of ASCII letters, digits, `-` and `.`, or a bracketed IPv6 literal
     of hex digits, `:` and `.`.
   - The port is 1 to 5 digits with a value in `0..=65535`; `:` with no digits is `BadUrl`.
   - A space or control character anywhere is `BadUrl`. The path, query and fragment are not
     otherwise checked.
2. **NH-2 Order.** Cancelled, then `BadUrl`, then `Denied`, then `Unreachable`. The blocking check
   comes first, as for every blocking call (SM-8, DOC-SPEC 8 "Scope"). `Denied` comes before the
   lookup, so a narrowed `Net` never reveals whether a host is scripted.
3. **NH-3 Host names.** Hosts compare ASCII case-insensitively, as DNS names do, with no other
   normalisation: `api.test.` is another name. `testing.host` takes a name only, so the port is not
   part of the lookup: `http://api.test:8443/` reaches `api.test`'s handler. An IPv6 literal is
   written in brackets everywhere (`"[::1]"` in a URL, `testing.host`, `only` and `connect`). A
   `testing.host` name that does not pass NH-1's host rule (`"api.test:80"`, `""`) fails the test;
   a `connect` host that does not is `Failed("not a host name: <host>")`. NH-1's rule admits `.` and
   `-` as names; a non-ASCII host is `BadUrl`, and a non-ASCII path passes.
4. **NH-4 `only`.** The list is lowercased and not otherwise checked: an entry that is not a host
   name (`"api.test:80"`) matches nothing. A nested `only` keeps the hosts both lists allow, so it
   never widens. `Denied` names the host as the URL or the `connect` call wrote it.
5. **NH-5 Headers.** `text` sets `content-type: text/plain; charset=utf-8`. `json` sets
   `content-type: application/json` (DOC-SPEC 13, JS-11). Names are lower case. A status outside
   `http.Status`, in `text` or in a handler's response, ends the test as not built (#106).
6. **NH-6 The request and the response.** `get` sends `Get`, the URL exactly as written, no
   headers and an empty body. The handler gets the request as sent, the absolute URL included,
   and the client gets the handler's response with no `Host` or `content-length` header added. A
   response to `Head` loses its body (RFC 9110, 9.3.2). STD-1d5 gives `http.serve` handlers the
   same `Request` shape, or records the difference (#216).
7. **NH-7 The handler's `Io` and traps.** The handler's `Io` is a new child scope of the scope of
   the `Net` the request went through, so the client's deadline and cancellation reach the
   handler. It is not the scope `testing.host` ran in, which may have ended. The handler runs on
   the calling task, as SM-8's program handler does. DOC-SPEC 9 lists `http.serve` and `net.serve`
   as isolation boundaries, not `testing.host`, so a trap in a handler propagates and ends the test
   (or reaches an enclosing `isolate`), as a trap in a `testing.program` handler does. Ruling #218,
   with the alternative: isolate it and give the client `Err(Connect(Reset))`, logging the trap as
   `serve` does. DOC-SPEC 13's convention 1 groups `testing.host` with the two serves; the ruling
   says whether they agree.
8. **NH-8 `connect` to a scripted host.** `testing.host` scripts an HTTP handler, not a socket, so
   `Net.connect` to that host is `Err(Refused)`: the host exists and nothing accepts a raw
   connection there. An unscripted host is `Unreachable`. Part 2 adds listeners, which `connect`
   reaches first. Ruling #219, with the alternative: a raw byte stream that speaks HTTP/1.1 to the
   handler.
9. **NH-9 Headers on the wire.** A header whose name is not a token (RFC 9110, 5.6.2), or whose
   value holds CR or LF, cannot be written in HTTP/1.1 (and could split the message). On the
   request it is `Err(Protocol("a request header is not valid HTTP/1.1"))`, after the URL and
   before the narrowing; on the response, `Err(Protocol("a response header …"))`, after the
   handler.

## Not-built pins that move

Three cases used `net.connect` as their not-built node. It now runs, so each moves to `http.fetch`,
which stays not built past part 2:

| Case | Test | Pins |
| --- | --- | --- |
| `test/1008-sim-failures` | `not_built_inside_isolate_is_not_caught` | SM-11 |
| `test/1019-task-failures` | `a_stop_in_a_task_ends_the_test`, `a_stop_in_the_body_kills_the_tasks` | TK-8 |

`test/1003-not-built-yet`'s `a_listener` uses `listen` and `net.serve`, which stay not built here.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0033-sim-http` | accepts | `testing.host` and `get` (NH-6, the log line from the handler's `Io`); `send` with a port (NH-3); `json` and `text` (NH-5); a later `host` of the same name replaces; host case (NH-3); `only` and nested `only` (NH-4); every NH-1 `BadUrl` shape and the accepted shapes (`HTTPS://`, IPv6, `:0`, query and fragment); order (NH-2: a cancelled scope with a bad URL, a denied scripted host); a `within` that ends during the handler's sleep is `Cancelled` (NH-2 step 6, NH-7); a handler calling another host; `connect` giving `Unreachable`, `Refused`, `Denied` (NH-8); a trap in a handler caught by an enclosing `isolate` (NH-7) |
| `test/0033-sim-http` (after review) | accepts | `a_head_response_has_no_body` (NH-6); `a_split_header_is_a_protocol_error` (NH-9); `only_never_widens` (NH-4); `host_name_edges`, `odd_names_pass_the_host_rule` (NH-1, NH-3); `more_checks_run_in_order` (NH-2); `a_header_name_must_be_a_token` (NH-9); one case per call for TK-3 |
| `test/1021-http-failures` | rejects | a wrong status and a wrong body (the failure text of a `Response`); `?` of `BadUrl`, `Connect(Unreachable)` and `Connect(Denied)` from a test; a trap in a handler ends the test (NH-7); `testing.host` with a bad name (NH-3); an out-of-range port to `connect` and status to `text` or from a handler (#106); a handler calling its own host traps `StackOverflow` (the package caps calls at 2,000 so the case stays fast); `?` of `Protocol` and of `connect`'s `Refused`, `Failed`, `Unreachable` and `Denied` |
| `test/1008`, `test/1019` (changed) | rejects | the moves above, same expected output but the location and node name |
| `crates/agl/tests/std_natives.rs` | unit | the natives and `NOT_BUILT` agree |
| `natives/net.rs` unit tests | unit | NH-1's parser |

## Review

- spec-reviewer (design, note draft): fix-then-ship. 5 MAJOR fixed before code review: switch
  points stated (TK-3 amended, `net_switch_points`); `Head` pinned and made to drop the body;
  NH-9 added and `Protocol`'s reach stated, status ranges sent to #106; `only` entries, `connect`
  hosts and IPv6 settled (NH-3, NH-4); rulings #218 and #219, slice #216 and deferred #217 opened.
  MINORs 6 to 9 fixed (NH-6 for part 2, NH-1 edges, the recursion case, `only_never_widens`).
- spec-reviewer (review, 6e3da8c): fix-then-ship. 2 MAJOR fixed in the fix pass: TK-3 pinned by
  full log order per call (`get`, `send`, `connect`, and the calls that are not switch points);
  rejecting cases for `Protocol`, `Refused`, `Failed`, and `connect`'s bare `Unreachable` and
  `Denied`. MINORs fixed: NH-2 order pins, NH-9 widened to the token rule, NH-3's odd names
  recorded and pinned.
- rust-reviewer (review, 6e3da8c): ship. MINORs fixed: the recursion case capped through
  `[bootstrap.limits]` (the nested-scope walk is quadratic in depth; only a pathological program
  reaches it), `unchecked` moved to `natives/mod.rs`, a shared `allows`, dead code removed, more
  parser unit cases. Left as is: field lookup by name per request (cheap; revisit with #216).
