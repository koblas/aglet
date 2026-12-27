# 956: What a release build leaves out

**Implements:** DOC-SPEC 12 ("Type invariants" rule 5; "Contracts", fourth item), DOC-SPEC 15 ("Memory safety is a property of the runtime", requirement 4). **Pitfalls:** none names it. **Status:** reviewed

## Scope

`agl build --release` drops the run-time checks the spec has it drop, and a plain `agl build` by any `agl` checks its counts. Ends the interims of MS-10, TI-12 and BK-140. No syntax, no diagnostic, no change to `agl check`, `agl run` or `agl test`.

| Check | `agl run`, `agl test`, plain build | `--release` |
| --- | --- | --- |
| `requires` of a `pub` function, any package | kept | kept |
| `requires` of any other function | kept | dropped |
| `ensures`, with its `old` values | kept | dropped, `pub` or not |
| Invariant of a `pub` record, opaque ones too | kept | kept |
| Invariant of any other record | kept | dropped where it would trap; kept in JSON decoding (RL-2) |
| Refinements, overflow, division, `assert`, `calls` and task limits | kept | kept |
| Counts at each task's end, quarantine | kept (new for an installed `agl`) | dropped |

## Design

**Where checks are dropped.** While lowering, not in the backend: `ir::Contract` does not say whose clause it is, and a clause that is never lowered costs nothing later (its closures, its texts, its `old` slots, the functions only it calls). The lowering context holds a `Checks` value, `All` or `Release`. It comes from `agl build` through `driver::load`, `cache::lower` and both `lower_build` and `lower_build_cached` (the cached one serves packages of 64 KB and up) to `run`.

**Constants are judged on the full program.** `run` evaluates constants on the lowered program (`consts_eval::check`), so a clause missing there would let `--release` accept a constant that `agl check` rejects. Under `Release` it lowers twice: with `All` for the constants, as now, and then the program it returns with `Release`. Diagnostics are the same with and without the flag, except `call-release-todo-forbidden`.

- `lower/body.rs`, `contract`: under `Release` an `ensures` clause is skipped, and so is a `requires` clause unless the function's item is `public`. A method counts as `pub` by its own word. No clause left gives `None`, as for a function without any.
- `lower/body/invariant.rs`: `checks_at`, `checks` and `checked_maker` leave out a record whose type's item is not `public`. `checks_at` must agree with `checks`, or a call is wrapped for nothing.
- `lower/codec.rs`: `Holds` unchanged.

`agl` learns `--release` before it lowers: `build_cmd` passes the level to `lower_root`, whose other callers pass `All`. `refuse_todo` still runs on the report, over the whole package, clauses included: a `todo` in a dropped clause is still in the package's files.

**A dropped check is one no proof rests on.** The checker proves from argument values, refinements and conditions in the code. It takes no fact from a function's own `requires` inside its body, none from `ensures` at a caller, and none from an invariant (TI-1). So nothing it left unchecked depends on a clause (tried in review: a divisor under `requires`, after `ensures`, and from an invariant are all rejected). The facts are the same either way, so the only difference between the two modules is the missing checks. A later slice that does use a clause as a fact (#955) must keep that clause's check in a release: the doc comment on `Checks` says so, and the case `clauses-are-not-facts` fails when one starts to.

**The count check.** `agl_audit` switches two things today: the count ledger with its quarantine, and the runtime's checks of itself (scheduler lists, UTF-8 of made strings). It is split:

| cfg | Turns on | In |
| --- | --- | --- |
| `agl_counts` | both `ledger` modules (`count.rs`), their calls (`sched.rs`: import, field, initializer, `finish`, `ledger`, `check_ledger`, `check_ledgers`; `lib.rs` at exit), and through `ledger::ON` the quarantine that finds a second release | the runtime of plain builds, from every `agl` |
| `agl_audit` | the runtime's checks of itself: the other sites of `sched.rs`, `text.rs`, `chan.rs`, and the one-thread check of `pool.rs` | both runtimes of a debug `agl`, as now |

`agl-llvm/build.rs` compiles the runtime twice, at the same time, each as `libagl_rt.a` in its own folder (the sanitizer's wrapper matches that name): `RUNTIME` with `agl_counts`, `RUNTIME_RELEASE` without. `agl/src/build.rs` picks one by `Level`. The emitted module does not name the ledger, so it stays the same for both, apart from the dropped clauses. `sanitize.sh` passes both cfgs, as its runtime has both today, and `agl-rt/Cargo.toml` lists the new one. An installed `agl` grows by one runtime archive; the PR gives the figure.

## Errors and recovery

None new. A clause that a release dropped does nothing at all: a false one is not reported, one that would trap by itself (overflow in `n * 2 > n`) does not, and its calls take no depth from the `calls` limit. So a program can end in another trap, or in none, where a plain build stops (RL-6).

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| RL-1 | Whose `pub` counts in a dependency or `std` | The declaring item's own word, in every package: the rule names `pub` functions, not the root's |
| RL-2 | Does "drops it for the rest" cover the check in JSON decoding (rule 2: "fails with a decode error") | **Ruling (user, 26 Dec 2026):** no, a release keeps it. Rule 5 says so since rev 934: "The check when `std.json` decodes a value stays for every type." The check answers with an `Err` the program handles, on data from outside; dropping it would let bad input in without a word |
| RL-3 | Is a `pub` record whose fields are `opaque` public | Yes, the type is `pub` |
| RL-4 | Is a `pub` item of a module no other package can reach still public | Yes: the word decides, as for `api.agli` |
| RL-6 | May a dropped clause that would have trapped or run out of `calls` change how a program ends | Yes: a dropped clause is not evaluated |
| RL-5 | What `requires` a closure or a function value of a `pub` function checks | The same as a direct call: the check is in the function |

## Conformance plan

Each is an `agl-run` case, run plain, and in `RELEASE`. A case whose two builds differ needs its own expected files for the release: `release-stdout` means today that the release is refused. It becomes: with `release-status`, what the release build prints and its status when it runs; the three refused cases get their status written down too.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `build-release-private-clauses` | plain traps, release prints on | private `requires`, `ensures` on `pub` and private, `old` whose expression would be costly, all false |
| `build-release-pub-requires` | both trap | `pub` `requires`, called directly, as a method, as a value (extends `1152-build-release-requires-violated`) |
| `build-release-invariants` | plain traps on `Inner(0)`, release does not | private invariant at each kind of site: constructor, update, field store, `mut` return, maker as a value |
| `build-release-pub-invariant` | both trap | `pub` and `opaque` records at a constructor and a store |
| `build-release-private-decode` | both print the decode error | RL-2 |
| `build-release-dependency` | release keeps `pub`, drops private | RL-1 |
| `build-release-clause-traps` | plain traps `Overflow` and `StackOverflow`, release prints | RL-6: `requires n * 2 > n` at the largest `Int`; a true invariant checked at the last allowed call |
| `build-release-constants` | rejected by check, plain and release alike | a constant whose initializer breaks a private `requires`, one that breaks a private invariant |
| `build-release-unreachable-pub` | both trap | RL-4 |
| `check/clauses-are-not-facts` | rejects | `10 / d` under `requires d > 0`, a `Positive` from it, `10 / f(n)` after `ensures result > 0` |
| `build-release-other-checks` | both trap | overflow, `assert`, refinement and division checks stay |

`crates/agl/tests/counts.rs`: each seeded fault is found in a plain build and not in a release. An installed `agl` carries a third combination, counts without audit, which no debug `agl` holds: the test compiles that archive itself with `rustc`, by the function `agl-llvm/build.rs` uses, and its clang wrapper links it in place of the one it is given. Two faults run on it, a missed release and a second one.

Docs in the same PR: `docs/toolchain/build.md`, `docs/language/contracts.md`, `docs/status.md`; decisions MS-10, TI-12 and BK-140 brought up to date, RL-1 to RL-5 added.

## Speed

The gate measures `--release` programs, whose runtime loses nothing it has today (an installed `agl` has no `agl_counts`). Plain builds get slower: design 940 measured none to about 1.5 times on programs that only allocate. The PR gives plain against release for the fourteen.

## Review

- spec-reviewer (design): fix-then-ship. BLOCKER (constants evaluated without their clauses) and 4 MAJOR settled above; 1 MINOR taken
