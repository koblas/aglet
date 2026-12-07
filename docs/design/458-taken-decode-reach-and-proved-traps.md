# 458: taken decode reach, and `traps` without proved `requires`

## Scope

Two reach fixes in `agl-check`, one per issue.

- **#460 (TL-11k).** E0260's decode reach treats a generic instance named as a value, and a
  bound member named as a value (`H.make`) on a non-generic impl, as if called. Both are false
  E0260s today (reproduced). TL-6, TL-11e and TL-11j say a taken one reaches only through the
  value-call hub.
- **#458 (IV-26).** `agl api`'s `traps` lists `Contract` for a call whose callee's `requires`
  are all proved at that call (design 436's mask). DOC-SPEC 14: `traps` lists "a contract not
  proved statically". API-6 says those lines go, and `--diff` calls it major.

Out of scope: proving `ensures`; how `agl api` itself treats a taken `H.make` (unchanged).

## Design

### #460, `crates/agl-check/src/types/consts.rs` and `types/infer.rs`

1. **`P(f)` carries `taken`.** (A direct entry replaces a taken path for the same parameter:
   the direct one already reaches every refinement the taken one would, without the hub.) `decodes: Vec<HashSet<ParamId>>` becomes
   `Vec<HashMap<ParamId, bool>>`: `p ↦ taken`, where `false` (reached directly) beats `true`.
   `Reach::DecodeParam(p)` inserts `p ↦ false`. In `grow_decodes`, an instance of `g` in `f`
   adds, for each arg whose `p ↦ t` is in `P(g)`, each of the arg's params `q ↦ t || inst.taken`;
   an entry changes when it is new or goes `true → false`, and a change re-queues `f`'s users.
   Each entry changes at most twice, so the worklist stays linear (#430).
2. **`instance_edges`** routes an arg's refinements to the hub (`taken`) when
   `inst.taken || t`, else as a direct edge from `inst.from`, as today.
   Soundness (INV-11): a taken path is only re-routed to the hub, never dropped; a holder that
   makes a value call still reaches it (cases 1293, 1294).
3. **`Reach::Method` carries `taken`.** It becomes `Method { iface, member, taken }`.
   Only a member reached by a field access (`H.make`, `x.m`) can be named rather than called:
   those `reaches_method` callers record the *member access node* (the node `called` holds when
   it is a callee) as `dispatch_sites` does, and `taken_functions` pushes the site with
   `taken = !called.contains(node)`. A caller that is a call by construction
   (`resolve_iface_route`, whose node is the `CallExpr`, so `called` never holds it) pushes
   `taken: false` at once. The builder checks all four callers (infer.rs:2805, member.rs:613,
   member.rs:2096, and any other) against this rule; a wrong `taken` there hides a cycle
   (case 1297). `consts::edges` sends a taken one's `methods_of` targets to `taken` (the hub),
   an untaken one to direct edges as today. `api::graph` ignores the flag (today's behaviour).

9. **A std call calls through a function value it is given.** Review found that a std
   higher-order call (`[1].map(H.conv)`, `[u].map(dec)`) pushes no `Reach::ValueCall`, so
   moving taken members and instances onto the hub hid real cycles that had direct edges
   before. A std call with an argument of function type that is not a lambda literal pushes
   `Reach::ValueCall` at the call. Lambda literals are left out: their body already counts for
   the holder. This also closes the older gap for a plain function passed to `map` (u12).

### #458, `crates/agl-check/src/api/graph.rs` and `types/infer.rs`

4. **Recording a proved call.** `ReqSite` gains `at: u32`, the callee node whose `Item` (or
   `StdContract`) reach the call records. `prover.requires` also returns, apart from the masks,
   the call sites whose clauses are *all* proved, package and std alike (`all_proved`). The
   masks stay as they are: a std call never goes into `facts.proved`, so lowering still never
   elides a std check (RQ-8). Only when `env.api`, push for each `all_proved` site
   `Reach::Proved(Some(item))` (package callee) or `Reach::Proved(None)` (std) at `span(at)`.
   `Reach::Proved` is `api_only`; `consts` ignores it. The builder confirms that the span equals
   the `Item`/`StdContract` site's span for a plain call, an associated call (`Meter.of(5)`), a
   method call (`m.add(5)`) and a std method call; a mismatch only over-reports (sound), and
   case 0023 catches it.
5. **Facts split.** `Facts` gains `requires: bool`: the function's own signature has a
   `requires` clause. `contract` keeps `ensures`, `StdContract`, dependencies and what callees
   pass on. `requires` is never joined into a caller as `requires`.
6. **Edges split.** `build` collects the `Proved` sites per unit as `(span, item)` (as `consts`
   collects `taken_at`). A `Reach::Item(it)` whose `(span, it)` is proved adds a *proved* edge,
   any other an ordinary one; a pair with an ordinary edge from any site is ordinary. A
   `StdContract` at a span with `Proved(None)` adds nothing. Edges through the value hub and
   interface hubs are never proved, so naming a callee as a value keeps its `Contract`.
7. **Solve.** Through an ordinary edge a caller gets `contract |= callee.contract ||
   callee.requires`; through a proved edge `contract |= callee.contract`. Other facts join as
   today. `traps` prints `Contract` when `contract || requires`. So a callee with `ensures`, or
   one that passes on a contract of its own callees, still shows `Contract` at its callers.
8. **`--diff`.** No code: a changed entry, derived lines included, is already major (API-9).
   Case 0024 pins it for a `Contract` line that goes.

## Errors and recovery

No new diagnostics. A call with an error skips the proof (436), so it keeps `Contract`. A
partial mask, an empty mask, a call through a value or a method by bound: not proved, line
stays. Nothing here can panic: maps and sets only.

## Spec gaps

- **API-6 amended** (decision row, no ruling needed): a call whose callee's `requires` are all
  proved there (a package or a std callee) passes on no `Contract` for them; the callee's own
  `traps` keeps `Contract` (other callers, other packages), and what it passes on from its own
  callees still counts. Pinned by `api/0023`, `api/0024`, `api/1007`.
- **TL-11k** (new row): `P(f)` and a named bound member's method reach carry `taken`. Pinned by
  `check/0094`, `0102`, `0103`, `1293` to `1297`. TL-11e's row gains: a direct entry for a
  parameter replaces a taken one.

## Conformance plan

| Case | Kind | Pins |
| --- | --- | --- |
| `check/0094-decode-generic-instance-taken` | accept | issue's example: taken generic instance, no value call |
| `check/0102-decode-bound-member-taken` | accept | `H.make` named, non-generic impl decodes a cyclic refinement |
| `check/1293-decode-generic-instance-taken-called` | E0260 | 0094 plus a call through `f` |
| `check/1294-decode-bound-member-taken-called` | E0260 | 0102 plus a call through `m` |
| `check/0103-decode-generic-instance-taken-lifted` | accept | `up<V>` calls `hold`, which only names `dec`: `true` stays `true` one level up |
| `check/1295-decode-generic-instance-taken-lifted-called` | E0260 | 0103 with `hold` calling `f(u)` |
| `check/1296-decode-generic-instance-taken-and-called` | E0260 | `dec` named and called in one body: direct beats taken |
| `check/1297-cycle-through-interface-path-call` | E0260 | `Sized.size(Crate(1))` is a call, never taken |
| `api/0023-traps-proved-requires` | accept | proved plain, associated, method, std `Seeded.int` and `Secure.int` calls: no `Contract`; unknown, partial, proved-once-unknown-once, `ensures`, a relay passing on its callee's unproved `requires`, proved but also named and value-called: kept; callees keep their own |
| `api/0024-diff-major-proved-requires` | diff | `before` lists `Contract`, now gone: `major` |
| `api/1007-proved-requires-stale` | E0930 | `api.agli` still lists `Contract` at a proved caller |

## Review
- spec-reviewer (design): fix-then-ship — 6 MAJOR (std route, interface-path call taken, lifted/mixed/relay/call-form cases) and 2 MINOR (match by (span, item), API-9) fixed in the note before code
- spec-reviewer (review, a6cfc656): fix-then-ship — 1 MAJOR (std higher-order call is no value call, hides cycles; §9), 3 MINOR (TL-11k names `x.m`, API-12 bound-call clause uncased, stale API-6 text) fixed in the fix pass; stray `d/` removed
- rust-reviewer (review, a6cfc656): ship — 3 MINOR: redundant filter in `solve` and two `Reach::Method` routes fixed in the fix pass; `proved_at` key shape not changed (no cost now)
- spec-reviewer (review round 2, 6b79d8b0): ship — §9 sound on ten cycle probes and two accepts; dependency callees given a function value deferred (#486)
- rust-reviewer (review round 2, 6b79d8b0): ship
