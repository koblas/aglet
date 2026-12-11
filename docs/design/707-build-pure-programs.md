# 707: `agl build` compiles pure programs through LLVM

**Implements:** DOC-SPEC 15 (compiled backend, lowering table, conformance rule "every `run`
case executes in the interpreter and in the compiled build"), DOC-SPEC 14 (`agl build`, exit
status), DOC-SPEC 4 (integer overflow, division, shifts), DOC-SPEC 9 (`main` and traps).
**Decisions:** GT-1, GT-3, GT-9, GT-12, GT-15, GT-19. **Status:** built

## Scope

`agl build [-o PATH]` checks the root package, lowers it as `agl run` does, and compiles the
program reachable from `main` to one native executable. The program it builds prints, traps and
exits exactly as `agl run` does on the same package: the same stdout, the same stderr byte for
byte (trap report and return trace included) and the same status.

In: `Int` and the seven sized integer types with every check of the lowering table (overflow
intrinsics for `+ - *`, compare for negation and `abs`, divisor zero and `MIN / -1` before
`sdiv`/`srem` with `MIN % -1` = 0, shifts by the width or more through compare and `select`),
`Widen` (`sext`/`zext`), `truncate`, `pow`, the `wrapping_*`, `checked_*` and `bit_*` members,
`T.of` and `to_int` (a narrowing that can lose a value checks the range and gives `None`); `Bool`; `()`; records, tuples, sums,
recursive sums (boxed), error unions; `match`, `if`, `let` patterns, `while`, `for` over an
integer range, `break`, `continue`, `return`; direct calls of monomorphized instances;
`requires`/`ensures` (trap `Contract`, its report showing each parameter as `agl run` does, records,
sums, tuples and quoted strings included); `?` and the return trace (GT-9, its 16-site cap and
`… and N more` line); the `calls` limit (trap `StackOverflow`, as `agl run`).

The minimum that every `agl-run` case needs, though it is not pure: `main`'s `Io` is an opaque
handle, `io.console.print` is the one capability member compiled (it writes a line to fd 1,
unbuffered, and is `Ok(())`; a closed stdout stops with `agl: standard output closed`, status 2, as
AR-10; `SIGPIPE` is ignored); `args` is a `List<String>` whose only compiled member is `len`;
`String` is literals, f-strings and `Show` of `Int`, `Bool` and `String`. A non-UTF-8 argument stops
the program with status 2, as AR-9.

Out, each refused by the build (below) and each filed (tasks #711; capabilities, resources and unwinding #712; collections, closures, `Float` #713; counts, freeing and the heap limit #714; simulated `Io` #715; interval check removal #716): tasks, channels, `select` and the
preemption strip check (GT-3); every other capability and resource, `defer`, trap unwinding
(GT-2); lists, maps, closures, `Float`; reference counts and freeing (nothing is freed yet);
interval-based check removal beyond the `Overflow::Proved` marks the IR already carries;
refinement entry checks; the heap limit and `OutOfMemory` (nothing is freed, so a live-heap limit
cannot be measured yet; a failed allocation ends the process with a message); the null niche for
`Option` of a pointer; `--release` (#636 stays open); foreign code (#435).

## Design

**Typed tables in `agl-ir` (cross-crate API).** The IR is untyped; the interpreter does not need
types, the backend does. The lowering (`agl-check/src/lower`, which already monomorphizes, one
`FuncId` per instance) fills tables the interpreter ignores:

- `pub enum ValTy { Unit, Never, Bool, Int(IntTy), Float(FloatTy), Str, Tuple(Vec<ValTy>),
  Named { ty: TypeId, args: Vec<ValTy> }, Union(Vec<ValTy>), Param(u32), Other(String) }`.
  `Other` names what the backend refuses (`List<String>` gets its own variant only if `args`
  needs it).
- `Func.types: Option<Box<FuncTypes>>`, `FuncTypes { slots: Vec<ValTy>, ret: ValTy }`: the
  concrete type of every slot of the instance and its return type.
- `TypeInfo.field_tys`: per record field, and per sum variant payload field, in terms of
  `Param(n)` for the declaration's type parameters.
- `Program.type_arg_tys: Vec<Vec<ValTy>>`, parallel to `type_args`, so `Construct.targs` reads
  structured.

The backend synthesizes every other expression's type from these (literal, slot, call return,
field, constructor, std-member table). Where it cannot, it refuses.

**Backend crate `crates/agl-llvm`.** `pub fn build(prog: &Program, out: &Path) -> Result<(),
BuildError>`. Pass 1 walks every function reachable from `main` and its contract and `show_err`,
and refuses the first construct outside the slice: `BuildError::NotCompiled { what, loc }`.
Nothing is written then. Pass 2 emits one textual `.ll` module (LLVM 18 syntax: opaque pointers,
no target triple, so the runner's clang parses it), then runs `clang -O0 prog.ll libagl_rt.a -o
out` (`AGL_CLANG` overrides `clang`). Lowering follows the DOC-SPEC 15 table: `Int`→`i64`, sized
→`iN` with signed or unsigned `*.with.overflow` intrinsics branching to the trap call;
`Bool`→`i1` (`i8` in memory); record and tuple → LLVM struct by value; sum and error union →
`{ i32 tag, [N x i64] }` written and read through an `alloca`; a recursive position → pointer to
a heap box; `String` → `{ ptr, i64 offset, i64 len }` (spec layout, no count yet); every
function carries `"probe-stack"="inline-asm"` (GT-12); `Result`'s `Err` carries the return trace
inline, sixteen `i32` site indexes and a count (GT-9).

**Trap path: direct exit, no unwinding.** With no tasks and no resources nothing needs release,
so a trap calls `agl_rt_trap(kind, msg, at)`, which writes the report and exits 101. Unwinding
(GT-2) comes with the first slice that holds a resource or runs a task.

**Trap trace: a shadow stack.** Each call site pushes its location index before the call and
pops after; `main`'s frame pushes its declaration. The trap report prints the trap location, then
the stack innermost first, exactly as `trap_trace` in `agl-interp` does (AR-17). Locations are a
static table of `file:line:col` strings emitted into the module. Its capacity is the package's `calls`
limit plus one, baked in at build time: the push past the limit traps `StackOverflow` with
`agl run`'s text, so the trace is never cut short. `main` runs on a thread whose stack is
`stack_mib` (the interpreter's `STACK_SIZE` by default), so the call limit, not the native stack,
is reached first; if the native stack is exhausted anyway, the process ends (GT-5, GT-6).

**Runtime crate `crates/agl-rt`.** `no_std` Rust, C ABI, `agl_rt_*` (GT-1, GT-15): init (args),
print, string concat and `Show` of integers, box allocation, shadow stack, trap, the `Err`
report. It reaches the OS through libSystem / libc `write`, `malloc` and `exit` for now (GT-15's
own system calls on Linux are deferred). Values in a contract report are printed by per-type
functions the backend emits, in `agl run`'s form (`Point(x: 0, y: 2)`, `"a"`). `crates/agl-llvm/build.rs` compiles it with `$RUSTC
--crate-type staticlib -C panic=abort` into `OUT_DIR` and embeds the archive with
`include_bytes!`; `agl build` writes it to a temporary directory for clang. The crate stays a
workspace member so clippy and its unit tests cover it; its own `[lints]` allow `unsafe_code`.

**CLI.** `Command::Build { release, output }`: diagnostics as `agl run` gives them (status 1);
no `main` as `agl run` (status 2); `--release` and a `NotCompiled` print `agl: … is not compiled
yet` (status 2). Default output `target/<package name>` under the package root. Help text says
LLVM (part of #679).

## Errors and recovery

No new diagnostic codes. `NotCompiled` is a tool error (status 2), one line, the first construct
found; nothing else is printed and no file is written. A clang failure is an internal error
(status 2) with clang's stderr. The backend never panics on an IR shape it does not expect: it
refuses.

## Spec gaps

- **Where `agl build` writes the executable.** DOC-SPEC 14 names no path or flag. Reading:
  `target/<package name>`, `-o PATH` overrides. Decision BK-3; ruling #708.
- **Status of a compiled program whose stdout is closed.** DOC-SPEC 14 allows a compiled program
  0, 1 and 101; DOC-SPEC 15 requires the output of `agl run`, which exits 2 (AR-10). Reading: as
  `agl run`. Decision BK-10; ruling #709.
- **Stack overflow.** DOC-SPEC 15 says a compiled stack overflow ends the process; its run rule
  says output matches `agl run`, which traps `StackOverflow` at the `calls` limit. Reading: the
  compiled build traps at the same `calls` limit, and only a native-stack exhaustion past it ends
  the process. Decision BK-11; ruling #710.
- **Which cases the run rule covers.** DOC-SPEC 15's rule names the seeded, simulated `run/` cases,
  which do not exist yet; AR-7 keeps real-`Io` cases in `agl-run/`. Reading: the compiled mode
  runs `agl-run/` now; seeded cases join when the simulated `Io` is compiled. Decision BK-9; a
  deferred issue for compiled simulated `Io`.
- **Text of the trap report and the `Err` report.** DOC-SPEC 9 says only "writes the trap report
  to standard error". The compiled build prints what `agl run` prints (AR-2, AR-17), since
  DOC-SPEC 15 requires the two to match. No ruling needed.
- Backend (BK-1: textual `.ll` and clang, not inkwell: no LLVM libraries in the Rust build, so CI
  needs no LLVM dev packages), runtime packaging (BK-2), refusing out-of-scope code (BK-4), trap
  by direct exit (BK-5), shadow-stack trace (BK-6), the compiled-run skip list (BK-7), departures from the table not
visible in output (BK-12: no null niche, boxes and strings never freed) and CI's
  clang (BK-8: the runner's preinstalled clang 18; the compiled mode fails, not skips, when clang
  is missing) are implementation choices, recorded in `docs/decisions.md`.

## Conformance plan

The harness gets a compiled mode, `crates/agl/tests/build_suite.rs`: for every
`conformance/agl-run` case, `agl build` in the case directory; if the build fails, its stderr and
status are compared to the case's expected files (stdout must be expected empty); else the binary
runs with the case's `args` and `env`, and stdout, stderr and status are compared. Cases listed in
`conformance/agl-run/build-skip`, one `name reason` a line, must be refused by the build
(status 2, `is not compiled yet`): a listed case that builds fails the test, whether its output
matches or not, so the list can neither go stale nor hide a miscompile.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `0011-build-integer-checks` | accepts | every width; `MIN % -1` = 0; `/` `%` truncate; shifts by 8, 16, 63, 64, 200; `wrapping_add`, `bit_xor`, `abs`, `truncate`, `Widen` |
| `0012-build-records-sums-match` | accepts | records, tuples, sums with payload, `match` on variants and int ranges, `while`, `for` range |
| `0013-build-generic-instances` | accepts | one generic fn and record at `Int8`, `Bool`, `Int` |
| `0014-build-recursion` | accepts | recursive fn; recursive sum (boxed) |
| `1019-build-min-div-neg-one` | rejects (101) | `MIN / -1` traps `Overflow`; trace through a call |
| `1020-build-int8-overflow` | rejects (101) | signed sized overflow intrinsic |
| `1021-build-uint-below-zero` | rejects (101) | unsigned subtraction below zero |
| `1022-build-negate-min` | rejects (101) | negation of `MIN` by compare |
| `1023-build-main-returns-err` | rejects (1) | `Err` exit 1, `Show` of a user error, error union, return trace |
| `0015-build-checked-option` | accepts | `checked_add` gives `None` |
| `0016-build-range-to-max` | accepts | `for k in lo..=Int.max_value` ends without `Overflow` |
| `0017-build-shift-count-and-widen` | accepts | shift count 257 on 8-bit, signed shift past width, `zext`, `Int8` `MIN % -1`, `Int8.of` |
| `0018-build-narrowing-to-option` | accepts | `UInt64.to_int` range check gives `None` |
| `1024-build-abs-min` | rejects (101) | `abs` of `MIN` |
| `1025-build-int8-min-div-neg-one` | rejects (101) | `Int8` `MIN % -1` = 0, then `MIN / -1` traps |
| `1026-build-contract-record-param` | rejects (101) | contract report shows a record and a quoted string |
| `1027-build-return-trace-cap` | rejects (1) | return trace capped at 16 with `… and N more` |
| `1028-build-err-arm-trace` | rejects (1) | `Err(e)` in an `Err` arm continues the trace |
| `1029-build-pow-overflow` | rejects (101) | `pow` overflow |
| `1030`, `1031`, `1032`, `1033` | rejects (101) | `Int16` `-`, `Int32` `*`, `UInt8` `+`, `UInt32` `*` overflow |
| `0019-build-unsigned-and-bit-members` | accepts | unsigned `/` `%`, `bit_*`, `wrapping_sub`/`mul`, negating unsigned 0, `checked_sub`/`mul` give `None` |
| `0020-build-huge-calls-limit` | accepts | a `calls` limit of `u64::MAX` grows the shadow stack on demand and is never reached |
| `1034-build-unsigned-negate` | rejects (101) | negating unsigned 1 traps |
| `1036-build-contract-quoted-escapes` | rejects (101) | contract report quotes `{`, `}` and control characters as `agl run` |
| `1037-build-contract-sum-tuple-option` | rejects (101) | contract report shows a sum, a tuple and an `Option` |
| `1038-build-nested-error-union` | rejects (1) | `?` widens `A \| B` into `A \| B \| Cancelled` with its return trace |
| `1039-build-ensures-result` | rejects (101) | `ensures` report shows `result = Err(Boom)` |
| `1040-build-requires-past-64` | rejects (101) | the 65th `requires` is checked when the 64th is proved |
| `1035-build-call-depth` | rejects (101) | `calls = 50` limit traps `StackOverflow` with the full trace |
| existing `0001`, `0004`, `0009`, `1001`–`1005`, `1007`, `1016`–`1018` | as they are | compiled match; checker failures and no `main` match without running |

Skipped, with reasons: `0002`, `0003` (env, log, clock), `0005` (tasks), `0006-shadowing-values`
(closure), `0006-non-canonical-layout-runs`, `0007`, `0008` (lists or other members, settled at
build time), `0010` (resource, `Option` guard), `1006`, `1008`–`1015` (capabilities, foreign,
deadlock: the interpreter refuses at run time after printing, the build refuses first).
CLI tests: `agl build --release` refuses; `-o` writes where asked.

## Seen, not filed

- A `Div` marked `Overflow::Proved` is a plain `sdiv`: a wrong interval proof would raise SIGFPE instead of a trap.
- Any SIGSEGV or SIGBUS in a built program prints the stack-overflow line, so a miscompile that faults would be mislabelled.
- The emitter refuses an expression nested deeper than 2000 (`1 + 1 + …` with 2001 terms), which `agl run` evaluates.

## Review

- spec-reviewer (design): fix-then-ship — 8 MAJOR fixed in this note (harness asserts refusal, run-rule scope BK-9, call limit BK-11, contract value printer, return-trace cases, `pow`/`checked_*`/`of`/`to_int` in scope, edge-case cases, closed stdout BK-10); MINOR 1 fixed (BK-12); MINOR 2 (split the IR tables out) declined: the tables have no user before the backend.
- spec-reviewer (review, 3807530f): fix-then-ship — 3 MAJOR (string quoting, contract report of sums/tuples/`Result`, union widening) and 2 MINOR fixed in 7bcfdf07, cases 1036–1039, 0019, 1034.
- rust-reviewer (review, 3807530f): fix-then-ship — 7 MAJOR (requires past 64, shadow-stack size overflow, native stack overflow, quadratic intrinsics, I/O below `agl`, quoting, tests) and 3 MINOR fixed in 7bcfdf07, 84e741dd, 290eed91.
- spec-reviewer (round 2, 290eed91): ship.
- rust-reviewer (round 2, 290eed91): fix-then-ship — 1 MAJOR (a `calls` limit past `i64::MAX` read back negative) fixed here, pinned by `0020-build-huge-calls-limit` at `u64::MAX` and a unit test.

## Departures in the build

- Refusal and emission are one pass; a refusal still writes nothing. `ValTy` has `Io` and `List` variants. A slot the lowering leaves untyped takes the type of its first binding.
- `agl-llvm` only emits text; `crates/agl/src/build.rs` owns the temporary directory and runs `clang`.
- The shadow stack grows on demand. A native stack exhaustion past the `calls` limit prints `agl: stack overflow: the program ran out of native stack` and exits 101 (GT-6, ruling #710).
- `requires` clauses past the 64th are always checked (a proved clause is true, so checking it is harmless).
