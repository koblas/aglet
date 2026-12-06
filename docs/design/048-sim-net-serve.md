# 048: connections, listeners and the serve loops in `agl test`

**Implements:** DOC-SPEC (rev 451) 9 (isolation boundaries: `net.serve`, `http.serve`), 10
("Resources", rules 2, 3, 5), 11 (groups, scheduling, the deadlock report), 12 (simulation), 13
("Files and network": `std.net`, `std.http`). Builds on 044 (streams), 045 (tasks, channels,
TK-10), 046 and 047 (part 1, NH-1 to NH-9). **Pitfalls:** IMP-16, IMP-20, IMP-21. **Issues:**
#216 (STD-1d5), the last part of #159 and #156; #204 (the release walk). **Status:** built

## Scope

| In | Left |
| --- | --- |
| Counted resource handles and the release walk (#204) | `testing.stand_in` (#160), whose abandon action runs code: see "Release walk" |
| `Net.listen`, `Listener.accept`, a loopback `Net.connect` | `http.fetch`, `upload`, `serve_streams`, `Responder.start` (#217) |
| `Conn.split`, `Conn.reader` over in-memory pipes | HTTP over a raw connection (NS-6) |
| `net.serve`, `http.serve`, each connection or request in an isolated task | |
| #218 revisited; `test/1003`'s `a_listener` pin moved to `http.fetch` | |

One PR. It is larger than part 1, but every piece leans on the one before (handles, then pipes,
then serve), so a cut would leave part A with no way to test a peer.

## Design

**Handles (the release walk, #204).** `Value::Res(u32)` becomes `Value::Res(Arc<ResId>)`, and
`World::res` keeps, per slot, the resource and a `Weak<ResId>`. A copy of a resource value is an
`Arc` clone, and its release is the `Arc`'s drop, at the end of the scope of its last binding
(TK-10), on every path: end, `return`, `?`, a trap and a kill all unwind frames. A `take` argument
that is a place is lowered to a new `Expr::Move`, which moves the value out and leaves `()`, so the
giver's dead name holds no copy (DOC-SPEC 10 rule 1; E0502 says only a resource or a task is ever
taken). A resource that
owns another holds its handle, not its index: `Src::Reader`, `Snk::Writer` and `Pump.reader`
change from `u32` to `Arc<ResId>`. `World::sweep` takes each slot whose handle has no strong
count left and runs the abandon action of what it held, until nothing changes (a reader over a
reader frees the inner one in the next round). It runs at the top of every scheduling decision
and before every lookup a peer makes, so nothing can see a resource between its release and its
abandon action. The order of a scope's abandon actions (IMP-21, newest first) cannot be seen: no
abandon action in the simulation runs program code, and their effects are seen only by a peer
at a later switch point. A `testing.stand_in` abandon action runs code; #160 must run the sweep
at the release point itself (noted on #160). ST-1 is otherwise unchanged: a file writer still
publishes nothing. The same move covers every place the checker's linearity pass counts as given away (a
`let`, a constructor argument) and the captures a `group`, `within`, `shielded` or `spawn`
literal takes (`Lambda.takes`), so the giver's binding never keeps a handle alive (NS-9).

**Pipes.** A connection is two internal channels (`Chan`), one per direction, of capacity
`usize::MAX`: a write never waits (NS-3). A `Conn` slot holds `Conn { rx: Arc<End>, tx: Arc<End>
}`. `split` gives a reader over `Src::Net(rx)` and a writer over `Snk::Net(tx)`; `reader` closes
`tx` (the peer sees the end) and gives the reader. A drain pushes its bytes; `finish` flushes and
closes the channel. A fill takes up to `max` bytes, keeping the rest in `Src::Net`'s own buffer.
IMP-20's counts give the peer's view (NS-4): closed and drained is the end of input; no sender
left and drained is `Err(stream.Error.Net(net.Reset))`; a drain with no receiver left is the same
`Err`.

**Listeners.** `World::listeners: BTreeMap<(String, u16), u32>` maps a lower-case host and a
port to a backlog channel of `Value::Res` server connections (raw) or of pending requests
(`http.serve`). A `Listener` slot holds the backlog's receiver. Its abandon action clears the
backlog's buffer, so each queued connection is abandoned too, and the map entry goes. `listen`
runs the blocking check, NH-3's host rule (`Failed("not a host name: <host>")`), narrowing
(`Denied`), and refuses a host and port an open listener or `http.serve` holds
(`Failed("address in use: <host>:<port>")`, NS-1).

**`connect`** (NS-2): the blocking check, the host rule, narrowing, then a `testing.host` host is
`Refused` (DOC-SPEC 13, unconditional), then a listener at the host and port gives `Ok(conn)` at
once, its peer queued in the backlog; a host something else answers on (a listener at another
port, an `http.serve`) gives `Refused`; else `Unreachable`. `accept` runs the blocking check, then takes the oldest queued connection, waiting
(`Wait::Net(chan, Accept)`) while there is none. A read on an empty pipe waits on
`Wait::Net(chan, Read)`. Both wake when their channel can complete or their scope is cancelled;
`next_timer` already offers the deadline of every blocked task's scope. The deadlock report says
`waits at <loc> to accept a connection`, `to read from a connection`, `for an HTTP response`.

**`net.serve(io, take l, handler)`** opens a group in `io`'s scope and loops: `accept`, then
start a task of the group running `handler(io', conn)` behind an isolation boundary. The
boundary is inside the task (an internal callable, as `Pump` is), so a trap ends that task with
a value and never reaches the group (TK-7): it is logged (NS-5) and the connection is abandoned
when the task's frames unwind. Any other stop ends the test (SM-11). When `io`'s scope is
cancelled, serve cancels the group's tasks, waits for them, and returns `Err(Cancelled)` (NS-7).

**`http.serve(io; host, port, handler)`** registers the host and port as above (refusals are
`Err(Connect(Failed(..)))`; it takes `Io`, which cannot be narrowed, so there is no `Denied`), and
loops the same way over pending requests. A client's `send`,
after the URL, the headers and narrowing, looks up a served host and port first (the URL's port,
or 80 for `http` and 443 for `https`, NS-6), and on a hit queues `(request, reply sender)` and
waits for the reply. The handler gets the request exactly as `testing.host` handlers do (NH-6: the
absolute URL, as sent). Its response goes back on the reply channel; the client then runs part
1's steps 6 to 8 (cancellation, `Status`, headers, `Head`). A handler that traps drops the
reply's sender, so the client gets `Err(Connect(Reset))` (NS-5). The handler's `Io` is a child of
serve's scope, not the client's, so the client's deadline ends the client's wait but not the
handler (NS-11).

**#218.** `testing.host` keeps propagating traps, `http.serve` isolates them. They differ on
purpose: a `testing.host` handler is the test's own fixture, so a bug in it should fail the test
where it is, as a `testing.program` handler does; an `http.serve` handler is the program under
test, which DOC-SPEC 9 shields from one bad request. No ruling is opened.

## Errors and recovery

No diagnostics and no native panics. New error values: `net.Reset`, `Failed("address in use:
…")`, `Connect(Reset)`. A port outside `0..=65535` still ends the test as not built (#106).

## Spec gaps (decisions NS-1 to NS-11)

1. **NS-1 `listen`.** Hosts compare as NH-3 (no `localhost` and `127.0.0.1` aliasing). Port 0 is
   port 0: a `Listener` cannot report a port, so there is no ephemeral port to learn. A second
   `listen` on an open host and port is `Failed("address in use: <host>:<port>")`; once the first
   is released, it is free. `only` narrows `listen` as it does `connect`. A real backend would
   give port 0 an ephemeral port, so two `listen(port: 0)` differ between runtimes; the gap is
   that `Listener` cannot report its port (DOC-SPEC 16 candidate).
2. **NS-2 `connect`'s order.** Cancelled, `Failed` (host rule), `Denied`, `Refused` for a
   `testing.host` host even with a listener there (DOC-SPEC 13 says so without exception; the
   issue's "listener first" is overruled by the spec), a listener at the host and port (`Ok`),
   `Refused` (the host answers elsewhere), `Unreachable`. `connect` never waits:
   the connection is queued for `accept`, and the client may write before it is accepted.
3. **NS-3 Writes never wait.** The simulated pipe has no bound, so no write blocks and no write
   can deadlock; bytes are counted by the heap limit as they are buffered.
4. **NS-4 What a peer sees.** `finish` on the writer: every byte, then the end. `Conn.reader`:
   the end at once on the other side. A writer abandoned, or a connection abandoned unsplit: the
   bytes already drained, then `Err(Net(Reset))` (the abandon discarded unflushed bytes, so the
   peer must not take it for a clean end). A reader closed or abandoned: the peer's next drain is
   `Err(Net(Reset))`. A listener released: its queued connections are abandoned, and a later
   `connect` is `Refused` or `Unreachable` by NS-2. The real backend must close an abandoned
   socket abortively (RST, not FIN) so the two runtimes agree.
5. **NS-5 A trap in a serve handler.** The task ends; one log line `{"level":"error","message":
   "the handler trapped","trap":"<Kind>: <message>","at":"<file:line:col>"}` (DOC-SPEC 16 leaves
   the trace open; none is written). `net.serve`: the connection is abandoned (NS-4). `http.serve`:
   the client gets `Err(Connect(Reset))`, not a made-up `500`, so a test can tell a trap from a
   handler's own error response.
6. **NS-6 HTTP lookup.** After NH-2's checks: an `http.serve` at the host and port (default 80 or
   443), then a raw `listen` there (`Connect(Refused)`: the simulation does not speak HTTP over a
   pipe), then `testing.host` (any port, NH-3), then `Connect(Refused)` when anything answers at
   the host (as NS-2), then `Unreachable`.
7. **NS-7 How a serve returns.** Only when its scope is cancelled (or its deadline passes), with
   `Err(Cancelled)`, as every blocking call does (SM-2), after its tasks have ended (cancellation
   is cooperative: a handler runs to its end, and its response still reaches the client). It
   holds the listener (`take l` moves it) open until its tasks end, then releases it as it returns:
   requests and connections still queued are dropped (a client gets `Connect(Reset)` or a reset pipe), and the
   host and port are free.
8. **NS-8 Switch points.** `listen`, `connect` and `accept`, and a pipe's refill, drain and
   `finish` have the blocking check's switch point first (TK-3, ST-6; a buffered `write` is not a
   switch point), and `accept`, a refill and an HTTP request to `http.serve` switch again each
   time they wait. `split` and `reader` are not switch points.
9. **NS-9 Which binding releases.** Whatever the checker's linearity pass counts as giving a
   place away moves the handle: a `take` argument, a `let` of a resource, a constructor argument,
   an owned `match` scrutinee (`Expr::Move`, from `Facts.moves`), and a capture a `group`,
   `within`, `shielded` or `spawn` literal takes (`Lambda.takes`, from `Facts.lambda_takes`; the
   closure moves it into the frame of its call). The older binding is empty, so the new owner's
   scope releases it. A read leaves the handle where it is. Once a pattern binds (a `match` arm,
   `while let`, `for`, a closure parameter, a `guard`), the evaluator drops the value it was bound
   from; a contract keeps its arguments only as text. Release is the walk
   (#204): `World::sweep` frees each slot no handle holds, and what it owned, to a fixpoint,
   before every scheduling decision and every listener lookup.
10. **NS-10 A trap and its group.** The trapping task's frames unwind first, so its resources are
    released before its group is cancelled (DOC-SPEC 9, rules 2 and 3). A peer task woken by both
    checks cancellation first (TK-5), so it sees `Cancelled`, not `Reset`.
11. **NS-11 An `http.serve` handler's `Io`.** A child of serve's group scope, not of the client's
    scope as NH-7 gives a `testing.host` handler: the server runs apart from its client, so a
    client's deadline ends the client's wait (`Cancelled`) but not the handler.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0034-sim-net` | accepts | connect → accept → split, both directions; `reader` gives the end; finish gives every byte then the end (NS-4); an abandoned writer and an unsplit conn give `Reset`; a closed reader makes the peer's finish `Reset`; a released listener refuses (NS-2, NS-4); address in use, then free after release (NS-1); `connect` order (NS-2, `testing.host` first); `only` narrows `listen` and `connect`; `accept` and a read cancelled by `within`; a client that writes before accept (NS-2); release on each exit path: `?`, a trap through `isolate`, cancellation, `return`, `break`, `continue`, a `defer w.finish()?` skipped by `?`, a package resource type holding a net writer (DOC-SPEC 10 rules 3, 5); the `take` move and the `let` move (NS-9); a trap in a task with a peer in its group (NS-10) |
| `test/0035-sim-serve` | accepts | `net.serve` echo with two clients; a trap in one connection is logged and the next is served (NS-5); serve returns `Err(Cancelled)` after its tasks end (NS-7); `http.serve` answers `get` with the request as sent (NH-6), default port 80 (NS-6); `http.serve` before `testing.host`, a raw listener `Refused` (NS-6); a trapping `http.serve` handler gives `Connect(Reset)` and a log line (NS-5); a client deadline during a slow handler (NS-8) |
| `test/1022-net-failures` | rejects | `?` of `Refused`, `Unreachable`, `Reset` (read), `Failed` (address in use, bad host), `Denied`, `Connect(Reset)`, `http.serve`'s `Connect(Failed)`; a deadlock in `accept`, in a read and waiting for an HTTP response, with their report lines; a non-trap stop in a serve handler ends the test (SM-11); a port out of range to `listen` and `http.serve` (#106) |
| `test/1003-not-built-yet` (changed) | rejects | `a_listener` becomes `a_streaming_fetch`: `http.fetch` stays not built (#217) |
| `crates/agl/tests/std_natives.rs` | unit | the natives and `NOT_BUILT` agree |
| `stream.rs`, `net.rs` unit tests | unit | sweep to a fixpoint (reader over reader); a released listener frees its address and backlog. A net wait waking on data and on cancellation is pinned by `0034` (`a_read_waits_for_the_peer`, `accept_and_read_are_cancelled`) |

## Review

- spec-reviewer (design, note draft): fix-then-ship. 8 MAJOR fixed in the note before cases: `take`
  moves (`Expr::Move`) and NS-9 for `let` and captures; NS-10 (trap order); NS-11 (serve `Io`);
  NS-6 aligned with NS-2; NS-7 states queued and in-flight requests and the listener's release;
  NS-2 follows DOC-SPEC 13 (`testing.host` refuses first); exit-path cases and 1022's report and
  `?` cases added. MINORs fixed: NS-8 wording, NS-1 and NS-4 runtime notes, `http.serve` has no
  `Denied`, NH-7 and NH-8 marked ruled. Deferred: heap-limit counting of pipe bytes and a handler
  trapping inside `Locked.with` under serve (#221, #222).
- spec-reviewer (review, e7e3bc7): fix-then-ship. 7 MAJOR fixed in the fix pass: a closure kept
  its taken captures, a `match` scrutinee and a `while let` value outlived the body's `take`
  (with `for` and closure arguments, found beside them), NS-9 lists the scrutinee, NS-1 and NS-2
  state the shared address space, NS-6 gets a rejecting case, NS-7 is pinned inside the task and
  for in-flight and queued requests (the listener now stays open until serve's tasks end). A `?`
  of serve's `Err(Cancelled)` has no rejecting form: `Task.cancel` consumes the task and
  `within` gives `TimedOut` (IMP-18). MINOR fixed: the literal cases check from inside the literal.
- rust-reviewer (review, e7e3bc7): fix-then-ship. 2 MAJOR fixed (match scrutinee, closure
  captures). MINORs deferred to #223 (sweep and pipe cost, layout, `served`'s `Err` pass-through).
- spec-reviewer (review round 2, 1fbd341): ship.
- rust-reviewer (review round 2, 1fbd341): 2 MAJOR fixed (a contract's entry values and a
  `guard`'s value outlived the body's `take`), pinned by `a_take_under_a_contract_or_guard_releases`;
  the closure lock is skipped when a literal takes nothing.
