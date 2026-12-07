# 466: Law parameters are `Data`, law tests at generic instances and in integration files

**Implements:** DOC-SPEC (rev 519) 6 (line 532: "A law's parameters are generated and never
passed…"; "an `impl` for a type that is not is error E0250") and 12 (line 1355: "This covers each
`impl` the package declares, and a generic `impl` at each instance the package uses; built-in
implementations are not tested. A law's parameter types must be `Data` (E0250)."). **Issues:**
#466 (LT-2), #467 (LT-7), #468 (LT-1b); ruling #465. **Builds on:** `438-interface-law-tests.md`.
**Pitfalls:** INV-5, INV-7. **Status:** built

## Scope

1. **E0250 on law parameters (#466).** Checked at definition, never at a test run.
2. **Law tests lowered only for `agl test` (#467).**
3. **Generic impls tested at each used instance; integration-file and spec-file impls tested
   (#468).** Integration-file impls run only under `agl test --integration`.

Not here: laws of a dependency's interface (still not run, LT-1); built-in implementations (never
tested, ruling LT-1.2); the prose-law and `Float` rules (LT-3, LT-6, unchanged).

## Design

### E0250 at the law (crate `agl-check`, where law blocks are typed in `types`)

A law parameter whose type is not `Data` whatever `Self` and the interface's type parameters
become: E0250 at the parameter's type. Test: substitute `Int` for `Self` and every interface
type parameter, then `Env::is_data == Tri::No`. Catches `g: fn(Int) -> Int`, `io: Io`, a
resource, a `Seq`, `fn(T) -> T`. Reported once, at the interface, never per impl.

**Not here: the impl site.** A parameter typed `Self` (or an interface parameter) is `Data` or
not only per impl. Reporting E0250 at each impl whose type makes it non-`Data` would reject every
`impl Ord for` a non-`Data` type and every `impl<T: Ord> Ord for W<T>` without `T: Data`
(`Ord`'s laws take `Self`): about ten accepting cases today (`check/0044-std-ord-no-cycle`,
`check/1130-std-ord-cycle`, `check/0282-bound-call-no-cycle`, `check/1130-operator-impl-on-refinement`,
…). DOC-SPEC 6 asks `Data` of implementing types only when a law compares `Self` with `==`
(GN-10), and GN-18 keeps the prose laws off non-`Data` types; the rev-519 sentence does not say
which site it means. Ruling issue #475 (LT-2b). Until ruled, such a (law, impl) pair keeps
LT-2's behaviour: listed, and fails as not built (`Thunk` in `test/1051-law-fails`).

After E0250 the package is not clean and nothing is lowered. `no_generator` in `laws.rs` stays
for the impl-site cases and for a refinement with no value (`Named.labelled`).

### Test mode (`lower/mod.rs`, `lib.rs`)

`lower::Input` gains `tests: bool` (lower the package for its test run), set to `want == Want::Lower` in `lib.rs::run` (only
`lower_package`, i.e. `agl test`, asks for the program). `program` calls `laws::law_tests` and
reads generic instances only when it is set; a future `agl run` lowering passes `false`. `agl check`'s constant evaluation lowers no law.

### Generic instances (`lower/mono.rs`, `lower/laws.rs`)

- **"Used" means monomorphisation needed the impl at that `Self`** while lowering the package's
  functions, constants and tests. No new hook in dispatch: after the first drain, `laws.rs` reads
  `Mono` through read accessors and collects, as (impl entry, concrete `Self`) pairs:
  (a) each `Mono.instances` key that is a method of a generic impl: its type arguments (in the
  method signature's `tparams` order) substituted into the impl target;
  (b) each `Mono.resolved` key `(iface, member, Self)` whose `env.impl_for(Self, iface)` is a
  generic impl;
  (c) for each `Mono.instances` key, each type parameter's interface bound at its concrete
  argument, through `env.impl_for` (so `need<T: Mark>(W(..))` uses `impl<T> Mark for W<T>` even
  when no method is called, and a laws-only impl is tested).
  Deduplicated. Each pair is for an impl with type parameters (the non-generic ones are tested
  anyway).
- `program` order becomes: lower bodies, **drain**, read the used generic instances, then `laws::law_tests`
  (non-generic impls as before, plus each generic impl at each recorded `Self`), then drain
  again. Uses made only by law bodies do not count, so the set is the package's, and no fixpoint
  is needed.
- A generic impl at `Self = S` is tested like a non-generic impl for `S`: `written` with `S` and
  the interface arguments substituted, built-in laws by `S` (`Data` check, `Float` skip). Name
  per LT-4 with `S` shown (`app.Pair<Int>.Ord.transitive.law`); location the impl header; order:
  by unit and impl source order, a generic impl's instances by shown type name.
- An unused generic impl gets no test.

### Integration and spec files (`laws.rs::tested`, `agl-ir`, `agl-interp`)

`tested` admits `FileKind::Spec` and `FileKind::Integration` (still not synthetic units).
`test/0067-law-tests` has an impl in `spec/live/broken_spec.agl` and one in
`spec/live/broken.integration.agl` whose comments say they get no law tests: they move to the
new rejecting cases (1058, 1057), so 0067 stays an all-pass case.
`ir::ContractTest` gains `integration: bool` (false for contract tests), true for an impl in an
integration file, and for a generic instance whose `Self` mentions a type declared in an
integration file (such a type is usable only there, E0821, so the instance runs only when those
files run). `run_tests_in` skips a law test with `integration && !opts.integration`, as it
does source tests. Spec-file impls run under plain `agl test`, as spec tests do.

## Errors and recovery

Only E0250, at the law's parameter, once per parameter. `law_data`'s impl-site E0250 is
unchanged. No cascade into lowering: E0250 stops it. A law parameter whose type is unresolved
(`is_data` is `Unknown`) or already carries a diagnostic of its own (`t: Test` in a shipped file
is E0800; an integration-only type outside one is E0821) gets no E0250: one root cause.

## Spec gaps

- **LT-2 (amended).** E0250 at the law parameter when no `Self` or interface argument can make
  it `Data`. Whether a `Self`-typed parameter makes every implementing type `Data` (impl-site
  E0250) is a ruling question (LT-2b, #475); until then, LT-2's not-built failure.
- **LT-1 (amended).** "Instance the package uses" = an instance monomorphisation built for a
  method of the impl while lowering the package (tests included); instances reached only from
  law bodies do not count. Bound satisfaction counts, so a laws-only generic impl is used when a
  bound needs it. A use made only from an integration test file of a shipped type counts under
  plain `agl test` (integration bodies are lowered then); an instance whose `Self` mentions an
  integration-file type is integration-only.
- **LT-4 (amended).** A generic instance's tests are named with the instance shown
  (`app.Pair<Int>.Ord.transitive.law`), located at the impl header, ordered after the impl's
  source position by shown `Self`. Spec-file
  impls run under plain `agl test`; DOC-SPEC 12 "each `impl` the package declares" covers them.
- **LT-7.** Law tests are lowered only when a program is wanted for `agl test`.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0094-law-params-data` | accepts | Law params `Self`, interface `T`, `List<T>`, `Option<T>`; impls for a non-`Data` type and at `Z<fn() -> Int>` accepted (impl site not checked) |
| `check/1293-law-param-not-data` | rejects | E0250 at `g: fn(Int) -> Int`, `io: Io`, `s: Seq<Int>` and `f: fn(T) -> T` in law params, once each, none at the interface's two impls; `t: Test` in a shipped file gets E0800 alone; `x: Nope` (unknown type) gets its name error alone |
| `test/0068-generic-impl-laws` | accepts | Generic impl used at two `Self`s: one test each, named by instance; laws-only generic impl used only through a bound is tested; an unused generic impl and an instance reached only from a law body get none; `impl<T: Add> Add for V<T>` at `V<Int>` and `V<Float>` (associative skipped at `V<Float>`); a spec-file impl's law runs |
| `test/1056-generic-impl-law-fails` | rejects | A generic impl's law false at one used instance only; a laws-only generic impl's false law through a bound; a written law at a non-`Data` instance `Z<fn() -> Int>` fails as not built |
| `test/0069-integration-impl-laws` | accepts | Integration-file impl whose law is false, and a shipped generic impl used at an integration-file type with a false law: neither runs without `--integration`, all pass |
| `test/1057-integration-impl-law-fails` | rejects | Same package under `--integration`: both fail |
| `test/1058-spec-impl-law-fails` | rejects | Spec-file impl's law fails under plain `agl test` (from 0067's `broken_spec.agl`) |
| `test/1051-law-fails` | rejects (changed) | `Apply.steady` moves out (now E0250, `check/1293`); `Thunk` stays, not built |
| `test/0067-law-tests` | accepts (changed) | Its spec and integration impls move to 1058 and 1057 |

#467 has no observable rule: a unit test in `lower` checks that `laws: false` lowers no law test.

## Review

- spec-reviewer (design, a846e208): fix-then-ship — 4 MAJOR fixed in 6bf071ed (used = bound satisfaction too; one diagnostic when the parameter's type has its own error; integration-type instances; missing cases); 2 MINOR: LT-4 amendment recorded, split declined (the three issues share `laws.rs` and one case set)
- spec-reviewer (review, 9477b7e3): fix-then-ship — 3 MAJOR fixed (transitive bounds in 4895d2eb, decisions LT-1b/LT-2b/LT-4b/LT-7 recorded, integration-only use pinned in 4895d2eb); 2 MINOR: interface-argument not-built case added in 4895d2eb, nested `(Int, Nope, fn() -> Int)` giving E0199 alone accepted
- rust-reviewer (review, 9477b7e3): fix-then-ship — 4 MAJOR fixed in 4895d2eb (dead `resolved_keys` loop and root fallback removed, union/tuple/fn integration arms and two-parameter generic interface pinned); 2 MINOR fixed in 4895d2eb (instance pairs kept in `Mono`, `add` doc)
