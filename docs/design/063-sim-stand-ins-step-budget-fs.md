# 063: foreign stand-ins, a step budget for `agl test`, simulated fs edges

**Implements:** DOC-SPEC 8 ("Foreign functions" rule 5, "Simulation and the real world"), 12
("Tests"), 13 (`testing.stand_in`, "Files and network"), 15 ("Interpreter"). **Invariants:**
INV-7 (six trap kinds: the new stops are not traps), INV-10 (a test's outcome is a function of
the program and the seed; never wall time). **Decisions touched:** TL-4, TL-5, TL-7, TL-9, TK-8, TK-9, SM-9, SM-11; SD-2, SI-3; new SI-1 to SI-8, TL-13.
**Issues:** #160, #163, #289, #290 closed here; #217 left open (below); #310, #315 deferred; ruling #316 ruled (rev 487, as built), ruling #317 ruled (a), built as E0263 (rev 489). **Status:** built

## Scope

In `crates/agl-interp`, `crates/agl` (the failure kind's name), `conformance/`, plus three
surgical edits in `crates/agl-check` and one in `crates/agl-ir`, named in the shared notes:
`lower/mod.rs` (collect a `foreign fn`), `lower/body.rs` (its body), `types/std_sigs.rs` (drop
`testing.stand_in` from `NOT_BUILT`) and `manifest.rs` (`steps` also sets the test budget).

- **#160 `testing.stand_in`.** A `foreign fn` gets a `FuncId` like any function; its body is
  the new `ir::Expr::Foreign { func, loc }`. Evaluating it looks up the stand-in the test's
  world holds for `func` and calls it with the frame's parameter values; a `mut` parameter gets
  the replacement's final value back into the frame, so the caller's write-back works as for any
  call. No stand-in: the test fails with the new stop `Stop::NoStandIn(name)`, kind
  `no-stand-in`, "no stand-in for foreign function `app.bound`: register one with
  `testing.stand_in`". `testing.stand_in(io, target, with:)` stores `with` in
  `World::stand_ins: BTreeMap<FuncId, Value>` when `target` is a `foreign fn`'s value.
- **#290 a spinning test.** A per-test step budget, counted across all of the test's tasks:
  `Sched::steps`, in the world the baton carries, so the stop lands at the same step on every
  host. Past `Limits::test_steps` (default 1,000,000,000) the test stops with `Stop::Steps`, kind
  `steps`: "did not finish within N evaluation steps", then one line naming who ran it (`the
  test` or `task N (spawned at file:l:c)`, TK-9's names). The heaviest case in the suite takes
  36.5 million steps (measured: `0048`'s `deep_tasks_count_with_the_heap`); the default leaves
  27 times that. `[bootstrap.limits] steps` (TL-9) now sets this budget as well as the
  compile-time one, so a conformance case can spin in a few thousand steps.
- **#163 simulated fs.**
  - `Fs.list` and a directory `rename` walk a `BTreeMap::range` from `prefix/` instead of every
    node. `list` emits each key with no `/` past the prefix, and only on
    meeting a key inside a child's subtree (`prefix + child + "/…"`) jumps to `prefix + child +
    "0"`, `0` being the byte after `/`. Siblings that sort between a child and its subtree
    (`a-1`, `a.txt`) are kept. It costs O(k log N) for k children, the root included.
  - **Path edge.** A write to a view's root, the world's `/` included, is `Failed("is a
    directory")`: the root is a directory node, and every other write over a directory already
    says so. `publish` and `creatable` test "is a directory" before the parent; `read_only`
    is checked before both (`Denied`).
  - `read_bytes` hands out the file's own buffer, and `write_string`/`write_bytes` keep the
    value's buffer when it is the whole of one (no copy); a view still copies its range.
  - Cases for the uncovered branches the issue lists that still exist. `File.read_line`,
    `File.close` and "two handles" became stream readers and writers (SM-10 withdrawn, ST-13):
    the stream suites cover what remains of them (`0024`, `1018`), and the PR lists each.

Left open:
- **#217** (streaming HTTP). DOC-SPEC 16 still lists "The streaming HTTP calls are provisional"
  under known gaps, the condition the issue sets. Comment on the issue; nothing built. When it
  is built, `NoStandIn` is a stop that is not a trap and needs no `t`, so it can carry the pins
  in `1008`, `1019` and `1022` that `http.fetch` carries now.
- **#160's comment** (an abandon action that runs program code needs the release walk at scope
  exit): no foreign resource value can exist in a test yet. Ruled (#309, DOC-SPEC rev 486):
  `testing.handle<R>(io)` and an eager release at scope end, deferred to #310.
- **E0900/E0901** on foreign declarations are not reported (found in review; predates this
  slice): #315.

- **#289 `t.simulated(seed:)`**, built under ruling TS-R1 (#308 option 3, DOC-SPEC rev 486). A
  second world has its own files, hosts, environment, console, log, stand-ins and `Rand` seeded
  from `n`; it shares the test's clock; no task runs in it. `Cap` gains `world: u32`;
  `World::others: Vec<Side>` holds the other worlds' per-world fields and `World::current` names
  the one in place. `World::switch(k)` swaps a side's fields in (O(1) moves), so every native
  reads `world.files` etc. unchanged. The native wrapper switches to its first capability
  argument's world and back; `Sched::pause` switches to world 0 before passing the baton, so a
  task always resumes in the test's world. A file writer and a listener record the world they
  were made in. `Io.group`, `task.each`, `net.serve` and `http.serve` on a second world's `Io`
  stop the test with `Stop::Misuse`, kind `misuse` (SI-2's stop moved to it too).

## Design

- `ir::Expr::Foreign { func: FuncId, loc: Loc }`. `lower::collect` adds a `ForeignDecl` that
  has `fn` with `new_fn`; `body::function` gives it `Expr::Foreign` where an ordinary body would
  be. `mono::instance` then finds its id, so a call or a value of it lowers as for any function.
- `World::stand_ins: BTreeMap<u32, Value>`. `testing.stand_in` checks `target` is
  `Value::Func(Callable::Named(id))` with `prog.funcs[id].body` an `Expr::Foreign`.
- `Interp::foreign(func, loc)`: the replacement is called through `call_value_out`, with the
  frame's parameter slots as arguments and the `mut` ones by position.
- `Limits::test_steps: u64`; `Sched::steps: u64`. `Interp::enter` counts into `Sched::steps`
  while a test runs (`self.task.is_some()`), else into `Budget` as now. `Stop::Steps(Vec<String>)`
  carries the "who ran" line.
- `FailureKind::Steps` (`"steps"`) and `FailureKind::NoStandIn` (`"no-stand-in"`) in `--json`.

- A foreign call in a constant's initializer is E0263 (SI-6, ruling #317): a static pass over
  the E0260 graph in `types::consts`, and at evaluation through a function value
  (`Interp::in_const`, `FaultKind::Foreign`). A foreign call outside a test's simulation is not
  built in an integration test (`World::integration`, SI-5), which per DOC-SPEC 8 rule 5 calls
  the real function, compiled.

## Errors and recovery

No new diagnostic. Both new stops are test failures, not traps: `isolate` does not catch them
(as SM-11 has it for not-built), and in a task they end the test at once (TK-8).

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| SI-1 | What "fails the test" is for a foreign call with no stand-in | A stop of its own, kind `no-stand-in`, naming the function; not a trap, so `isolate` lets it through |
| SI-2 | A `stand_in` whose target is not a foreign function | The test fails: "`testing.stand_in`: the target is not a foreign function" (DOC-SPEC 13: "replaces a foreign function"). A checker rule would be earlier; candidate for DOC-SPEC 16 |
| SI-3 | Two stand-ins for one function; which world | The later replaces the earlier, for the rest of the test, in every task. A foreign call consults the test's world |
| SI-4 | What the replacement receives | The foreign call's arguments, capabilities included, in order; a `mut` argument gets its final value back |
| SI-5 | A foreign call in an integration test | Not built: it "runs compiled and calls the real function"; a stand-in does not apply |
| SI-6 | A foreign call in a constant | Ruled #317 (a), rev 489: E0263 at the initializer, static on the E0260 graph; through a function value, at evaluation |
| SI-7 | A foreign resource under simulation | Ruled (#309), deferred to #310 |
| SI-8 | A second world (#289) | Ruled TS-R1 (#308 option 3): own files, hosts, env, console, log, stand-ins, `Rand` from `n`; shared clock; no tasks; a call goes to its first capability argument's world |
| TL-13 | How long a test may run (#290) | 1,000,000,000 evaluation steps across all its tasks, never wall time; `[bootstrap.limits] steps` lowers it, for tests and constants alike. The stop is not a trap |
| SM-9 (reworded) | A write at a view's root | `Failed("is a directory")`, for `/` as for a `dir` view's root |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0052-stand-ins` | accepts | a stand-in runs; replaced by a later one; a function literal; a `mut` parameter comes back; a capability argument is passed; the stand-in runs in a task; one registered in a task is seen by the test; a trap in one is an ordinary trap |
| `test/1034-stand-in-failures` | rejects | no stand-in; a target that is not foreign; no stand-in inside `isolate` is not caught; no stand-in in a task ends the test; none outlives its test; an integration test (SI-5) |
| `check/1423-stand-in-type` | rejects | a `with:` of another type than `target` is E0200 (accepting: `check/0016-std-testing`, `test/0052`) |
| `test/0053-step-budget` | accepts | a long loop under a small budget passes; the budget is counted per test (two tests each use most of it) |
| `test/1035-step-budget` | rejects | a spinning test; a spinning task; two tasks that pass the budget together; a spin inside `isolate` is not caught; `--json` kinds `steps` and `no-stand-in` (`cli.rs`) |
| `test/0054-sim-fs-edges` | accepts | the #163 branches that still exist: a directory rename moves its tree; one into its own subtree (`Denied`); onto a file (`Exists`); `list` of the root, of a view's root and around `a-1`, `a.txt`, `a0`; `list` of a file; `create`/`make_dir` under a missing parent; `create` through `read_only`; `modified` after the clock moved; RFC 3339 `t`/space/`z`/offset forms; writes at `/`, at a view's root and at `a/..`, and the order of checks there |
| `test/1036-sim-got-lines` | rejects | blessed `got:` lines for a `Timed`, a `Trap`'s debug text, `Env.get`, `rand.Seeded.float`, `Rand.bytes` |
| `check/0180-foreign-constants`, `check/1440-foreign-constant`, `check/1441-foreign-constant-value` | accepts / rejects | E0263: direct, nested, an untaken branch, an interface bound, a reader gets nothing; a function value at evaluation |
| `test/0055-second-world` | accepts (`--explore 3`) | own files; a writer publishes in its world; `Rand` from `n` alone, equal for equal seeds, a fixed draw under `--explore`; shared clock; own console, env and log; own hosts; `within` stays in it; stand-ins per world by first capability |
| `test/1037-second-world-failures` | rejects | `group`, `task.each`, `http.serve` in it (`misuse`); the test world's stand-in is not seen by a call on its capability; a wrong draw |

Covered already, or gone, from #163's list: `File.read_line` on non-UTF-8 (`1018`'s
`a_line_that_is_not_text`), `File.close` in a cancelled scope and two handles on one file (the
handles became stream readers and writers: SM-10 withdrawn, ST-13; `0024`, `1018`), `isolate`
passing on a test failure (`1008`'s `not_built_inside_isolate_is_not_caught`, and SI-1's case).

## Review

- spec-reviewer (design, 49c68da): fix-then-ship. 2 MAJOR fixed (SI-5 integration tests, SI-6
  constants); MINORs fixed: TL-4/TL-7/TL-9 rows, `a.txt` pinned, root check order pinned,
  `create` through `read_only`, E0200 case, task and trap stand-ins, budget margin. The
  foreign-resource stand-in question and #160's abandon-action note went to ruling #309 (SI-7);
  #289's two-clock question to ruling #308 (SI-8).
- spec-reviewer (review, 6687efe): fix-then-ship. 2 MAJOR: SI-4's `mut Int` pin replaced by
  `mut Bytes` (E0901 allows only that); E0900/E0901 gap deferred to #315. MINORs: capability
  parameters ruling #316, constants ruling #317, SI-2 kind moved to `misuse`, TL-13 says per
  run, a foreign `with:` noted in SI-4.
- rust-reviewer (review, 6687efe): ship. MINORs fixed (field order, a redundant check, the
  integration flag passed in).
- spec-reviewer (review round 2, ee83c3a): fix-then-ship. 3 MAJOR, pins only, fixed: a no-capability
  foreign call inside a second world's scope uses the test's world (0055, 1037), `net.serve`
  refused (1037), `--json` kind `misuse` (`cli.rs`).
- rust-reviewer (review round 2, ee83c3a): ship.
- Ruling #317 (rev 489) built after round 2: E0263 (`types/consts.rs`, `consts_eval.rs`,
  `codes.rs`); 1034 drops its constant.
