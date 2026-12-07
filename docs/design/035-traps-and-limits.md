# 035: Interpreter traps and limits

**Implements:** DOC-SPEC (rev 317) 4 ("Overflow"), 5 ("Constants": E0260, E0261, E0262), 9 ("Traps"),
12 ("Contracts": run-time clauses), 14 (`agl test`, `--json`, exit status), 15 ("Interpreter":
call-depth and heap limits). Builds on 028, 031, 032. **Invariants:** INV-3 (constants and
contracts are pure), INV-7 (one trap list), INV-10 (same verdict everywhere); IMP-21 (trap
unwinding at isolation boundaries) waits for step 5. **Issues:** #96, ruling #105 (E0261),
rulings #137 (TL-7, E0262) and #138 (TL-6, a static E0260), both ruled at rev 317. **Status:** built

## Scope

| In | Out (owner) |
| --- | --- |
| Clean `StackOverflow`: a call-depth limit, and a host-stack guard in place of the fixed nesting cap | Return traces in reports (#104) |
| Clean `OutOfMemory`: a heap limit over the live heap, and byte-sized checks before a sized allocation | Division by zero: §9 says it does not compile, so it is no trap. It stays "not built: E0710" (#103, IN-7) |
| `Contract`: `requires` and `ensures` checked at every call, `old(expr)` and `result` included | Contract elision by intervals (E0701), generated argument runs and E0830 (step 6) |
| E0261 and E0262 in `agl check`; E0260 for a cycle through a function body, static (CN-1, TL-6) | A refinement argument out of range (`pow(-1)`, `chunks(0)`, `repeat(count: -1)`): E0700, not a trap (#106) |
| `agl test --json`; a trapped test reports kind, message and position; later tests still run | `Rand.int` bounds: needs `Io` (step 5) |
| Tidy-up: every "not built … (#96)" path | Overflow already traps everywhere (028, 031): audited, not rebuilt |

## Design

**Limits** (`agl-interp/src/limits.rs`, new). `Limits { calls: usize, heap: usize, stack: usize }`,
`Limits::DEFAULT` = 50,000 calls (measured in debug and release builds, TL-1), a 512 MiB heap,
and a 1 GiB host stack minus a 64 MiB margin. `Interp::new(prog, limits)`.

- *Calls.* `frames.len() >= calls` traps `StackOverflow` "more than N calls deep", as today.
- *Host stack.* At the start of each test and each constant evaluation the interpreter takes
  the address of a local as its base. `enter()` (every `eval`, every cursor step) compares the
  address of a local with it; past `stack − margin` it traps `StackOverflow` "nested too deeply
  for the interpreter's stack", with no count, since where it fires depends on the build. The
  call limit trips first for ordinary bodies in every build (TL-1). This replaces `agl_ir::MAX_DEPTH` in the evaluator (lowering
  keeps it), so 3,000 calls with 30 nested `if`s each run, and no input reaches the host guard
  page. The caller runs the interpreter on a thread of `STACK_SIZE` (unchanged contract).
- *Heap.* `agl-interp` installs a counting global allocator from the `cap` crate (a
  `#[global_allocator]` static: no `unsafe` in this workspace, which forbids it), so every
  program that links the interpreter, `agl` and `agl check`'s in-process callers alike, has the
  same meter and the same verdict (design review BLOCKER). `enter()` and each call compare
  the live heap less the base with `heap`; past it, `OutOfMemory` "the heap passed its limit of
  512 MiB". The base is read at the start of each test and each constant, so a test's own
  garbage is freed when it ends (frames and values drop as the `Err` unwinds).
- *Sized allocations.* `natives::fits(n)` becomes `size(i, args, at, item_bytes)` and
  `Interp::reserve`: `n × item_bytes` past the remaining budget traps `OutOfMemory` before
  anything is allocated; a list grown one item at a time (`Seq` to a list, a `chunks` chunk)
  checks each doubling (`room_for_one`). `MAX_SIZE` goes. The rule: every native that can
  allocate more than its input (a list or text repeated, concatenated, joined, replaced or
  printed) calls `reserve` for the result first.

**Contracts** (lowering in `agl-check/src/lower/body.rs`, checks in `eval.rs::call`).
`ir::Func` loses `unsupported` for contracts and gains `requires: Vec<Clause>`,
`ensures: Vec<Clause>`, `olds: Vec<(Slot, Expr)>` and `result: Option<Slot>`;
`Clause { cond: Expr, text: String, loc }`, `text` the clause as written. `call` binds the
parameters, checks each `requires` in order, evaluates every `old(e)` into its slot (eagerly,
even where a short-circuit would skip it: TL-8), runs the body, writes the result slot and
checks each `ensures`. An early `return` and an `Err` through `?` both reach the `ensures`
checks with their value. A false clause traps `Contract` "`requires amount > 0` is false;
amount = -3", the parameters on entry listed by name with `string.debug` text (`self` first),
plus `result = …` for `ensures`. A false `requires` is reported at the call (the caller broke
it), a false `ensures` at its clause. A clause that itself traps reports that trap. Calls
through a function value go through `call`, so they are checked too.

**E0261 and E0260** (`agl-check/src/consts_eval.rs`, new; edge `agl-check → agl-interp`, which
keeps the arrows pointing at syntax: `agl-interp` depends only on `agl-ir`). When a package
checks clean, `names()` lowers it (for every `Want`, not only `Lower`) and calls
`agl_interp::eval_constants(&program) -> Vec<ConstFault>`. That function spawns its own
`STACK_SIZE` thread (`std::thread::scope`), so `check_package` stays safe on a 2 MiB test thread
and on `agl check`'s main thread; `agl check` itself also moves onto a `STACK_SIZE` thread,
since lowering recurses. Constants evaluate in unit and source order, each once.
Every fault is charged to the innermost constant being evaluated when it happened, and that
constant, with every constant still being evaluated around it, is marked failed: a reader of a
failed constant stops quietly. So `let a = b * 2`, `let b = big()` (overflow) is E0261 at `b`
only, and a cycle `a → f → b → g → a` is one E0260, at `b`, whose initializer holds the back
edge, as CN-2 places a static cycle. `ConstFault { id, kind }`, with `kind` one of:
- `Trap { kind, message, at }` → E0261 at the initializer expression: "the initializer of
  `too_big` traps with Overflow: the result does not fit `UInt8`", ending `, at file:line:col`
  when the trap is elsewhere (in a function it calls). A message, not a related span: §14's
  related spans lie in the diagnostic's own file, and the trap's place may be in another.
- `Cycle { reads }` → E0260 at the constant's name: "the constant `looped` needs its own value:
  evaluating its initializer reads `looped` again", or "… reads `ping`, whose initializer needs
  `pong`". No related span: the IR's constant read carries no position.

A constant that reads a constant already faulted stops quietly: one diagnostic per root cause.
A not-built stop or an internal error yields no diagnostic (the test that reads the constant
reports it at run time, as now); an internal error also goes to `report.internal`. Lowering
needs a clean package, so a trapping constant beside another diagnostic is reported once that
one is fixed.

**Static E0260 through functions** (`agl-check/src/types/consts.rs`, after ruling #138). The
constant graph gains a node per function and method. Edges come from the type pass's reach
records: a named constant or function, a method a call dispatches to (`api::graph::methods_of`,
every package impl's, through an interface), and a function named as a value. The search starts
from each constant in order. Naming a function adds no edge; a call through a function value
reaches one hub node that reaches every function the package names as a value. A reference at a
site that already has an error adds no edge. At a back edge, the constant innermost on the path segment closes
the cycle (no constant on it: plain recursion, skipped). The message names the shortest way from
that constant back to itself, "its initializer calls `through`, which reads `looped`", and the
related span is that constant's own first reference, so it stays in its file. A cyclic set the
search crossed into only after finishing part of it is reported at its first constant. Implicit
dispatch (operators, `f` placeholders, prelude calls) is not followed; the evaluator's `Cycle`
stays as the backstop for it (TL-6).

**E0262** (`Limits::steps`, `Limits::COMPILE_TIME`, after ruling #137). `Budget::step` counts one
step at every `enter` (each expression, and each item a sequence cursor yields) and, past
`Some(max)`, stops with `Stop::Unfinished`, which is not a trap. `constant()` saves and zeroes
the count while checking and restores it after, so each constant has its own budget. The fault
is `FaultKind::Unfinished`, E0262 at the initializer: "the initializer of `spin` does not finish
within the compile-time evaluation budget of 100,000,000 steps". Tests run with `steps: None`.

**Memory** (after the coordinator's measurement of the first head: 3.4 GB peak for
`test/1002`). No leak: live heap returns to its level after every test, trapped or not
(`crates/agl-check/tests/heap_baseline.rs`). The peak was each `OutOfMemory` test reaching
512 MiB, freed pages the allocator keeps, and about 10 KB of host stack per AGL call. Cases now
set small limits through `[bootstrap.limits]` in `agl.toml` (TL-9), read by the manifest and
applied to `agl test` (`Report::limits`) and to constant evaluation.

**Reporting** (`agl-interp/src/lib.rs`). `TestResult.failures: Vec<String>` becomes
`Vec<Failure { kind, trap: Option<&str>, message, lines, at: Option<Span> }>`, `kind` one of
`check`, `fail`, `trap`, `returned-err`, `not-built`, `internal`. The text renderer prints what
it prints today; `--json` prints one object per test then a summary object, from the same
structure. Exit status unchanged: 1 when any test failed.

## Errors and recovery

New codes: **E0261** `trapping-constant` and **E0262** `unfinished-constant` (registered with
explain text; E0262's states the budget, pinned by a unit test). E0260 gains a second source
(the evaluator), which never fires for a constant the static pass already reported, because
evaluation runs only on a clean package. No panic paths: every limit is a `Stop::Trap`.

## Spec gaps

| Id | Question | Choice |
| --- | --- | --- |
| TL-1 | Limit defaults (§15 says only "enforce") | 50,000 calls, 512 MiB heap, 1 GiB stack less 64 MiB. A body nesting `if`/`match` reaches the host stack at 79,000 calls in release and 225,000 in debug, so the call limit trips first in both |
| TL-2 | Nesting deep enough to exhaust the host stack within the call limit | `StackOverflow` too, with its own message and no count: §9's list is complete, and the only alternative is a crash. Candidate for DOC-SPEC 16 |
| TL-3 | What the heap limit counts | The process's live heap bytes since the test or constant began (allocator meter in `agl-interp`), not value sizes; sized allocations are checked before they happen. §12's per-test `allocs`/`bytes` figures stay step 8 |
| TL-4 | `agl test --json` shape (§14: "every command can answer in JSON") | One object per test: `{"test", "passed", "failures": [{"kind", "trap", "message", "lines", "span"}]}`, `span` in the diagnostic shape; then `{"summary": {"tests", "passed", "failed"}}`. A package that does not check prints diagnostic objects. `return_trace` reserved for #104. An `internal` failure exits 2 |
| TL-5 | When `agl check` evaluates constants | Only on a package with no other diagnostic, since lowering needs one; a trap in another constant's evaluation is not reported twice |
| TL-6 | CN-3 after evaluation | **Ruled (#138, rev 317):** static through function bodies, untaken branches included (`looped` moved from `check/0066` to `check/1179`). Implicit dispatch is not followed statically; the evaluator reports a cycle there |
| TL-7 | An initializer that never ends | **Ruled (#137, rev 317):** E0262, not a trap. Budget 100,000,000 steps per constant, measured at about 2 s on a debug build; documented in `agl explain E0262` and `docs/toolchain/index.md` |
| TL-8 | Contract failure text and place (§12: "names the clause and the argument values") | The clause as written, then `name = value` per parameter on entry, then `result = value` for `ensures`; `requires` at the call, `ensures` at the clause; every `old(e)` evaluated on entry |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0015-limits-and-contracts` | accepts | 40,000-deep recursion with nested `if`/`match`; 3,000 calls × 30 nested `if`s; the 100,000-adapter chain (from 1003); a 1M-item list; float overflow to `inf`; true `requires`/`ensures` with `old` on a `mut` parameter, `result`, an early `return`, an `Err` through `?`, `self`, and through a function value |
| `test/1002-faults` | rejects | each trap kind: `Overflow` (as before), `StackOverflow` by calls and by nesting (`src/deep.agl`), `OutOfMemory` by a sized request, a growing string and an endless `Seq` collected, `Contract` (`requires`, `ensures`, through a function value, on a method), `Todo`, `Assertion`; a later test still runs. Constant cases moved to `check/1178` |
| `test/1005`, `test/1006` | rejects | the size limit is now `OutOfMemory`; the call limit text |
| `check/0071-constants-evaluate` | accepts | constants calling functions and other constants, a 40,000-deep recursion, a contract that holds, a not-built `Int.max_value` (#98) |
| `check/1178-trapping-constants` | rejects | E0261 for Overflow, Todo, Assertion (in a called function, with its place), Contract (an argument from a call), StackOverflow, OutOfMemory (sized, and growing), an `impl` constant; a reader of a trapped constant gets nothing |
| `check/1179-cycles-through-functions` | rejects | static E0260: an untaken branch, `ping`/`pong`, `left`/`right`, an `impl` method, interface dispatch, a function named as a value, recursion beside a cycle |
| `check/1181-cycle-found-by-evaluation` | rejects | E0260 from the evaluator through an `f` literal's `Show` impl |
| `check/1180-unfinished-constants` | rejects | E0262 under a 1,000,000-step budget: `while true`, an endless `Seq` counted, a loop just past the budget, a reader of an unfinished constant gets nothing |
| `check/1182-bad-bootstrap-limits` | rejects | E0999 (now E0940, ruling #439) for a bad `[bootstrap.limits]` value |
| `crates/agl-check/tests/heap_baseline.rs` | — | live heap does not grow over repeated trapping tests |
| `check/0066-constants-acyclic` | accepts | a constant calling a recursive function that reads other constants, beside a function that reads it |
| `test/1003-not-built-yet` | rejects | `contract` and `a_long_adapter_chain` leave |
| `cli.rs` | — | `--json` per test and summary, and diagnostic objects for a package that does not check |

## Review

- spec-reviewer (design): fix-then-ship. BLOCKER (heap meter only in the binary) fixed: the allocator moved into `agl-interp`. MAJORs fixed: call limit 50,000 measured in both builds and the nesting case overshoots by over 25 times; fault attribution written down and pinned (`doubled`, `pong`, `right`); TL-8 records eager `old` and where each clause reports, with cases for early `return`, `?`, `mut`, `self`. TL-7 is ruling #137. MINORs: TL-2 marked a DOC-SPEC 16 candidate; Contract case uses a call result; not-built case is `Int.max_value`; TL-4 extended; TL-6 is ruling #138; header invariants corrected.
- spec-reviewer (review, d8232e2): fix-then-ship. BLOCKER (a constant charged to the first test that reads it) fixed: `agl test` evaluates every constant before the first test, pinned by `test/0015` `a_constant_costs_no_test_its_heap` (red without the fix). MAJOR (eager `old` and a trapping clause unpinned) fixed with `test/1002` cases. MINORs: the trap's place stays in the message (related spans are same-file), the note says so; clause text leaves comments out.
- rust-reviewer (review, d8232e2): fix-then-ship. BLOCKERs (`list.concat`, `String.replace`, `string`/`bytes` `concat` and `join` unbounded) fixed with `reserve` before the result, plus `List.append` and `string.debug`; one `test/1002` case each. MAJORs: the overshoot is now about 1.6× (recorded in TL-3); the process-wide count is documented in `limits.rs` (a per-thread count needs `unsafe`); `limits.rs` unit tests run tiny limits. MINORs fixed: no thread when there are no constants, a small-stack fallback when none can be made, no name clones per contracted call.
- Rebased on #136 and rulings #137 and #138 folded in (spec rev 317): static E0260 through functions, E0262 and its budget. Second review round below.
- spec-reviewer (review, 7a5801d): fix-then-ship. MAJORs fixed: naming a function is no call (function values go through one hub reached by calls through a value; `check/0066` `dispatch`, `handlers`); a rejected call adds no edge (`check/1179` `label`). MAJOR to the user: every impl through a bound (ruling #146, TL-10). MAJOR deferred: a constant in a refinement bound (#147, TL-11), which predates this slice.
- rust-reviewer (review, 7a5801d): fix-then-ship. MAJORs fixed: `cyclic` uses set sizes (linear); nested step budgets pinned (`check/0071` `first`, `second`, red without the restore); the fallback pass pinned (`check/1179` `k`). MINOR fixed: a back edge into a reported set is skipped. MINORs left: `methods_of` per site and `path.position` per back edge, both linear in practice.
- Memory, from the coordinator: per-case limits (TL-9) and a heap-baseline test; peak per case from 3.4 GB to at most about 125 MB.
- Rebased on #144 (interface dispatch), which took design 034 and several case numbers: this note is 035, and its cases are `check/0071`, `check/1178` to `check/1182` and `test/0015`. An operator on an untyped `old(e)` takes the built-in operator (TL-8, #148).
