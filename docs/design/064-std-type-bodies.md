# 064: std type bodies, std interfaces and resources in Option

**Implements:** DOC-SPEC 4 (record, sum, newtype; "no derived `Ord` or `Show`"), 3 ("every
error type … implements `Show`"), 6 (type arguments: a resource in `Option`/`Result` "can only be
matched or propagated with `?`"), 8 ("Purity"), 9 (`find_cause`), 12 (refinements), 13
("Platform.", "Randomness.", the listings of `std.fs`, `std.http`, `std.env`, `std.net`,
`std.proc`, `std.json`, `std.stream`, `std.task`, `std.c`). **Pitfalls:** IMP-23, W-14.
**Picks up:** #149 (STD-1c, SL-19), #162 (SM-D2), #180 (SL-21), #99 (STD-3).
**Status:** built

## Scope

1. **Std type bodies (#149).** The typed shapes design 038 built for codecs (`StdShape`) become
   the checker's model of std records, newtypes and sums:
   - fields: `entry.size` is `Natural`, `resp.status` is `http.Status`, `p.os` is `env.Os`,
     `s.value` is `UInt64` for `s: c.Size`;
   - constructors: `fs.NotFound(p)`, `env.Platform(os: …, arch: …)`, `c.Size(n)`, `env.Linux`
     are typed like a package's (labels, arity and field types: E0200; a constructor of two or
     more fields as a value: E0199 with the lambda fix);
   - patterns: `fs.NotFound(p) =>` binds `p: String`; `env.Linux =>` has type `env.Os`;
     refutability (E0109) and unreachable arms (E0108) follow;
   - exhaustiveness: a `match` on `env.Os`, `env.Arch`, `fs.Error`, `json.Value`, … lists its
     variants, so `match os { env.Linux => 1 }` is E0107 and its fix names `env.MacOs` and
     `env.Windows` (STB-4);
   - a refined field is checked where a value enters it (E0700, the existing constructor-field
     path; `infer/interval.rs` is untouched);
   - `find_cause` walks a std error's payloads (E0350 when the cause cannot occur);
   - an unknown member of a std type with a body (`e.sizee`) is E0199 (STB-1).
2. **Std interfaces (#162, #180).** A std type that is not a refinement implements a prelude or
   std interface only when its listing has an `impl` line for it, or the interface is `Show`
   and the type is a std error type (STB-2). Otherwise the answer is `No`, not `Unknown`. A std
   refinement has its base's, as a package one does. `Data` and `Json` still come from contents.
   A package's own interface on a std type is answered by the package's impls (SL-24).
3. **E0250 reason (#180).** `s == s` on a `rand.Secure` and `io == io` name the capability.
4. **A resource in `Option` or `Result` (#99).** A method call on an `Option` or `Result` that
   holds a resource directly is E0422 (STB-3). This is the one route by which an impure function
   could reach a std function that decides how often to call it (`o.map(fn(r) { … })`); every
   other route is closed by its own rule (E0440, E0441, E0421, E0422 at a collection, E0200), so
   no purity check of its own is built. Ruled (#307, rev 486): option (a).

Not in scope: running anything new. Lowering already builds std constructors and reads std
fields by name (design 037), and matches std patterns by constructor name.

## Design

**`Env::std_ctor(module, name) -> Option<Ctor>`** (`types/env.rs`), from
`StdSigs::ctor_owner` (the sum whose variant `name` is, or the record or newtype of that name)
and `StdSigs::shape`. The owner is `Ty::Named(Def::Std(m, t), [])`; std types with a body take
no type parameters. A unit test checks every `std_lib::MODULES` constructor resolves with its
listed arity.

**Wiring.** `Env::fields` and `Env::payloads` read std shapes, so field access, `is_data`,
`holds_*`, `find_cause` and codecs share one model. The qualified upper member on
`Target::Std` types through `ctor_value`, which keeps the `std_ctors` fact for lowering and
records `facts.ctors` only for a non-std owner. `pattern_ctor` and `ctor_count` (`pattern.rs`)
and `list_variants`, `variant_fields` and `variant_name` (`exhaust.rs`) gain `Def::Std` arms.

**Members.** `StdSigs::sealed` holds every std type that is not a refinement.

**Interfaces** (`bounds.rs`). For a non-refinement `Def::Std` type and a prelude or std
interface: a listed impl or `Show` on `std_sigs::std_error` is `Yes`, anything else `No`.
Lowering's `Show` builtin reads the same `std_error`.

**Resources in `Option`/`Result`** (`infer/wrapped.rs`). `std_call` records each std method
call whose owner is `Option` or `Result`; after the file, a receiver that holds a resource
directly (itself, or through `Option`, `Result` or a tuple) is E0422 at the callee. A resource
deeper inside another type is that type's E0422 already (FL-5).

## Errors and recovery

- E0200, E0199, E0107, E0108, E0109, E0700, E0350 through existing paths, now reached by std
  bodies. A failed std constructor call keeps its owner type (SL-12).
- E0240/E0200 for interfaces and operators a std type lacks.
- E0250: reworded reason for a second-class operand.
- E0422 (STB-3): one per call, at the callee. A holder that is also never finished keeps its
  E0500: a second cause.

Cases whose behaviour changed: `check/1090` and `check/1197` (E0250 reason), `check/1100` (a
std field tail is typed), `check/1230` (E0422 beside E0500 for `o.is_some()`, `r.is_ok()`),
`check/1060` and `check/1125` (their "unknown value" fixtures move from `http.Response`
members, now typed, to `std.sql`, still open), and the `test/` cases in STB-5.

## Spec gaps (decisions STB-1 to STB-5)

1. **STB-1 Members of a std type with a body.** Its fields and its listing; anything else E0199.
2. **STB-2 Interfaces of std types.** Listed impls plus `Show` on error types; a refinement has
   its base's. Supersedes SL-21's "Other std types answer Unknown".
3. **STB-3 Purity of a function given to std.** No code in the spec, and DOC-SPEC 8's two
   sentences overlap for `map`. Built as DOC-SPEC 6's E0422 on a method call on a
   resource-holding `Option`/`Result`. Ruled (#307, rev 486 §8): as built.
4. **STB-4 Qualified std variants in a fix.**
5. **STB-5 Fixtures that needed an unchecked std body** leave their `test/` cases.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0190-std-bodies-typed` | accepts | fields, constructors (labelled, positional, newtype, bare variant, as a function value), patterns, exhaustive `match` on `env.Os`/`env.Platform`/`fs.Error`/`json.Value`, an irrefutable newtype `let`, `==` on std data, `e.show()`, `find_cause` through `stream.Error`, a refined field shown and in a `Set` |
| `check/1461-std-bodies-mismatch` | rejects | E0200 on a field's type, a constructor's label, arity and field type, a pattern's field |
| `check/1462-std-match-not-exhaustive` | rejects | E0107 on `env.Os`, `env.Arch`, `fs.Error`, with the qualified fix |
| `check/1463-std-body-unknown-member` | rejects | E0199 on `e.sizee`, `p.cpu` |
| `check/1470-std-body-rules` | rejects | E0199 (constructor as a value), E0109, E0108, E0700, E0350 |
| `check/0191-std-show-errors` | accepts | `Show` on every std error type, a union of them in `main`, `Duration` |
| `check/1465-std-no-show` | rejects | E0240 on `env.Os`, `fs.Entry`, `env.Platform`, `json.Value`, `rand.Seeded`, `rand.Secure` |
| `check/1466-std-no-ord` | rejects | `<` and `+` on std types, `sort` and `Set.from` needing `Ord` |
| `check/0192-std-package-iface` | accepts | a package interface implemented for `env.Os` (SL-24 kept) |
| `check/1197-std-rand-not-data` | rejects | E0250 reason names the capability |
| `check/0193-std-pure-args` | accepts | `task.each` with an `Io` handler; `o.map` over `Option<Int>`; a resource matched out of `Option` |
| `check/1469-std-wrapped-resource` | rejects | E0422 on `map` with a lambda and a named function, `is_ok`, `is_some`; `Option<List<R>>` reported once, at `List`; the other routes (E0440, E0441, E0422, E0200) once each |

## Review

- spec-reviewer (design, 1c42d23): fix-then-ship — 6 MAJOR fixed before code review: std
  refinements defer to their base; STB-3 rebuilt as DOC-SPEC 6's E0422 at the call (no double
  report beside a `fold` type argument); constructor-as-value, E0109, E0108, E0700, E0350,
  `==`, `.show()` and `.value` cases added; superseded decision rows marked; 3 MINOR fixed (note
  row for 0192, missing error types in 0191, `Set.from` and `+` in 1466)
- spec-reviewer (review, e603a02): ship — 4 MINOR fixed (main's `Show` advice wraps a std type,
  SM-6 and JS-15 pins, RT-8 fixture moved to `std.sql`, STB-5 records SM-11's stop unreachable)
- rust-reviewer (review, e603a02): ship — 3 MINOR fixed (`StdShape::ctor_fields` shared, two-way
  constructor and no-type-parameter test, no record for a receiver that holds no resource);
  3 MINOR deferred (#312), the wall-clock test deferred (#313)
