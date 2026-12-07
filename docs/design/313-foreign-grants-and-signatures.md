# 313: foreign grants and foreign signatures

**Implements:** DOC-SPEC 8 ("Simulation and the real world" bullet 3, "Foreign functions" rules
1, 2 (ruled in #360, rev 500) and 4, the signature table), DOC-SPEC 14 (manifest `[grants]`). **Issues:** #315 (SI-D1),
#313 (TS-D1). **Pitfalls:** INV-11 (no silent bypass of a guarantee). **Status:** built

## Scope

- **E0900.** A package declares a `foreign fn` or a `foreign resource type` and its manifest's
  `[grants] foreign` does not list the package's own name.
- **E0901.** A parameter or the result of a `foreign fn` has a type outside the signature table
  of DOC-SPEC 8, or a modifier (`mut`, `take`) the table does not allow on it.
- **#313.** `union_method_calls_check_in_linear_time` asserts on a deterministic work counter
  instead of wall-clock time.

Out of scope: the `[foreign]` build table (`sources`, `link`; #350), grants for dependency packages
(the bootstrap checks one package, so a dependency's grant is enforced when a real root checks
it), `agl query foreign`, the compiled backend.

## Design

New module `crates/agl-check/src/foreign.rs`, run from `lib.rs::run` after the type
environment exists (it needs resolved parameter types), once per package.

- `check(env, units, manifest, out)`:
  1. **Grants.** Collect every `ForeignDecl` (fn and resource type) across the package's units,
     in unit (path) order then source order. If any and `!manifest.foreign.contains(&manifest.name)`,
     emit **one** E0900 at the first item's name, with each further foreign item as a related
     label ("also foreign"). One root cause (the missing grant), one diagnostic.
  2. **Signatures.** For each `foreign fn`, resolve the signature with `env.sig` (as `types/sig.rs`
     does) and classify each parameter and the result; emit one E0901 per offending parameter or
     result, spanned on its whole type node.
  3. **Unknown types.** A written `self` parameter, or a type naming `Self`, is E0901: a foreign
     fn is top-level, so neither is ever in the table (both resolve to `Ty::Unknown` today with no
     diagnostic, so they are caught on the syntax). Any other `Ty::Unknown` is not reported: it is
     either an earlier error (E0100 and the like) or a dependency's type, which the bootstrap cannot
     see and which may be that dependency's foreign resource type (SI-15).
  4. A written `-> ()` is no result (it already gets E0010 from the formatter; no E0901).
- Allowed **parameter** types:
  - by value: `Int8`, `Int16`, `Int32`, `Int`, `UInt8` to `UInt64`, `c.Size`, `Float32`,
    `Float`, `Bool`;
  - `Bytes`, `String`, `c.Str` (lent);
  - `mut Bytes`;
  - a foreign resource type of the package, plain (lent) or `take`;
  - a capability type of DOC-SPEC 8 (`Io`, `Clock`, `Net`, `Fs`, `Rand`, `Env`, `Proc`,
    `Console`, `Log`, `Group`), plain.
- Allowed **result**: none, a by-value type above, a foreign resource type, or `Option<R>` with
  `R` a foreign resource type.
- The capability list reuses `api::CAPABILITIES` (made `pub(crate)`); no third copy. `Task`,
  which `env.rs`'s `CAPABILITY_OWNERS` also lists, is second-class but not a capability, and is
  rejected.
- The type test works on the resolved `Ty`: prims by `Prim`, `c.Size` and `c.Str` by their std
  path, a package foreign resource by `env.foreign(&ty)`, `Option` by its std path.
- **Manifest shape.** `manifest.rs` reads `[grants]` strictly: `[grants]` must be a table and
  `foreign` a list of strings, else E0999 (now E0940, ruling #439) (the manifest code) at the offending value. A package
  whose `foreign` is malformed gets no E0900: the root cause is the manifest (SI-16). Other keys
  in `[grants]` are left alone.
- Codes E0900 (`foreign-without-grant`) and E0901 (`foreign-signature-type`) are registered in
  `crates/agl-syntax/src/codes.rs` with explain text. **E0900 has no machine fix**: `agl.toml` is
  a protected path and a grant is "turned on by a human" (rule 1); the explain text says what
  line to add, but no `Edit` is offered. E0901 has none either (no single right type).

### #313

Add a `#[cfg(test)]` thread-local counter in `types/env.rs`, bumped once per impl entry that
`impl_ids_for` returns (the work #47 bounded) and once per `iface_member` call, modelled on
`tests::API_ONLY`. The test reads it after checking 250 and 2,000 types and asserts
`work(2000) <= 8 * work(250) * 3 / 2`. Red check: make `impl_ids_for` return every impl and
confirm the assertion fails; the red output goes in the commit body. `infer/member.rs` is not
touched. The builder confirms the check runs on the calling thread, so the thread-local sees it.

## Errors and recovery

- E0900 does not stop anything: the foreign items stay declared and typed, so calls to them are
  checked as before and `agl test` still runs stand-ins after the fix. No E0900 per call site.
- E0901 marks only the offending parameter or result; the function keeps its declared type so
  callers see no cascade (no E0200 at call sites from the E0901).
- E0900 and E0901 are independent root causes and may both appear.
- A `foreign fn` whose type did not resolve (E0100 and the like) gets no E0901 for that type.

## Spec gaps

Each becomes a row in `docs/decisions.md` under "Foreign stand-ins (design 063 …)" as new rows.

| Id | Question | Reading |
| --- | --- | --- |
| SI-9 | Does E0900 cover a `foreign resource type`? | Yes: rule 1 and the code table say "foreign items" |
| SI-10 | Where does the grant come from when one package is checked? | Its own manifest, read as the root; the package is granted iff `[grants] foreign` lists its own `[package] name` |
| SI-11 | How many E0900s for many foreign items? | One per package, at the first item, the rest as related labels: one root cause |
| SI-12 | Which types count as "capability parameters"? | The ten capability types of DOC-SPEC 8, by name. A value that holds one (`rand.Secure`) and `Task` are E0901 |
| SI-13 | Which table rows hold in which position? | `mut` only on `Bytes`; `take` only on a foreign resource; `Option<R>` only as a result; `Bytes`, `String`, `c.Str` and capabilities only as parameters (a C function cannot return a lent buffer). Newtypes other than `c.Size`, refinements and `Natural` are E0901 |
| SI-14 | E0900's fix | Explain text only, no machine edit: a grant is a human's act on a protected path |
| SI-15 | A dependency's type in a foreign signature | Not judged: the bootstrap checks one package and cannot see whether it is that dependency's foreign resource type. The real root's check, which sees every package, judges it |
| SI-16 | `[grants] foreign` that is not a list of strings | E0999 at the value, and no E0900 for the package: the root cause is the manifest |
| SI-17 | `self`, `Self` in a foreign signature | E0901: never in the table |

SI-4's text "E0900 and E0901 are not reported yet (#315)" is left as written (the file is
append-only); SI-9 says they are reported now, from this note.

SI-13 rejects a `String` result, which two `conformance/test` cases use (`0055-second-world`,
`1037-second-world-failures`: `version() -> String`, `stamp(clock: Clock) -> String`). They are
changed to `-> Int` in the `wip: cases` commit, keeping what each case pins (the second world).

## Existing cases

About 24 `conformance/check` cases declare foreign items with no `[grants]`. Each gets
`[grants] foreign = ["<its own package name>"]` in the `wip: cases` commit, so none changes
outcome: a self-grant is invisible to every pass today (the api graph only reacts to a grant
naming another package). The `api`, `test` and the unit-test manifests already grant.
`check/1085-private-in-pub` has `pub foreign fn native(s: Secret)` with `Secret` a record, which
would gain an E0901; for `native` only, `Secret` is replaced by a new private
`foreign resource type Handle`, so the case keeps pinning only E0197.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0NNN-foreign-granted` | accepts | E0900 accept: self-grant, a fn and a resource type |
| `check/1NNN-foreign-without-grant` | rejects | E0900 once, fn plus resource type in two files, related labels; a `[grants]` naming another package |
| `check/1NNN-foreign-no-grants-table` | rejects | E0900 with no `[grants]` table at all, together with one E0901 (independent) |
| `check/1NNN-foreign-grants-malformed` | rejects | `foreign = "app"`: E0999 only, no E0900 (SI-16) |
| `check/0NNN-foreign-signature-types` | accepts | every table row, each capability, `take` resource, `-> Stream`, `-> Option<Stream>`, no result, a dependency type (SI-15) |
| `check/1NNN-foreign-signature-type` | rejects | E0901 for: `List<Int>`, tuple, record, sum, `fn(Int) -> Int`, `Natural`, a user newtype, a package non-foreign `resource type`, `fs.File`, `rand.Secure`, `Task`, `Option<Int>` and `Option<Stream>` params, `mut Int`, `mut Stream`, `take Bytes`, `take Io`, `self`, `Self`; `String`, `Bytes`, `c.Str` results. One each; no E0200 at a caller of an E0901 fn; an E0100 type gives no E0901 |
| `check/1NNN-foreign-unit-result` | rejects | `-> ()`: E0010 alone |

## Review

- spec-reviewer (design): fix-then-ship — 5 MAJOR fixed in the note (`self`/`Self`, dependency types SI-15, `-> ()`, `[grants]` shape SI-16, case coverage); 3 MINOR fixed (1085, SI-4 note, rule 3 deferred to #350)
- spec-reviewer (review, cfa124bc): fix-then-ship — 2 MAJOR fixed in 6dfc67da (result rows pinned in 1133; rule 2 symbol text recorded as SI-18, ruling #360), 2 MINOR fixed (modifier span, cases 1136/1137)
- rust-reviewer (review, cfa124bc): fix-then-ship — 2 MAJOR fixed in 6dfc67da (#313 counter counts impl scans, red-checked against both mutations; Option results pinned), 2 MINOR fixed (partly unresolved types shown as written, manifest parsed once)
- Ruling #360 (DOC-SPEC rev 500) added E0902, a C symbol that is not a C identifier; built after review, pinned by `check/0046-foreign-symbols` and `check/1138-foreign-symbol-not-identifier`
