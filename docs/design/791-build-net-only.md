# 791: compile `Net.only` under the simulated `Io`

**Implements:** DOC-SPEC 8 "Narrowing", 13 `std.net`, `std.http`, 15 (BK-35). **Status:** built

## Scope
Simulated builds compile `Net.only`, and `Net.connect`, `Net.listen`, `http.send` and `http.get`
honour a narrowed `Net` as `agl run` does (decision NH-4). Under the real `Io`, `Net.only` stays
refused like every other `Net` member (BK-4).

## Design
Reference: `crates/agl-interp/src/natives/net.rs`, entry `Net.only`, `allows`, and the order of
checks in `connect`, `listen` and `http_send`.

- **Representation.** A compiled `Net` is a scope pointer (`ValTy::Io`). A narrowed `Net` is a
  runtime-made `View { scope: Scope, hosts }` in `crates/agl-rt/src/sim/net.rs`, its `Scope` first,
  so a pointer to the view is a pointer to a scope: a plain child of the receiver's scope, never
  cancelled, no deadline of its own, no shield. `blocked` and `deadline` walk through it unchanged.
  `Scope` and `SCOPE_LTY` do not change.
- **Lookup on the exact pointer.** Each `View` carries its own host array and a `next` link;
  the views form a global list, newest first, like the listener table. `allows(scope, host)`
  finds the view whose scope is that pointer, never an ancestor: in the interpreter a capability
  made under a narrowed `Net` (`Cap::of_in`) has no host list. Every connect, listen and send
  walks the list, so it costs one step per view made; views are few in a seeded `main`.
- **Interning.** `agl_rt_net_only(scope, list)` lower-cases the list, keeps the entries the
  receiver allows (NH-4: a nested `only` intersects), drops repeats, and returns the view for
  `(scope, hosts)`, made once and kept for the run. A loop that narrows the same way each pass
  makes one view, not one per pass; a loop that narrows to a new list each pass grows the list
  for the run, where `agl run` frees each `Cap` (as BK-68 keeps BK-24's unbounded pipe). A view holds no state of its own besides its parent pointer,
  so reusing it when a later frame's scope sits at the same address is still right.
- **Not a switch point.** `only` calls nothing that yields, as in the interpreter.
- **Checks.** `agl_rt_net_connect` and `agl_rt_net_listen` return a new code `DENIED` after the
  switch point and the host-name check, before any lookup; the emitter builds `Denied(host)` from
  the host argument as written. `http.serve`'s listen does not check (the interpreter does not).
  For `http.send`, a new `agl_rt_http_allows(scope, url, out)` runs after the URL and header
  checks (it parses the URL again with the same `url_target` that `agl_rt_http_url_ok` uses, so
  the two cannot disagree); when it refuses, it writes the host as the URL writes it, and the emitter builds
  `Connect(Denied(host))`. Return traces use the existing `connect`, `listen` and `send` sites.

## Spec gaps
None new: NH-4 already pins the interpreter's reading. BK-81 records how the build lowers it.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0044-sim-net-only` | accepts | connect and listen denied, nested `only`, case (off build-skip) |
| `run/0090-sim-http-only` | accepts | `http.send`/`get` through a view; order after URL and header checks |
| `run/0091-sim-net-only-cancel` | accepts | a deadline cancels a request through a view; the same view reused in a later scope; switch point, then host name, then the list; repeats and case in a list |
| `run/1050-sim-http-denied` | rejects | `Connect(Denied(h))` through `?`, `get` site |
| `run/1051-sim-net-denied` | rejects | `Denied(h)` through `?` after a nested `only`, `connect` site |
| `run/1052-sim-net-listen-denied` | rejects | `Denied(h)` through `?`, `listen` site |
| `run/1053-sim-http-send-denied` | rejects | `Connect(Denied(h))` through `?`, `send` site |
| `agl-run/1215-net-only-not-built` | rejects | `Net.only` under the real `Io` refused by the build (BK-4) |

## Review
- spec-reviewer (review, b9e8f9ae): fix-then-ship — 3 MAJOR (missing cases: cancellation through a view, check order, real-`Io` refusal) and 3 MINOR fixed in the follow-up commit; BK-68's row still names `Net.only` as refused, left as is because decisions.md is add-only, BK-81 amends it
- rust-reviewer (review, b9e8f9ae): fix-then-ship — 2 MAJOR (real-`Io` case, dedupe not pinned) and the note's drift fixed; linear view lookup and the second URL parse kept and recorded here
