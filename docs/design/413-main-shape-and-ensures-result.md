# 413: `main`'s shape, `result` in an `ensures` lambda, CHK-2 closed

**Implements:** DOC-SPEC 3 (entry point), DOC-SPEC 12 (`ensures`, `result`), DOC-SPEC 3 and
"deprecated" (`api.agli` shows the clause). **Issues:** #41, #46, #413; ruling #416 (E0195, DOC-SPEC 3 rev 509).
**Status:** built

The batch starts from #41. Notes 001–069 were numbered in sequence and `041-` is taken, so this
note takes the number of #413.

## Scope

- **#41 (CHK-2).** Nothing left to build. E0112 is done (`check/0043-guard-else-never`,
  `check/1127-guard-else-falls-through`). The `deprecated use` line in `api.agli` shipped with
  `agl api` (#90): `api/0002-deprecated` holds it, and `tests/api.rs` checks the committed file
  byte for byte against what `agl api` writes. `api/0013-diff-minor-deprecated` pins the minor
  label, and `api/1004-derived-stale` rejects an `api.agli` missing the line. The PR closes #41 with
  no code.
- **#46 (UN-9).** Check the shape of the root module's `pub fn main` against DOC-SPEC 3:
  `pub fn main(io: Io, args: List<String>) -> Result<(), E>`.
- **#413 (CT-L1).** Inside a lambda in an `ensures` clause, `result` has the function's result
  type, at any lambda depth (DOC-SPEC 12).

Not here: a `main` in a module other than the root is an ordinary function, as `main_show` treats
it today. `agl run`'s
own handling of `main` is unchanged.

## Design

**`main`'s shape.** `types/kinds.rs`, beside `main_show`, sharing its search for the root
module's `pub fn main` so the two never disagree on which `main`. Stops at the first piece of
the signature that differs, in source order, and reports E0195 there:

1. Type parameters: none. Reported at the type parameter list.
2. Parameters: no `self`, then exactly two, both positional (no `;` labelled section) and with
   no mode (`mut`, `take`). The first lowers to the prelude `Io`, the second to `List<String>`.
   Names are free (`world: Io` is fine). A `self` is reported at `self` and takes no slot. A
   wrong type is reported at that type, a label or mode at that parameter, a missing parameter
   at `main`'s name, an extra one at the third parameter.
3. Result: lowers to the prelude `Result` whose first argument is `()`. A missing result type is
   reported at `main`'s name, a wrong one at the result type (at `Result`'s first argument when
   only that differs).

The message names the spec's shape: "`main` must be `pub fn main(io: Io, args: List<String>) ->
Result<(), E>`; <what differs>". A `take` mode that E0502 already rejects (its type is not a
resource), or on a type that contains `Unknown`, adds no E0195 for the mode; the parameter's
type is still checked, so `io: take Int` gets E0502 and E0195 at `Int`. A piece whose type *contains* `Unknown` (already reported, e.g.
E0199 in `List<Nope>`) counts as matching, so no E0195 follows another error.

`main_show` (E0240 on `E`) is unchanged and independent: whenever the result is a `Result`, its
`E` is checked, so a wrong parameter or a wrong success type and an `E` lacking `Show` give two
diagnostics, two root causes.

**`result` in a lambda.** `types/infer.rs`, the `result` name path (`self.ensures > 0 &&
name == "result"`) takes the result of the nearest enclosing `FnCx::Fn` in `self.fns` instead of
`fn_result()` (`fns.last()`, a lambda's `Closure` inside the clause). `fn_result()` is unchanged:
`return` and a lambda body's expectation still need the lambda's own result. When `result` is
read inside a lambda (a `Closure` frame above the `Fn`), it is a capture: it goes through the same
capture check as a captured parameter (`infer/capture.rs` `check_capture`), so a resource result
gets E0421 and a second-class one E0441, as `h` does in `ensures [1].all(fn(x) { h.size() >= x })`.
Lowering already captures `result` (design 348); `test/0059` proves the value at run time.

A closure parameter named `result` is the program's name and wins inside that lambda, as DOC-SPEC
12 says of parameters and package items: the local lookup already runs first.

## Errors and recovery

- E0195 (shape of `main`), at most one per `main`, none after an `Unknown` piece.
- E0240 (`E` lacks `Show`), unchanged, may join one E0195: separate causes.
- #413 removes a false E0200 / E0199 inside `ensures` lambdas. A real mismatch there
  (`result == "a"` on an `Int` function) still gets one E0200 naming `Int`; a resource `result`
  captured gets E0421.

## Spec gaps

- **UN-17.** DOC-SPEC 3 gave `main`'s shape but no code. **Ruled in #416 (DOC-SPEC 3 and 14, rev 509):**
  E0195 "entry point has the wrong shape", once, at the first part that differs (first built as
  E0200, the mismatch code). The shape is read
  strictly: no type parameters, no labelled section, no modes, exactly the two types; anything else
  is not the spec's signature, and the runtime could not call it.
- **UN-18.** A root module with no `pub fn main` is a library, and a non-`pub` `fn main` there is an
  ordinary function: DOC-SPEC 3 names only `pub fn main`. Not an error.
- **CT-L1** (no choice, recorded for the pinning case). `result` in an `ensures` lambda is the
  function's result at any depth, and a capture; a closure parameter named `result` wins.

Both UN rows go next to UN-9 in `docs/decisions.md`; UN-9's "not checked yet" clause points at
UN-17.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0056-main-shape` | accepts | `pub fn main(world: Io, argv: List<String>) -> Result<(), String>`; a `pub fn main() -> Int` in `app.util` is not checked |
| `check/0058-main-private` | accepts | no `pub fn main` (a library); a private `fn main` in the root module (UN-18) |
| `check/1221-main-shape-params` | rejects | E0195 at `List<Int>` (second parameter) |
| `check/1227-main-shape-io-and-show` | rejects | E0195 at `Int` (first parameter) and E0240 at `Plain` |
| `check/1222-main-shape-arity` | rejects | E0195 at `main` for a missing `args` |
| `check/1228-main-shape-extra-param` | rejects | E0195 at the third parameter |
| `check/1240-main-shape-labelled` | rejects | E0195 at the labelled `args` |
| `check/1241-main-shape-mut` | rejects | E0195 at the `mut` parameter |
| `check/1243-main-shape-take` | rejects | only E0502 for `take` on `List<String>`: a mode that is already an error adds no E0195 |
| `check/1244-main-shape-take-wrong-type` | rejects | E0502 at `take` and E0195 at `Int`: the type is checked past an exempt `take` |
| `check/1245-main-shape-take-unknown` | rejects | only E0199 for `take Nope` |
| `check/1246-main-shape-take-resource` | rejects | E0195 at the `take Handle` parameter: a legal `take` is still a mode |
| `check/1247-main-shape-self` | rejects | E0195 at `self` |
| `check/1248-main-shape-no-params` | rejects | E0195 at `main` for a missing `io` |
| `check/1242-main-shape-generic` | rejects | E0195 at `<E: Show>` |
| `check/1229-main-shape-no-result` | rejects | E0195 at `main` for no result type |
| `check/1238-main-shape-not-result` | rejects | E0195 at `Int`, no E0240 |
| `check/1223-main-shape-result` | rejects | E0195 at `Int` in `Result<Int, String>` |
| `check/1239-main-shape-ok-and-show` | rejects | E0195 at `Int` and E0240 at `Plain` |
| `check/1226-main-shape-unknown` | rejects | only the two E0199s for `List<Nope>`, `Result<Gone, _>` |
| `check/0057-ensures-result-in-lambda` | accepts | `result` in a lambda (`Int`), two lambdas deep (`List<Int>`), a closure parameter named `result` |
| `check/1224-ensures-result-lambda-mismatch` | rejects | E0200 for `result == "a"` in an `ensures` lambda, naming `Int` |
| `check/1225-ensures-result-resource-capture` | rejects | E0421 for a resource `result` read in an `ensures` lambda; one for two reads in one lambda, one per sibling lambda |
| `check/1249-ensures-result-second-class` | rejects | E0441 for a capability `result` read in an `ensures` lambda |
| `test/0059-lambda-frames` (extended) | accepts | `top(3)` with `ensures [n - 1].all(fn(x) { result == x + 1 })`: holds only if the lambda reads the function's result |

#41's cases, already on `main`: `check/0043-guard-else-never`, `check/1127-guard-else-falls-through`
(E0112), `api/0002-deprecated`, `api/0013-diff-minor-deprecated`, `api/1004-derived-stale`
(the `deprecated` line in `api.agli`, written, labelled minor, and stale when missing).

Cases changed outside the slice: `check/1194-json-codecs` and `check/0077-json-bound` declared
`pub fn main()` only as a place to put code; it is renamed `demo`, so nothing they pin changes.

## Review
- spec-reviewer (design, ea3dc06b): fix-then-ship — 6 MAJOR, 2 MINOR folded into the note at e746020f
- spec-reviewer (review, f1fa77b9): fix-then-ship — 3 MAJOR fixed in 3a92202f; 1 MINOR (`self` in `main`) fixed, its pre-existing half (`self` in a free function) deferred (#423)
- rust-reviewer (review, f1fa77b9): fix-then-ship — 3 MAJOR and 2 MINOR fixed in 3a92202f
