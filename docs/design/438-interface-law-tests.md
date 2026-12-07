# 438: Interface law tests

**Implements:** DOC-SPEC (rev 510) 6 ("A law is a block that yields `Bool`, with generated
parameters…"; the operator table's prose laws; `Ord`'s two laws as section 6 declares it) and 12
("Every interface law runs against every implementation, with generated values"). **Issue:** #438
(TS-O1d). **Pitfalls:** INV-5, INV-7. **Builds on:** `427-contract-tests-and-generators.md`
(contract tests, TG-1 to TG-6), `037-doc-examples-and-forall.md` (TS-21). **Status:** built

## Scope

1. **Written laws.** Each `law` block of a package interface runs once per qualifying `impl` of
   that interface (below), as a generated test: `Self` and the interface's type parameters
   replaced by the impl's type and type arguments.
2. **Built-in laws** on the prelude operator interfaces, for qualifying impls whose type is
   `Data`: `Add` associative and commutative, `Sub` `a.add(b).sub(b) == a` (only when the type
   also implements `Add`), `Mul` associative, and `Ord`'s `antisymmetric` and `transitive`
   exactly as section 6 writes them. `Show` has none. `Eq`/`Hash` are not spec interfaces.
   Built-in implementations (`Int`, `Float`, `String`, …) are never tested (`Float` `+` is not
   associative; the spec states the laws for implementers).

No compile-time diagnostic changes. E0830 does not apply: a law has no `requires`.

## Design

### Which impls (crate `agl-check`, new `lower/laws.rs`)

A (law, impl) pair gets a test when both hold: the `impl I for T` is declared in a shipped or
unit-test file of the package (not an integration or spec file, not std, not a synthetic
doc-example unit); the impl has no type parameters (its `Self` and interface arguments are
concrete). Laws of a std interface: none exist; laws of a dependency's interface are not run
(LT-1).

A pair whose law parameter types, after substitution, are not all `Data` still gets its test,
and the test **fails as not built**: `law test: `<T>` has no generator: a law runs with
generated values`, as TG-1 fails a parameter no generator reaches. A written law is never
silently exempt (DOC-SPEC 12, "every implementation"). Built-in laws are different: section 6
checks them only on `Data` implementing types, so a non-`Data` type gets no built-in law test.

### Lowering a written law

A `LawDecl` is lowered like a generic function whose type parameters are the interface's plus
`Self`: `mono::instance(cx, unit, law_node, pairs)` with `pairs = [(iface param i, iface_args[i])
…, (Self, T)]`, where `Self` is the `ParamId` `iface_member` builds (`owner` = interface node,
`index = usize::MAX`). This needs: law nodes entered in `ids.generic` and `ids.names` (name
`<iface>.<law>`); `body::function` accepting a `LawDecl` (a `ParamList` and a block, result
`Bool`); and the law body's method calls on `Self` recorded as `Dispatch` by `infer`, so
`dispatch_call` resolves them for the concrete `T`. The builder verifies the last; if `infer`
records no dispatch there, it records one the way a bound type parameter's call does.

### Lowering a built-in law

Built directly as an `ir::Func` in `laws.rs` (no synthetic source), its parameters `a`, `b`
(`c`), each method call through `mono::resolve(cx, &Def::Prelude(I), m, &T)`, `==` the
structural equality the interpreter already uses for `Data`. Law names: `Add.associative`,
`Add.commutative`, `Sub.inverse`, `Mul.associative`, `Ord.antisymmetric`, `Ord.transitive`.

**When.** `laws::law_tests` runs in `lower/mod.rs` **before** the mono queue is drained
(`mod.rs:135`): `mono::instance` and `mono::resolve` (through `through_impl`) both queue
instances, and only the drain lowers them. Contract tests stay where they are.

### IR (crate `agl-ir`)

`ContractTest` gains `kind: TestKind { Contract, Law }`; law tests go in a new
`Program.law_tests: Vec<ContractTest>` (`requires` is never evaluated for a law: its function
has none). Name: `<module>.<Type>.<Iface>.<law>.law` (`app.Version.Ord.antisymmetric.law`),
module and type as TG-4 forms them; `args` the tuple codec of the law's parameters; `loc` the
interface name in the impl header (a built-in law has no source of its own). Order: unit order
of the impl, then source order of impls, then the interface's law order (built-in: in the order
listed above, within each impl; impls in source order).

### Running them (crate `agl-interp`, `forall.rs`; the runner)

`run_tests_in` runs `prog.tests`, then `prog.contract_tests`, then `prog.law_tests`, under the
same `--filter`, `--seed` and `--explore`, counted in `N tests:`. A law test is a contract test
with every draw accepted: 100 draws (edges and sizes by TS-21 as TG-2 fixes them), each calling
the law function pure. It **fails** when a call yields `false` or traps; shrinking as TS-21
(a candidate passes when it yields `true`). Report: the seed line, the trap if one, then at
`loc`: `law test: false for <args> after <n> shrinks` (or `failed for` after a trap), `<args>`
formed as TG-4's. A generation failure (an unmet `matching` refinement) is TG-5's.

## Errors and recovery

No new diagnostic. A law whose lowering fails becomes a test that fails as not built, never a
panic. Generation and shrinking are bounded as for contract tests.

## Spec gaps

- **LT-1** which impls: every non-generic impl declared in a shipped or unit-test file of the
  package. Not tested: impls in integration and spec files (they run only under other modes);
  generic impls (no concrete `Self` to generate); laws of a dependency's interface; built-in
  implementations (`Int`, `Float`, `String`, …), because the runner tests user `impl`s and the
  compiler's own operators are not an implementation it can fail. Ruling issue.
- **LT-2** a written law whose parameter types, after substitution, are not all `Data` fails
  as not built, never skipped: a law that can never run must stay visible. That a law may take
  a capability or a function parameter at all is a missing check-time rule (DOC-SPEC 8, a law
  is pure; INV-3): `deferred` issue.
- **LT-6** (spec defect, W-2) the operator table states `+` associative and `*` associative for
  `Float`, and section 6 checks prose laws on `Data` implementing types: IEEE `+` is not
  associative, so a `Float`-wrapping record whose `Add` delegates always fails `Add.associative`,
  and an `Int`-wrapping one traps on edge draws (`max + max`). This slice applies the spec as
  written to user impls (a false result and a trap both fail, TG-3) and tests no built-in
  implementation. Ruling issue, with LT-1.
- **LT-3** the built-in law set and names above; `Ord`'s laws are built in because the prelude
  `Ord` is section 6's; `Sub.inverse` runs only when `T` implements `Add` too.
- **LT-4** naming, order, location and the failure lines above; a `false` and a trap both fail.
- **LT-5** supersedes TG-6: interface laws run.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0067-law-tests` | accepts | a written law (`Ord`-like interface with a lawful `Version` impl) passes for two impls, one in a test file; a generic interface's law with the impl's type argument substituted; a built-in `Add`/`Sub`/`Mul`/`Ord` lawful `Data` impl passes all six; skipped (no line): a generic impl, `Add` on a non-`Data` type; |
| `test/1051-law-fails` | rejects | a written law false for one impl, shrunk, with args and seed line; a law that traps (overflow on an edge draw); the passing impl of the same law still passes; a generic interface's law false for its impl's type argument; a law whose parameter is a handle fails as not built; a law over an unmeetable `matching` refinement fails as TG-5's generation failure |
| `test/1052-builtin-law-fails` | rejects | each built-in law fails once, shrunk: an averaging `Add` (commutative, not associative), a keep-left `Add` (not commutative), a non-associative `Mul`, a `cmp` always `Less` (`Ord.antisymmetric`), a non-transitive `Ord`, a lossy `Sub` with `Add` (`Sub.inverse`); a lossy `Sub` without `Add` has no `Sub.inverse` line |
| `test/1053-law-seed-replay` | rejects | under `--seed 5 .law` (a filter) a failing law test prints seed 5 and the same minimal arguments; the source test is filtered out |
| `test/1054-law-explore` | rejects | under `--explore 2 .law` a law test runs with an explored seed and fails, as `test/1050-contract-filter-explore` does for contract tests |

**Existing cases that gain law tests** (impls of `Add`/`Sub`/`Mul`/`Ord` on `Data` types, and
`test/0064-contract-tests`' `never_negative` law): `test/0013`, `0014`, `0022`, `0037`, `0038`,
`0061`, `0064`, `0065`, and rejecting `1007`, `1009`, `1011`, `1041`, `1047`. An accepting case
must stay all-PASS: where an impl is lawless on purpose (`Chaos`, `Hot`, `Boom`, `Loose`, an
`Int`-wrapping `Add` overflowing on edges; `0013`'s `Money.add`, which keeps the left `currency`,
so is not commutative), the builder narrows the type (a refinement range, or
a field that makes it non-`Data` when the case does not need `Data`) without touching what the
case pins. Rejecting cases keep the new FAIL lines only where they show the case's own point;
otherwise the same narrowing. Each change is listed in the builder's report.

**Deferred:** a check-time rule that a law's parameters be `Data` (#466); lowering law tests only for `agl test` (#467). **Ruling:** LT-1, LT-2, LT-6 ruled in #465 (DOC-SPEC rev 519): `Float`-backed types get no associativity test, and a prose-law draw that overflows is discarded (TG-2 bookkeeping; `test/1055-law-draws-overflow`). Generic impls at each used instance and integration-file impls are #468.

## Review

- spec-reviewer (design, efd6041e): fix-then-ship — 4 MAJOR fixed in the note (drain order, a rejecting case per built-in law, LT-2 fails as not built, LT-6 Float defect as a ruling); MINORs folded in (file kinds, `0013` Money, `--explore`/`--filter`, generic-interface and generation-failure rejecting cases)
- spec-reviewer (review, 5a359c78): fix-then-ship — 2 MAJOR (Ord gated as written laws; LT-1 exclusion pinned) and 2 MINOR (distinct names, `--explore` case) fixed in 1bdf4c40
- rust-reviewer (review, 5a359c78): fix-then-ship — 3 MAJOR (name collisions, dangling id past the instance cap, unreachable arms) and 1 MINOR (Ordering by name) fixed in 1bdf4c40; 1 MINOR deferred (#467)
- spec-reviewer (round 2, 1bdf4c40): ship
- rust-reviewer (round 2, 1bdf4c40): ship
- ruling #465 applied in f36c5b4e (LT-6 Float exemption and overflow discard); not re-reviewed
