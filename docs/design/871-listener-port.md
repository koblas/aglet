# 871: `Listener.port`

**Implements:** DOC-SPEC 13 `std.net` (rev 858: `fn port(self) -> Port` on `Listener`), ruling
#871. **Pitfalls:** none specific. **Status:** built

## Scope
`Listener.port()` in the checker's std, the interpreter (simulated and host listeners), the
compiled runtime (simulated and real listeners) and the emitter. The real-`Io` cases that search
for a free port (AR-46) move to `listen(port: 0)` plus `port()`. Nothing else in `std.net`
changes. No docs page covers `std.net`, so no docs change.

## Design
- `crates/agl-check/std/net.agli`: `fn port(self) -> Port` under `impl Listener`. It borrows; no
  capability, as the other `Listener`/`Conn` methods (DOC-SPEC 8).
- Interpreter, `natives/net.rs`: `Entry(&["Listener"], "port", …)` borrows the listener by
  index as `accept` does. `Listener::Sim` returns `key.1`. `host_net::Listener` gains
  `port: u16`, filled in `bind` from `socket.local_addr()`.
- Simulated runtime, `agl-rt/src/sim/net.rs`: `Listener` gains `port: i64`, set where `listen`
  makes it. Real runtime, `agl-rt/src/net.rs`: `Listener` gains `port: i64`, read once with
  `getsockname` after `listen(2)`, reusing the existing sockaddr handling (v4 and v6, macOS and
  Linux layouts). Each exports `agl_rt_{net,real_net}_listener_port(l) -> i64`.
- Emitter, `emit/net.rs`: `("Listener", "port", [l])` calls `net_sym("listener_port")` and
  yields `Int`. It is not a suspending call (`emit/task.rs` list untouched).
- `port` never suspends, never checks cancellation and never appears in `trace.json`, in both
  the interpreter and the build (AR-72).

## Errors and recovery
No new diagnostic. `port()` cannot fail: the port is captured when `listen` succeeds. A
`getsockname` failure after a real bind closes the socket and `listen` returns
`Failed(<reason>)`, like any other bind failure. Misuse (arity, type, a listener already taken)
gets the checker's existing diagnostics.

## Spec gaps
- **AR-70.** A simulated `listen(port: 0)` reports 0, the port asked for (the ruling's words).
  There is no simulated ephemeral port; NS-1's shared address space still holds, so a second
  simulated listen on port 0 at the same host is `address in use`. This replaces NS-1's clause
  "a `Listener` cannot report a port". A client reaches such a listener on port 0. Pinned by
  `run/0042-sim-net-loopback`. The reviewer asked whether a seeded simulated allocator fits the
  spec comment ("the host's pick") better; the ruling's own words ("a simulated listener
  reports the port asked for") settle it, and the PR body flags it for the user.
- **AR-71.** The real port is captured at `listen`; `port()` returns it without a host call. Real-
  `Io` cases listen on port 0 and read `port()` instead of AR-46's search (superseded). The
  `http.serve` cases, which take a host and port rather than a `Listener`, all switch: listen on
  0, read the port, release the listener, serve on it; the release before `serve` binds is the
  window AR-59 already had. Pinned by `agl-run/0350-real-net-listener-port`,
  `agl-run/0319-real-net-echo`.
- **AR-72.** `port` is not a switch point (extends NS-8): no blocking check, so a cancelled
  task still gets its port. Pinned by `run/0042-sim-net-loopback` (two tasks ready) and
  `run/0061-sim-net-cancelled-calls`.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0083-net-http-streams` (extended) | accepts | `l.port()` typechecks as `net.Port` |
| `check/1647-listener-port-after-take` | rejects | `port` borrows: calling it after `net.serve` took the listener is the existing use-after-take error |
| `check/1648-listener-port-arity` | rejects | `port` takes no arguments |
| `check/1649-listener-port-not-narrower` | rejects | the result is all of `net.Port`, 0 included |
| `run/0042-sim-net-loopback` (extended) | accepts | simulated `port()` is the port asked for, 0 for 0, and a client reaches it on 0 (AR-70); interpreter and build |
| `run/0061-sim-net-cancelled-calls` (extended) | accepts | `port()` in a cancelled task answers (AR-72) |
| `agl-run/0350-real-net-listener-port` | accepts | real `listen` on 0 reports a nonzero port that `connect` reaches; re-listen on that port reports it |
| `agl-run/1274-real-net-address-in-use` (rewritten) | rejects | a listen on the port a live listener reports is `address in use` |
| every `agl-run` case with the AR-46 search: `0319`–`0325`, `0330`–`0335`, `1273`, `1275`–`1278`, `1282`, `1284`, `1285`, `1287`, `1288` (rewritten) | as before | port 0 plus `port()` instead of the search; blessed stdout unchanged (a return trace's line numbers may move) |

## Seen, not filed
- Reserved `test/1068`–`1072` unused: NS-1's pins live in `test/0034` and `test/1022`, and the
  `run/` cases above cover both builds.

## Review
- spec-reviewer (design): fix-then-ship — 4 MAJOR, 3 MINOR addressed in the note and cases before build; AR-70 kept on the ruling's wording
- spec-reviewer (review, feb8a046): fix-then-ship — 1 MAJOR (AR-72 switch point unpinned) fixed in this commit; 1 MINOR (mark NS-1, NS-8, AR-46, AR-59 superseded inline) not done: decisions.md is add-only here, AR-70..72 name what they supersede
- rust-reviewer (review, feb8a046): ship — MINOR flaky re-bind in the rt unit test fixed in d047ff9b; 2 MINOR (unreachable error branches, sim port held twice) left, no cost worth paying
