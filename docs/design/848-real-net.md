# 848: TCP sockets under the real `Io`

**Implements:** DOC-SPEC 8 ("Narrowing"), 9 (isolation of `net.serve`), 11 (scheduling, cancellation),
13 (`std.net`). **Builds on:** design 844 (AR-18 … AR-22). **Status:** built

## Scope
Under the real `Io`, in `agl run` and `agl build`: `Net.connect`, `Net.listen`, `Net.only`,
`Listener.accept`, `Conn.split`, `Conn.reader`, the `Incoming`/`Outgoing` streams, and `net.serve`, on
host TCP sockets. Never a simulated stand-in (INV-11); both modes print the same (BK-4). Out of scope:
`http` (#849, stays not built; it will sit on the socket layer below), `Fs` (#846), `Proc` (#847).

## Design
**Socket layer**, one module per backend, the only code that names a socket: `agl-interp`
`host/net.rs` (on `mio::net`), `agl-rt` `net.rs` (libc declared by hand; per-platform `sockaddr_in`,
`sockaddr_in6`, `addrinfo` layouts, with a size/offset unit test, as 844 did for `kevent`). All sockets
are non-blocking, so no call blocks the worker thread. API (what #849 will reuse): `lookup(host, port)
-> job`, `connect(addr)`, `connected(pending)`, `listen(addrs)`, `accept(l)`, `read(s, max)`,
`write(s, bytes)`, `shutdown_write(s)`, `abort(s)` (`SO_LINGER` 0, close), and the error map.

**One socket per connection, two directions.** A connection's socket lives in one shared host record
(`Rc` in the interpreter, a counted record in agl-rt) that both halves of a split point to; it is
closed when the last half goes. It is watched once, and the poller tracks readiness per direction: a
task parks on `HostWait::Fd(watch, Read | Write)`. A re-arm registers only the directions some task is
parked on, so a writable socket never wakes a parked reader in a loop. Socket watches are *level*:
their readiness lasts until a task parks on that direction again and wakes every task parked on it; each retries
and parks again on `EAGAIN` (stdin keeps its one-shot token). Both pollers gain `unwatch`, called
before close; agl-rt's `watch` gains the interest. This is the only change to the 844 machinery.

**Every call** has the blocking check's switch point first (NS-8), so a cancelled scope gives
`Err(Cancelled)` even with bytes waiting; then it tries the host call; on `EAGAIN` it re-arms, parks,
and tries again. A park cut short by its scope's cancellation gives `Err(Cancelled)`.

**Calls**, in the simulated model's order (natives/net.rs, sim/net.rs):
- `connect`: switch point; host rule (`Failed("not a host name: …")`, NH-3); `only` → `Denied(host)`,
  before any lookup or socket; port 0 → `Refused` (no host listens on port 0; macOS and Linux differ
  otherwise). An address literal (IPv4, or IPv6 with its brackets stripped) is used as is; any other
  name is looked up by a `submit`ted job (park on `HostWait::Job`). Each address in order:
  non-blocking connect, park on write readiness, read `SO_ERROR`. First success wins; else the last
  address's error.
- `listen`: switch point; host rule; `only` → `Denied`; lookup as above; bind (`SO_REUSEADDR`) and
  listen on the first address that binds, moving on only for `EADDRNOTAVAIL` and `EAFNOSUPPORT`.
  `EADDRINUSE` → `Failed("address in use: <host>:<port>")`, the simulated text (NS-1). Port 0 binds a
  port the host picks (departure from NS-1, AR-46).
- `accept`: switch point; accept, parking on read readiness; `ECONNABORTED`, `EINTR` and `EPROTO`
  (a client gone before it was accepted) are skipped and it accepts again.
- `Incoming` fill: read up to `max` (at most 64 KiB); 0 bytes → the end. `Outgoing` drain: write until
  all is sent, parking on write readiness. Writes never raise `SIGPIPE` (`MSG_NOSIGNAL` on Linux,
  `SO_NOSIGPIPE` on macOS).
- `Net.only`: unchanged; `Cap.hosts` (interp) and the scope view (agl-rt) narrow, and the real calls
  read them through the same `allows`.
- `net.serve`: the existing loop calls the real `accept`. Any other accept error (`EMFILE`, `ENFILE`,
  `ENOBUFS`) is not returned (NS-7: serve returns only when cancelled): serve waits 10 ms, in its
  scope, and accepts again.

**What a peer sees** (NS-4, mapped onto one socket):
- `finish` and `Conn.reader`: `shutdown(SHUT_WR)`; the peer reads every byte, then the end.
- A writer abandoned unfinished, or an unsplit connection abandoned: `abort` at once; the peer reads
  the bytes it already has, then `Reset`. The local reader, if one is still held, also gets `Reset` on
  its next call (TCP cannot reset one direction; departure, AR-45).
- A reader closed or abandoned before its end while the writer lives: nothing at once; when the last
  half goes, the socket is aborted, not closed, so the peer's next drain or `finish` is `Reset`. A
  reader that reached the end closes cleanly.
- A listener released: its socket is closed; the host resets the connections still in its backlog.

**Representation.** Interpreter: `Incoming`, `Outgoing`, `Listener` become enums `Sim(..) | Host(..)`.
agl-rt: new records `HostConn` (the shared socket and per-half state), `HostListener`; streams get a
second vtable (`host_fill`, `host_drain`, `host_finish`). The emitter picks `agl_rt_real_net_*` symbols
when `opts.simulate` is `None`; `http_member` keeps its own real-`Io` gate. In the interpreter,
`not_built_real` drops `CapKind::Net` and gains an arm refusing every `http` member except the pure
`text` and `json` (today `get` and `send` are refused only through their `Net` argument; dropping
`Net` alone would run the simulated `http_send` under the real `Io`, breaking INV-11). `1013`, `1151`
and `1152` stay as they are, in `build-skip`.

**Error map** (both backends, one table): lookup fails (`EAI_NONAME`, `EAI_NODATA`, `EAI_AGAIN`,
`EAI_FAIL`, or no address) → `Unreachable`; `ECONNREFUSED` → `Refused`; `ENETUNREACH`, `EHOSTUNREACH`,
`ETIMEDOUT` → `Unreachable`; `ECONNRESET`, `EPIPE`, `ECONNABORTED`, `ENOTCONN` → `Reset`; `EADDRINUSE` as
above; `EACCES`, `EPERM` → `Failed("permission denied")`; `EADDRNOTAVAIL` → `Failed("address not
available")`; any other → `Failed("os error <n>")`. Fixed words, not `strerror`.

## Errors and recovery
No diagnostics: every failure is a `net.Error` value or `Cancelled`. A failure to make the poller stops
the run as 844 does. A cancelled lookup leaves its job running; its result is never taken (AR-44).

## Spec gaps (rows AR-41 … AR-48)
- AR-41 Address order: a name's addresses are tried in lookup order; `connect` reports the last
  failure; `listen` binds the first that binds, moving on only when the family or address is
  unavailable, never on `EADDRINUSE`, so two processes never split one name's addresses.
- AR-42 The error map above; `connect` to port 0 is `Refused` without a socket.
- AR-43 `Net.only` compares the host as written, case ignored, before any lookup (NH-4); an address
  literal matches only itself; IPv6 literals are written in brackets (NH-3), stripped before use.
- AR-44 A write cut short by cancellation gives `Err(Cancelled)`; bytes already handed to the host
  stay sent. A read cut short consumes nothing (as AR-19). Every call has the switch point first.
- AR-45 What a peer sees, as listed above; the departure from NS-4: an abandoned writer also resets
  the local reader of that connection.
- AR-46 `Listener` cannot report its port (ruling #871). Real `listen(port: 0)` binds a port the host
  picks, which the program cannot learn (NS-1 keeps port 0 for the simulated network). Real-`Io` cases
  find a free loopback port by trying `listen` from a base drawn from `io.rand`, moving on only on
  `address in use`, so the run and build suites, which run at once, never share a port.
- AR-47 Writes are bounded by the host's buffers (departure from NS-3): a write the peer does not read
  waits, honouring deadlines and cancellation; while it waits on the host there is no deadlock report
  (AR-22). Cases pin only results loopback fixes, never ports or host wording, and print from one task
  after its joins.
- AR-48 Supersedes AR-6 for `Net`, `Listener`, `Conn` and `net.serve`, and BK-68's sentence that the
  build refuses them under the real `Io` (the rest of BK-68 stands). Cases 0319 … 0325, 1271 … 1276.

## Conformance plan (agl-run; each runs under `agl run` and `agl build`)
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `0319-real-net-echo` | accepts | replaces `1009-net-not-built`: listen (port search), accept in a task, connect, write, `finish`, read to the end |
| `0320-real-net-serve` | accepts | replaces `1150-net-listen-real-io-not-built`: `net.serve` echoes two connections; cancelled, it returns |
| `0321-real-net-only` | accepts | replaces `1215-net-only-not-built`: `only(["127.0.0.1"])` connects; `only(["LOCALHOST"])` allows `"localhost"` |
| `0322-real-net-localhost` | accepts | name lookup on the helper: listen and connect by `"localhost"` (AR-41) |
| `0323-real-net-reader` | accepts | two tasks read and write one split connection at once, 28 KB each way; `Conn.reader` gives the peer the end |
| `0324-real-net-drop-resets` | accepts | an unsplit connection released unread: the peer reads `Reset`; a listener released with a connection in its backlog: that client reads `Reset` (AR-45) |
| `0325-real-net-serve-trap` | accepts | a handler traps unsplit, and after a split and a write: the log line on stderr, that client reads `Reset`, the next connection is served (NS-5) |
| `1271-real-net-refused` | rejects | `127.0.0.1` port 1 → `Refused`; port 0 → `Refused`; `"a b"` → `Failed`; status 1 |
| `1272-real-net-only-denied` | rejects | hosts outside `only` → `Denied(host)` before any lookup (`no-such.invalid`), `connect` and `listen` |
| `1273-real-net-accept-deadline` | rejects | `within(50 ms)` over `accept` → `TimedOut`, status 1 |
| `1274-real-net-address-in-use` | rejects | second listen on a bound port → `Failed`, reason starts `address in use: 127.0.0.1:` |
| `1275-real-net-read-deadline` | rejects | `within(50 ms)` over a read the peer never answers → `TimedOut` |
| `1276-real-net-write-deadline` | rejects | `within(50 ms)` over writing 64 MiB to a peer that never reads → `TimedOut` (AR-47) |

Unit tests per backend: error map, including lookup errors (no case: an unknown name depends on the
resolver); bracketed `[::1]` parses (no case: CI may lack IPv6); a cancelled connect and a cancelled
lookup leave nothing watched; a reader and a writer parked on one socket both wake; a parked reader is
not woken by writability; agl-rt layouts per platform (`ai_addr` and `ai_canonname` swap places
between macOS and Linux).

## Departures in the build
- `agl-interp` uses `socket2` to set `SO_LINGER` 0 without `unsafe`.
- Readiness is one byte per watch id, kept for the run; level readiness lasts until a task parks again on that direction. Socket waits are `HostWait::Sock(watch, dir)`; `Fd` stays for stdin.
- `connect` takes an `ECONNRESET` from `SO_ERROR` as connected and gives `Reset` at the first read or write (AR-42).
- Every lookup failure but `EAI_SYSTEM` is `Unreachable`; every failure of a read, write or `finish` on an established connection is `Reset`, in both builds (AR-42).
- An abort wakes the tasks parked on both directions of its socket (AR-45; `1277`). Cases `1277`, `1278` and `0326-build-int-clamp` (the emitter gains `Int.clamp`, which the port search needs) were added in the build.
- `served()`'s trap log goes to stderr under the real `Io`, as `Log` does (AR-4).
- Untested paths (a lookup cut short, `finish` cut short, a second address) are #876.

## Seen, not filed
- `listen("localhost", p)` then `listen("127.0.0.1", p)`: the simulated network gives `Ok` twice (hosts
  compare as written); the real one depends on the address order of `localhost`.

## Review
- spec-reviewer (review, 5938614f): fix-then-ship — 1 BLOCKER (compiled stream errors) and 2 MAJOR fixed in b9cbc3fc/9cf87e55; 4 MINOR fixed; departures (c)–(i) accepted and recorded in AR-42, AR-44, AR-45, AR-47.
- rust-reviewer (review, 5938614f): fix-then-ship — 3 MAJOR fixed in b9cbc3fc/9cf87e55 (one registry handle, O(1) readiness, unit tests) except the tests in #876; 3 MINOR fixed.
- spec-reviewer (design, 7bb943eb): fix-then-ship — 10 MAJOR fixed in this revision (one shared socket,
  NS-4 mapped, switch point first, port 0, accept errors, bounded writes, trap and write-deadline
  cases, brackets, output from one task); 3 MINOR fixed (AR-48 wording, `http` arm, scope kept in one
  PR as the task asks).
