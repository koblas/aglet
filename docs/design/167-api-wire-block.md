# 167: the `wire` block in `api.agli`

**Implements:** DOC-SPEC 3 "Interface file format" (the `wire` block, rev 533; cache rev 541),
DOC-SPEC 4 `Json` (JS-13). Closes DOC-NOTES W-10. **Invariants:** INV-11 (over-approximate, never
under-report). **Status:** built

## Scope

`agl api` prints, after a module's entries, a block headed `wire` that lists each type of the module
whose declaration the file does not print in full (a private type or a `pub opaque type`) and at
which the module uses a JSON codec. `agl api --check` reports a missing or stale block as it does
any stale file (E0930, `package-interface-stale`). `agl api --diff` treats each wire entry as a
declaration. Nothing else in `api.agli` changes, and no checked-in `api.agli` outside
`conformance/` exists, so no other file is regenerated.

Out of scope: wire shapes that are functions of a printed declaration (`Map` keys JS-10, nested
`Option` JS-2, special floats JS-4) need nothing (#167 plan, case 3).

## Design

**Codec uses, from lowering.** Lowering already runs for `Want::Api` on a clean package (tests
off, for constant evaluation), and monomorphises every instance the package's code reaches, so it
builds a codec at exactly the concrete types the package encodes or decodes, whichever way the
bound was settled: a direct `json.encode`/`json.decode`/`http.json`, a generic function's `T: Json`
argument, an enclosing `impl<T: Json>`'s parameter, implicit dispatch into a conditional impl
(API-10's paths), a codec function named as a value. Syntactic sites would miss several of these
(design review, round 1). So:

1. `lower::mono` gains `json_roots: Vec<Ty>`: `body.rs::std_codec` pushes its settled `T`
   (the three std codecs) *before* it builds the codec, so a root survives an unbuilt part
   (a refinement whose check does not run, past `MAX_CODECS` or `too_big`). Contract tests, law
   tests and `t.forall` also build codecs (`contracts.rs`, `laws.rs`, `forall_codec`); they are
   not JSON uses and push no root.
2. Roots count only from code that ships. `collect` lowers every unit, test and `spec/` files
   included, and a shipped generic instantiated only from a test is lowered in the shipped unit,
   so filtering by the calling unit is not enough. Under `Want::Api` only, a second lowering runs
   over the package with every unit but `FileKind::Shipped` left out (shipped code never names
   test or spec code); its roots are the wire roots. The first lowering, for constant evaluation,
   is unchanged. (The builder may instead track shipped reachability in `mono`, if that gives the
   same set; the cases decide.)
3. From each root, a structural walk over `Ty` (`api/wire.rs`): fields at the substituted
   arguments, variant payloads, type arguments, tuples, refinement and newtype bases, a package
   refinement's package base included. Deduped per full type, so `Box<Int>` and `Box<Secret>` are
   both walked, each declaration's parts expanded once (its arguments are walked on their own), with no cap:
growing types are rejected before a package is clean (E0251). Each `Ty::Named(Def::Pkg {..})` reached
   is collected per declaration.
4. `api::render` takes that set and keeps, per module, each declaration that is private or
   `pub opaque` in that module (`local_types`). Every type is attributed to its home module: JS-13
   keeps another module's opaque types out of `Json` and E0197 keeps private types out of `pub`
   signatures and fields, so only the home module can settle a codec at one, even when the codec
   is built inside another module's generic instance (`b.enc<T: Json>` called from `a` at
   `a.Token` lists `Token` in `a`, nothing in `b`).

Test files and `spec/` modules contribute nothing: lowering for `Want::Api` leaves tests out, and a
type declared there is never in a module's entries. A dependency's code is not lowered in-package
yet, so a type reached only through a dependency's `Json`-bounded function is not listed: an
under-report, recorded as API-14's limit and deferred (issue below), to be closed with dependency
builds (a syntactic fallback over `facts.targs` and the dependency's bound). A type declaration's own
`T: Json` bound is not a codec use; only a codec built at the type is. A generic
function's own codec call at a type that still holds its type parameters is a root too (fix pass):
roots also come from the checker's facts at every `json.encode`/`json.decode`/`http.json` node of a
shipped file, type parameters walked as leaves, so `pub fn wrap<T: Json>` encoding
`Envelope<T>` lists `Envelope` though nothing in the package instantiates `wrap`. A codec call
written in a shipped file counts wherever it sits, a law body included (pinned by 0028).

**Rendering.** `wire.rs` returns, per module, a sorted (byte order) set of declaration names.
`render` appends, after the last entry, a blank line, the line `wire`, a blank line, then one entry
per type: its whole declaration in `agl fmt`'s layout, modifiers as written (`type Secret = …`,
`pub opaque type Token = …`), fields, variants, `where` clauses included, printed by exactly the
printer of the entries: leading `///` kept, field and variant `///` dropped and the layout
collapsed as for a `pub type` entry (so a doc-only edit is patch; field docs in both are #570),
other modules' types named by the canonical qualifier (API-4), entries separated by blank lines. A generic type is listed once,
with its parameters, whatever arguments it is used at. No block when the set is empty.

**Diff.** `diff::entries` treats a line `wire` at column 0 as a heading: it is not an entry, and
each entry after it is keyed `wire <Name>` (diff item `wire Secret`), so it never pairs with the
opaque type's header entry of the same name. Classification is unchanged and per entry: a wire
entry removed or changed is major, one added is minor.

## Errors and recovery

No new diagnostic. A package with errors produces no `api.agli` today (`render` runs only when the
graph is built); unchanged. Roots are pushed before the codec is built, and the walk is over types, so an
unbuilt codec part loses nothing. The walk is deduped and bounded, so a self-nesting type
(`Nest<List<T>>`, E0251) cannot hang it. A codec call inside an expression that lowers to
`Unsupported` before the call is reached ("nests too deeply") pushes no root: a lowering limit,
past which the program does not run either.

## Spec gaps

- **API-13 Layout.** Spec fixes contents and order, not layout (#167 ruling). Chosen: heading line
  `wire`, then full declarations in the entries' printer, blank-line separated, as above.
- **API-14 Reach.** "Uses a JSON codec at a type": every own-module private or opaque type whose
  codec lowering builds under a JSON codec of the package's non-test code, so the parts a codec
  writes count (`Envelope`'s codec writes `Secret`), and every way a `Json` bound settles counts,
  because monomorphisation settles them all. Codecs built only for contract or law tests or
  `t.forall` do not count, nor do uses reached only from test or `spec/` files. Limit: a bound
  settled at a dependency's generic function lists nothing until dependencies are built.
- **API-15 Diff.** "A change to a wire entry counts as a change to a declaration": so per entry as
  for declarations: removed or changed is major, added is minor (a new type on the wire breaks no
  reader of the old ones).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `api/0026-wire-opaque-encoded` | accepts | `pub opaque` encoded at home, listed in full with `///`; a `pub` record encoded is not listed but its `pub opaque` field type is; byte order of several entries |
| `api/0027-wire-private-decoded` | accepts | private sum decoded, variant payloads; private types reached through `List`, `Option`, `Map` value, tuple; refinement chain `Pct`/`Score`; newtype; `Box<Int>` and `Box<Secret>` both walked, `Box` listed once; a field naming another module's `pub` type by its canonical qualifier |
| `api/0028-wire-json-bound` | accepts | reached only through: a generic function's `T: Json`; `Wrapper<T>` encoded inside a generic; an `impl<T: Json> Show` by an f-string placeholder; a method of `impl<T: Json> Box<T>`; `json.encode` named as a value; `http.json`; module `b`'s generic called from `a` at `a.Token` lists in `a` only |
| `api/0029-wire-none` | accepts | only `pub` non-opaque types encoded; a test file encoding a private type; a shipped `enc<T: Json>` instantiated only from a test; a doc example; a contract test over a private type: no block |
| `api/0030-diff-major-wire` | accepts | field rename in a wire entry: `changed`, item `wire Secret`, major |
| `api/0031-diff-minor-wire-added` | accepts | new wire entry: `added`, minor |
| `api/0032-diff-major-wire-removed` | accepts | wire entry gone: `removed`, major |
| `api/0033-wire-deep` | accepts | a 140-type chain and an order-dependent shared type: every type listed, no cap |
| `api/0034-diff-patch-wire-doc` | accepts | a doc-only edit to a wire entry: patch |
| `api/1008-wire-stale` | rejects | `wire` block missing: E0930 `package-interface-stale` |
| `api/1009-wire-entry-stale` | rejects | field renamed, wire entry not regenerated: E0930 |
| `api/1010-wire-left-behind` | rejects | codec use removed, block left: E0930 |
| unit test in `lower` | n/a | a root whose codec is unbuilt (refinement check not built, or past `MAX_CODECS`) still lists its parts |

## Review

- spec-reviewer (design, 1d111172): fix-then-ship — 6 MAJOR (site set, walk dedupe, refinement chain, impl dispatch, undecided site kinds, cases) fixed in 5030e489 by sourcing roots from lowering; 2 MINOR (`///`, qualifiers) fixed
- spec-reviewer (design round 2, 5030e489): fix-then-ship — 3 MAJOR (test-file roots, unbuilt codec drops parts, dependency gap) fixed in 7928a401; dependency gap deferred
- spec-reviewer (review, 09821b50): fix-then-ship — 3 MAJOR (uninstantiated own generic, doc-dependent layout, walk caps) fixed in 21526444; 3 MINOR fixed (doc example, byte order) or rejected (MAX_CODECS unit test: the root push precedes every build); pre-existing field-doc drop deferred (#570)
- rust-reviewer (review, 09821b50): fix-then-ship — 2 MAJOR (walk caps, duplicated payload walk) and 1 MINOR (lower flag) fixed in 21526444
- spec-reviewer (review round 2, 21526444): fix-then-ship — 1 MAJOR (law-body codec call unrecorded) fixed by the API-14 clause and a law in `api/0028-wire-json-bound`
- rust-reviewer (review round 2, 21526444): ship
