# 028: Interpreter core and `agl test`

**Implements:** DOC-SPEC (rev 297) 15 (Pipeline, build step 3, Interpreter, Conformance suite),
the run-time semantics of the core of 4 (values, overflow, equality), 5 (calls, modes,
constants), 7 (statements, expressions, patterns, `?`) and 9 (traps, as test failures); 12
("Tests": the test-function predicate, `t.equal`, `t.not_equal`, `t.check`, `t.fail`); 14
(`agl test`, exit status). Records 021 (run-time `return`), 022 (TS-6), 023 (spec modules).
**Pitfalls:** INV-5, INV-6, INV-7, INV-10. **Issues:** #93, #36 (step 3 part). **Status:** built

## Scope

| In | Out (owner) |
| --- | --- |
| A typed intermediate form (IR), lowered from a package that checks clean | |
| A tree-walking interpreter: Int (all eight widths), Float, Float32, Bool, String literals, `()`, tuples, list literals; `let`, `var`, assignment to a place; `if`, `match`, blocks; `while`, `while let Some`, `for` over a range or a `List`, `break`, `continue`; `guard let`; calls of package functions, inherent methods and associated functions, `return`; record, newtype and sum constructors, field reads; `?` on `Result` and `Option`; `mut` arguments and `mut self`; module and `impl` constants; `assert` and `todo` | String, List, Map, Set, Option and Result methods, f-strings, `Show`, full `string.debug` (#94) |
| Operators on built-in types: `+ - * / %`, unary `-` and `!`, `&& \|\|` (short-circuit), `== !=` (structural, every `Data` value), `< <= > >=` on integers, floats and strings | Operators and comparisons on package types through `impl Add`/`Ord`, interface dispatch, closures, `Seq`, `find_cause`, `is` patterns (#95) |
| Every trap a pure core program can hit ends its test as a failure with a message: `Overflow` at the operand's width (`+ - *`, negation, unsigned below zero, `MIN / -1`), `Todo`, `Assertion`, a run-away call depth (`StackOverflow`) | The trap report format, the heap limit, the exact limits, the `Trap` value (#96); return traces in a failed test's report (new deferred issue) |
| An integer divisor of zero, which E0710 should have rejected, fails the test as not built yet (IN-7) | E0710 and the interval rules (step 6, new deferred issue) |
| `agl test [filter]`: finds the tests (TS-6), runs each, prints a line per test, failure details and a summary; exit 0 or 1 | The test cache, `--all`, `--seed`, `--explore`, `--copies` (step 8); `--integration` and `t.system()` (step 5) |
| `t.equal`, `t.not_equal`, `t.check`, `t.fail`; a test fails on a failed check, a fault, or an `Err` result | `t.io`, `t.simulated` (step 5); `t.forall`, generators, shrinking, E0830, laws (step 6, new deferred issue); fenced `///` examples (#37) |
| A conformance case kind `conformance/test/` | `run/` cases (step 5, they need a seeded `Io`) |

Everything outside the left column that a body can contain lowers to an **unsupported** node
that fails the test, when reached, with `not built yet in the bootstrap interpreter: <what>
(#n)`. Nothing is skipped silently. This covers contracts too: calling a function that has a
`requires` or `ensures` clause fails the test (step 6 builds contract checks), rather than
running it unchecked and passing.

## Design

**Crates.** Three, so the later Rust emitter reads the IR without the checker:

- `agl-ir` (new): data types only, no dependencies. `Program { types, funcs, consts, tests }`.
  `Func { name, file, span, params: Vec<Mode>, slots: u32, contract: bool, body: Expr }`.
  `Expr` is a tree: `Int(i128, IntTy)`, `Float(f64, FloatTy)`, `Bool`, `Str`, `Unit`, `Local(slot)`,
  `Const(id)`, `Call { func, args }` (a method call's receiver is its first argument),
  `Construct { ty, variant, fields }`, `Field(base, name)`, `Tuple`, `List`, `Unary`, `Binary`,
  `And`, `Or`, `If`, `Match`, `Block(stmts, tail)`, `Return`, `Break`, `Continue`, `Try`, `Todo`,
  `Test { op, args }`, `Unsupported { what, span }`. An argument is a value or a `mut` place
  (`slot` plus field names). `Pat` is `Wild`, `Bind(slot)`, `Int`, `Str`, `Bool`, `Range`, `Unit`,
  `Tuple`, `Ctor { variant, fields: Vec<(name, Pat)> }`. Every node that can fail carries a span.
  Types appear where the interpreter needs them: the width of each integer and float literal,
  the declared identity of each constructed value. `TypeInfo { name (qualified), shape: Record
  | Newtype | Sum(variants) }`; `Option`, `Result` and `Ordering` are entries like any other.
- `agl-check` gains `pub fn lower_package(src) -> (Report, Option<Program>)`, shaped like
  `api_package`: the program is `Some` only when the report has no diagnostic and no internal
  error. Lowering lives in `agl-check/src/lower/` because what it reads is crate-private.
- `agl-interp` (new, depends on `agl-ir` only): the interpreter, the test runner and the text
  report. `agl` (the CLI) reads the package, calls `lower_package`, then `agl_interp::run_tests`.

**What lowering reads.** The syntax tree; `scope::Resolved` (`locals` and `binds` give each
local its binding, and each function numbers its bindings into slots); and a new side table the
type pass fills, `Typed::facts`, per file:

- `items: node → Item`, recorded in `item_value` (a function or constant named, plain or
  through an import);
- `ctors: node → (type, variant, field names)`, recorded in `ctor_value`;
- `members: node → Member`, recorded in `value_member` and the type-path branch of
  `field_expr`: `Method(Item)`, `Const(Item)`, `Field`, `Test(name)`, or `Other` (an interface,
  bound, std or ambiguous member);
- `lits: node → Ty`, each integer and float literal's type variable, settled with `tab.settle`
  after the whole file is walked (a literal takes its default at the end of its statement).

A node with no fact lowers to `Unsupported`, so a gap in the recording fails a test with a
message and never runs the wrong code. AGL has no shadowing (E0160), so a pattern's
constructor is matched by its variant name against a value the checker has already typed, and
fields are read by name; neither needs a fact.

**Values.** `enum Value { Unit, Bool, Int(i128, IntTy), Float(f64, FloatTy), Str(Rc<str>),
Tuple(Rc<[Value]>), List(Rc<Vec<Value>>), Data(Rc<DataValue>), Test }`, where `DataValue {
ty, variant, fields }`. Values are acyclic trees (INV-6). Copies are `Rc` clones; a write goes
through `Rc::make_mut`, so `var c = a; c.n = 1` leaves `a` as it was. `==` is structural; floats
compare by the §4 total order (NaN equals NaN, `-0.0 == 0.0`). Integer arithmetic is checked
against the range of the operands' type; Float32 results are rounded to binary32.

**Calls and modes.** Arguments are evaluated left to right after the receiver (§7). A `mut`
argument is copy-in, copy-out: the callee's final value of the parameter is written back to
the caller's place whenever the call returns, by its end, `return` or `?`, whether the result
is `Ok` or `Err`. Only a failure skips it, and that ends the test. INV-5 (no aliasing of
mutable state) makes this equal to passing by reference. `mut self` is the same, through the
receiver's place.

**Numbers.** An integer is an `i128` with its type; every operation is a checked `i128`
operation followed by a range check against the type, so nothing overflows in Rust
(`UInt64.max * UInt64.max` is a checked-multiply `None`, an `Overflow`). `/` and `%` truncate
toward zero, so `-7 / 2 == -3` and `-7 % 2 == -1` (§12's `%` interval agrees); `MIN % -1` is 0.
A `for` over a range counts in `i128`, so `for i in MAX - 1..=MAX` runs twice. Float32 literals
are parsed as binary32 directly, never through binary64, and every Float32 result is rounded
to binary32. Comparison and `==` on floats use §4's total order through one function: every NaN
is one value, equal to itself and above every number (`nan > 1.0`, `-nan == nan`), and
`-0.0 == 0.0`, so `-0.0 < 0.0` is false (IN-9). Refinements are not enforced at run time (E0700
is not built); a refined literal takes its base type's width.

**Frames and control.** The interpreter keeps an explicit frame stack, `Vec<Frame>`, each with
its slots; evaluation of one frame recurses over the IR tree. Control leaves an expression as
`Err(Flow)`: `Return(Value)`, `Break`, `Continue`, `Fail(Failure)`, where `Failure` is a fault,
`t.fail`, or an unsupported node. `Fail` unwinds to the test boundary; the next test starts on
an empty stack. Step 5 needs a task to suspend mid-call; that slice either makes the evaluator
small-step or runs a task on a host thread, and this design does not decide it.

**Stack safety.** The checker accepts 20,000-term operator chains and 2,000-deep `else if`
chains, and AGL code may recurse without bound. Lowering and running happen on one spawned
thread with a 1 GiB stack (reserved, not committed). Both count their recursion: lowering past
100,000 levels gives an unsupported node; running past 100,000 nested evaluations or 10,000
calls is a fault, `StackOverflow`. Rust tests pin a 20,000-term chain that runs and a run-away
recursion that fails its test cleanly.

**The runner.** A test is a function of a test file (`FileKind::UnitTest` or `Spec`) that is
top-level, not `pub`, has no type parameters, exactly one positional parameter of type `Test`
and no labeled one, and returns `()` or a `Result<(), E>` (TS-6). Lowering decides this from
the checked signature and lists the tests in path order, then source order. Integration test
files are not run. Each test gets a fresh `TestState` (failures so far); `t` is a handle to it,
so a helper that takes `t` reports into the same test. A failed `t.equal`, `t.not_equal` or
`t.check` records a failure and the test goes on; `t.fail`, a fault or an unsupported node ends
it; an `Err` result fails it.

**Constants** (IN-8). Evaluated on first use and kept. A constant whose evaluation fails is
not kept, so every test that reads it fails the same way, and one that needs its own value
fails with `the constant x needs its own value`, never a stack overflow. §5 says constants are
evaluated at compile time but gives no code for one that traps or is cyclic: a ruling issue.

**Output** (stdout; deterministic, no timings):

```
ok    app.quotes.total_adds_lines
FAIL  app.quotes.total_is_wrong
      src/quotes/quote_test.agl:7:3: t.equal: the values differ
        got:  Cart(items: [1, 2], owner: "ann")
        want: Cart(items: [1], owner: "ann")

2 tests: 1 passed, 1 failed
```

Values print in `string.debug`'s literal syntax (§13): strings quoted with the §1 escapes
(`\"`, `\\`, `\n`, `\t`, `\r`, `\{`, `\}`; any other control character as `\u{HEX}`; other
text as written), a record or a variant with fields as `Name(field: value)`, one field as
`Name(value)`, a variant with none as `Name`, a tuple `(a, b)`, a list `[a, b]`. Type and
variant names are unqualified. Floats print as the shortest text that reads back at their
type, with a dot always before any exponent, and an exponent only outside 1e-5 to 1e17 (`12.0`, `1.0e300`); NaN and the infinities, which
have no literal, print as `NaN`, `inf` and `-inf` (IN-10). An `Err` a test returns prints the
same way: `returned Err("not a number")`. #94 reuses this printer for `string.debug`. A package that does not check prints its diagnostics as `agl
check` does and runs nothing. Exit status (§14): 0 when every test passed (zero tests
included), 1 on any failure or diagnostic, 2 on a usage or internal error.

**CLI.** `agl test [filter]` (§14) runs in the package of the current directory; `filter` keeps
the tests whose qualified name contains it (IN-5). `--json`, `--all`, `--seed`, `--explore`,
`--integration` and `--copies` exit 2 with "not built yet" until their slices land.

## Errors and recovery

No new diagnostic codes. A package with any diagnostic is not lowered. Lowering is total: what
it cannot lower becomes an unsupported node. Running is total: every fault is a `Failure` for
its test, never a Rust panic, and the other tests still run. Internal errors (a lowering
invariant broken) report on stderr with exit 2.

## Spec gaps

- **IN-1** Where lowering lives and what the IR holds (§15 says only "typed, desugared"): above.
- **IN-2** The case form: `conformance/test/XNNN-name/` holds a package and `expected.txt`, the
  exact stdout of `agl test` run in the case directory; the first line of `expected.txt` is
  not special. The exit status is `status` (one number). Accepting cases (0NNN) exit 0.
- **IN-3** The `agl test` output format and its determinism (no timings or allocation counts,
  which §12 asks every result to report: step 8 with the cache).
- **IN-4** TS-12's question: a test-shaped function in any `spec/` file that is not an
  integration file runs, not only in `*.spec.agl`. §12 calls them "the same form".
- **IN-5** Spec vs brief: §14 gives `agl test [filter]`; the package is the current directory,
  and the filter is a substring of the qualified name `module.function`. Tests run in path
  order, then source order.
- **IN-6** Contracts are not checked yet, so calling a contracted function fails the test.
- **IN-7** §9's trap list is complete and a zero divisor "does not compile" (E0710), which is
  not built. Until it is, a zero integer divisor fails the test as `not built yet: E0710`; no
  conformance case pins it, since E0710 will reject such a program. Float division by zero
  gives an infinity (§4).
- **IN-8** Constants: evaluated on first use, a failure not kept, a cycle reported by name.
  The spec has no code for a cyclic or trapping constant: ruling issue.
- **IN-9** Every NaN is one value under §4's total order, whatever its sign or payload.
- **IN-10** The debug printer's choices above (unqualified names, escapes, `NaN`/`inf`, the dot
  before an exponent). #94 may refine them with `string.debug`.
- **IN-11** `/` and `%` on integers truncate toward zero; the spec does not say.
- **IN-12** A test that returns `Err` reports the value, with no return trace yet (#104).

Issues opened: #102 (the step 6 part of #36), #103 (E0710, IN-7), #104 (return traces), #105
(ruling, IN-8).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0001-core-language` | accepts | literals of each width, `let`/`var`, assignment through fields, value semantics of copies, `if`, `match` on sums, literals, ranges (overlapping arms tried in order), tuples, `()`, nested patterns; `while`, `while let` (re-evaluated each pass), `for` over a range (up to `Int`'s maximum) and a list (the value it had when the loop began), `break`, `continue`, `guard let`; recursion; methods, `mut self`, `mut` arguments written back on `Err` and `?`; associated functions and constants; `?` in a `Result` test; `false && x` skips `x`; `==` and `<` on records, sums, lists, floats (NaN, `-nan`, `-0.0`, `x / 0.0`); truncating `/` and `%`, `MIN % -1` |
| `test/0002-test-discovery` | accepts | TS-6: tests in `src/*_test.agl`, in a submodule, in `spec/*.spec.agl` and a plain `spec/` file (IN-4); helpers that take `t`; near misses not run (`pub`, generic, two parameters, a labeled `Test`, an `Int` result); an integration file not run |
| `test/1001-failed-checks` | rejects | `t.equal` mismatch with both values printed (record, sum, string, float, list), two failures in one test (it continues), `t.not_equal`, `t.check` with its reason, `t.fail` stops, an `Err` result, a failure from a helper |
| `test/1002-faults` | rejects | `Overflow` on `Int` `*`, `Int8` `-`, `UInt8` below zero, negating `MIN`, `MIN / -1`, `UInt64.max * UInt64.max`; `todo`; `assert false`; run-away recursion; the receiver and arguments evaluated left to right (the first fault wins); a cyclic constant; the tests after each still run |
| `test/1003-not-built-yet` | rejects | a closure, an f-string, a std method, `t.forall`, `t.io`, a contracted function: each fails with its message |
| `test/1004-package-does-not-check` | rejects | diagnostics printed, no test runs, status 1 |
| `cli.rs` | both | the filter; no `agl.toml`; zero tests; the flags not built yet exit 2 |

## Review

- spec-reviewer (design, eb0d843): fix-then-ship. 6 MAJOR folded in before code: a zero
  divisor is not a seventh trap (IN-7, E0710 deferred); return traces deferred; constants that
  fail or cycle (IN-8, ruling); checked `i128` and the missing overflow cases; the float total
  order for `<` and every NaN (IN-9); §7 order, short-circuit, loop and write-back cases.
  MINORs folded in: binary32 literals, printer choices (IN-10), the CLI flags, #37, refinements.
