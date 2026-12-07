# 274: hand-built `Trap`, generic-instance limits, ordering natives

**Implements:** DOC-SPEC 6 ("Checked at the definition"), DOC-SPEC 9 (`Trap`, `TrapKind`). **Issues:** #274 (JS-D2), #352 (DI-3 caps), #365 (DI-F1). **Ruling:** #374. **Status:** built

## Scope

1. **#274.** `Trap(kind:, message:, location:, trace:)` checks today (arity from `PRELUDE_CTORS`) but lowers to "internal error: a call of a name with no fact", and `Trap`'s fields are untyped, so `x.trace.len()` lowers to a not-built node. This slice types the prelude `Trap` constructor and its fields, so a hand-built `Trap` lowers, its fields have their DOC-SPEC 9 types, members on them lower, and a `Trap(kind: k, ..)` pattern binds typed fields.
2. **#352.** Lowering's instance caps (500 per declaration, 2,000 per package, type argument depth 64, 256 parts) stop programs that check. This slice raises the caps far past cases 1012/1013, and replaces the not-built node past a cap with an `OutOfMemory` trap at run time (ruling #374).
3. **#365.** A test that the natives tagged as ordering are exactly `ORDERS`.

Out of scope: lazy instantiation (no help: in a doubling chain every instance runs), typing other prelude records.

## Design

**Trap (agl-check `types/env.rs`, `lower/body.rs`).**
- `prelude_ctor("Trap")` returns `Ctor { owner: Ty::prelude("Trap", []), tparams: [], fields: [kind: TrapKind, message: String, location: String, trace: List<String>] }`, in DOC-SPEC 9 order. The doc comment "Trap's fields are not modelled" goes.
- `Env::fields` gains a `Def::Prelude("Trap")` arm returning those fields, so `field()` finds `x.trace: List<String>` and member calls on it resolve as on any `List<String>`.
- The checker already records `facts.ctors[n] = owner` for every non-std ctor (infer.rs, unchanged). Lowering's `call` builds a record for a prelude record owner by mapping labels to `prog.prelude.trap`'s field order (as the codec does in `lower/codec.rs`); if the existing ctor path already handles a record owner by type id, it only needs the prelude id lookup.
- No edits under `types/infer/` (other slices own it). If a change there turns out necessary, the builder stops and reports.
- `member.rs`'s "loose field" fallback for `Def::Prelude("Trap")` stays as is: with fields typed it is no longer reached for the four fields, and a wrong field name is reported as today.

**Instance limits (agl-check `lower/mono.rs`, agl-ir, agl-interp `eval.rs`).**
- Caps become: 8,192 instances per declaration, 32,768 per package, type argument depth 256, 4,096 parts. The builder measures debug-build lowering plus run time of a doubling chain at each new cap and lowers the numbers (powers of two) if any past-cap case takes over 2 s; the chosen numbers and timings go in the Review section.
- Past any cap, the lowering error is the limit error, and wherever lowering turns an error into a node it builds `Expr::Trap { kind: "OutOfMemory", message, loc }` for that error, a new agl-ir node that `eval` runs as `trap(kind, message, loc)`. Message: "more generic instances than the interpreter holds". The node is reached only if the call runs, so a program that never makes the over-cap call runs, and `io.isolate` catches it as any trap.
- **Every path converts.** The limit is one value recognised in one place (the node constructor `unsupported` and whatever carries a lowering failure: `Target::Fail`, `cause_fn`/`find_cause`, generic function values, operator and interface dispatch, f-string `Show`, codecs in `codec.rs`). No path past a cap may still produce a not-built node; the builder greps every `too_many()`/`too_big` use and routes each.
- Every other `Unsupported` is unchanged.
- **Package-wide cap and order.** The package cap counts instances made by all code lowered, reached or not, so whether a running call traps can depend on other code in the package and on lowering order. Lowering order stays deterministic (the `queue` is a `Vec`, instances keyed in a `HashMap` but allocated in queue order), and 1015 states which chain traps. A constant whose initializer passes the cap would trap during constant evaluation (E0261, TL-5): recorded in DI-F3 and #374, not pinned by a case (needs a 32k-instance constant).

**Ordering natives (agl-interp `natives/`, agl-check `types/std_sigs.rs`).**
- In each natives module that has ordering members (`coll.rs`, `seq.rs`), the rows for members that reach `Interp::order`, directly (`Map.from`, `Set.union`, `Seq.min`/`max`) or through `order.rs`'s `sort`/`search`/`dedup`, move from `ENTRIES` to a sibling `ORDERED: &[Entry]`. `TABLES` lists both, so `lookup` is unchanged. Being in `ORDERED` is the tag.
- `pub fn ordering_members() -> Vec<(&'static str, &'static str)>` in agl-interp expands each `ORDERED` entry's owner slice into (owner, name) pairs.
- agl-check test `ordering_natives_are_listed` (next to `ordering_members_name_their_parameter`): the set of `ordering_members()` equals the set of (owner, member) in `ORDERS`. A native that reaches `Interp::order` through `order.rs`'s `sort`/`search`/`dedup` counts as ordering. `json.rs` sets `i.ord` itself and is not a std ordering member. The tag is kept by hand, as #365 asks; a new native left in `ENTRIES` that calls `order` is still caught only by a case that calls it (DI-F1).

## Errors and recovery

- `Trap(...)` with a field of the wrong type, `let n: Int = trap.message`, and the pattern `Trap(kind: 1, ..)` are each E0200 once; the call's type is still `Trap`, so no cascade at its uses. Wrong labels and counts report as today.
- The instance limit is a run-time `OutOfMemory` trap, not a diagnostic: the program checks. One trap per reached call; the lowering of the rest of the body continues.

## Spec gaps

- **DI-F3** (new row, supersedes DI-F2; ruling #374, now DOC-SPEC 6 rev 505): DOC-SPEC 6 did not say what a program needing more generic copies than the implementation holds gets; the user ruled for this reading: the instance table is heap; past the bootstrap's caps the call traps `OutOfMemory` (DOC-SPEC 9: "a configured heap limit is passed"), as the scheduler's task limit does. It is runtime, never in `traps`, and no check-time error comes from an instantiated body.
- **JS-D3** (new row): the prelude `Trap` constructor takes its four fields by label, typed as DOC-SPEC 9's `pub type Trap` declares them.

**Stale rows.** DI-3 (caps and not-built node), JS-15 ("DI-3's size bound"), JS-17 (hand-built Trap does not lower) and DI-F1 (#365 deferred) each get a trailing "superseded by DI-F3 / JS-D3 / design 274" note; the rows are not rewritten.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0056-hand-built-trap` | accepts | `Trap(...)` built by hand, field types, `.trace.len()`, `.message.len()`, a `Trap(kind: k, ..)` pattern, `f"{trap}"` gives `Overflow: m` (SM-6), `isolate` result's fields |
| `test/0022-json` (new row) | accepts | `a_trap_round_trips` encodes a hand-built `Trap` (#274) |
| `check/1139-trap-field-mismatch` | rejects | E0200 once each: `Trap(kind: Overflow, message: 1, location: "l", trace: [])`, `let n: Int = trap.message`, pattern `Trap(kind: 1, ..)` |
| `test/0057-instances-per-declaration` (was 1012) | accepts (reblessed) | 512 instances of one declaration run |
| `test/0058-instances-per-package` (was 1013) | accepts (reblessed) | 2,044 instances in a package run |
| `test/1014-past-instances-per-declaration` | rejects | a chain past the per-declaration cap traps `OutOfMemory` when reached by a direct call, by a generic function used as a value, and by interface dispatch (`f"{x}"` through a generic `Show` impl); `io.isolate` around it gives `Err(trap)` with `kind == OutOfMemory`; a test that does not reach it passes |
| `test/1015-past-instances-per-package` | rejects | disjoint chains past the package cap: the chain lowered last traps `OutOfMemory`, the earlier ones run (the case says which) |
| `test/1017-past-type-argument-size` | rejects | an acyclic `f((x, x))` chain past the parts cap traps `OutOfMemory`, and `json.encode` of a value whose type passes the cap does too |
| `test/1023-past-type-argument-depth` | rejects | an acyclic `f(Some(x))` chain past the depth cap traps `OutOfMemory` |
| agl-check unit `ordering_natives_are_listed` | — | tagged ordering natives equal `ORDERS` (#365) |

## Review

- spec-reviewer (design, note draft): fix-then-ship — 3 MAJOR (every path past a cap converts; isolate, typed-field and pattern cases; package-cap order recorded) and 3 MINOR (pattern syntax, stale rows, tag definition) folded into the note
- Caps chosen: 8,192 per declaration, 32,768 per package, depth 256, 4,096 parts (codecs stay 4,096); none halved. `agl test` wall time on the dev profile (opt-level 1): 1014 0.40 s, 1015 0.19 s, 1017 0.01 s, 1023 0.02 s, 1038 0.18 s, 1039 0.06 s; `agl check` of `check/1153` under 0.01 s
- spec-reviewer (review, 8061cbd1): fix-then-ship — 3 MAJOR (Trap wrong member E0199, constant past a cap pinned, fn value at the cap pinned) and 3 MINOR fixed in 8ce67b73
- rust-reviewer (review, 8061cbd1): fix-then-ship — 4 MAJOR (find_cause location, Trap wrong member, fn value test, codec-count case) and 2 MINOR fixed in 8ce67b73; nested find_cause at 0:0 deferred (#395)
