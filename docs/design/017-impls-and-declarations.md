# 017: Slice 009a, impls and declarations

**Implements:** DOC-SPEC (rev 245) 3 (Visibility), 6 (Conformance: "A missing or mismatched method
is error E0230, reported at the `impl`"; Coherence: "one implementation per interface and type.
The `impl` must be in the module that defines the interface or the type (E0231)"; Generic
interfaces: "A type implements a given interface at most once, whatever the arguments"; `Data`:
"Nobody can implement `Data` by hand"), 7 (no shadowing, E0160).
**Picks up:** MB-16, MC-10, VIS-1 (a private type in a `pub` signature, a type parameter named
like a type). **Status:** built

Slice 009 is split in three, one note each, built and reviewed in order on one branch:
009a (this note) touches no inference; 009b (018) is bounds; 009c (019) is unions and causes.

## Scope

| In (009a) | Out |
| --- | --- |
| E0230: a member `I` declares that the `impl` lacks; one whose signature differs; one `I` does not declare (MB-16); `self` where `I` says `take self` (MC-10); `impl Data for T` | Laws checked against impls (test runner, step 3) |
| E0231: an `impl` outside the module of its interface and of its type's head; an inherent `impl T` outside `T`'s module (DOC-SPEC 5); an `impl` parameter its target does not use (IM-12) | |
| E0199: a type in an `impl` header's interface slot; an interface where a type is written (IM-8) | |
| E0231: a second `impl` of one interface for an overlapping type, whatever the interface's arguments | Overlap that only a bound rules out: there is none, no specialization |
| E0197: a private type or interface named in a `pub` signature (VIS-1, MB-4's root) | The use of such a type's fields in another module (MB-4 stays silent) |
| E0160: a type parameter named like a type visible there, a sibling parameter included (VIS-1) | The number of an interface's type arguments in an `impl` header (and of every written type's): 018's `written.rs`; until then a wrong count only skips E0230's member comparison |
| | `main`'s `E` implementing `Show` (EX-4): 018, which has `implements` |

## Design

New module `types/impls.rs`, run from `types/mod.rs` beside `clash`. It walks `env.impls` for the
file's own entries. `ImplEntry` gains `iface_args: Vec<Ty>` (the interface's lowered arguments),
and `ImplKey::Other` keeps function and union targets in `env.impls` for these checks while member
lookup never finds them. The header's interface slot is lowered by `Env::lower_iface`; everywhere
else `Env::lower` turns an interface into `Unknown`, after `types/kinds.rs` reports it (IM-8).
`Env::mismatched` holds the impl functions E0230 rejects: a call to one is `Unknown`, so the
E0230 is its one diagnostic.

- **Placement (E0231).** The home of the interface is `Def::Pkg.module`; of the target, the head's
  `Def::Pkg.module` (a refinement or newtype is a package type). A prelude or std interface, and a
  primitive, tuple, `()`, function, prelude, std or blanket target, have no home. The `impl` is
  misplaced when its module is neither home. Unknown interface or target: skipped. Span: the
  interface path in the header, as clash.rs does.
- **Duplicates (E0231).** An entry whose interface `Def` equals an earlier entry's (package order)
  and `impls_overlap` holds. Arguments of a generic interface are ignored. Misplaced entries take
  no part, as earlier or later. One diagnostic per later entry, related to the first when in the
  same file. Member lookup keeps "the first serves".
- **Conformance (E0230).** Only for a package or prelude interface whose `Def` lowers. For each
  `FnSig` of `I`: `iface_member` gives its `Sig` with `Self` and `I`'s parameters free; substitute
  `Self := target`, `I`'s parameters `:= iface_args`. Compare with `item_sig` of the impl's
  function:
  1. receiver: both present or both absent, same mode;
  2. the impl function has no `TypeParams` (`FnSig` cannot declare any, DOC-SPEC 2);
  3. same number of parameters; each on the same side of `;`, same mode, same type; a labeled
     parameter has the same name (it is the call's label); positional names are free;
  4. same result.

  Types compare with `==` on `Ty` after the substitution; an `Unknown` anywhere in either side
  skips the member. The impl's own parameters are `Ty::Param`s owned by the `ImplDecl` on both
  sides, since `target` and `iface_args` carry them.
  - Missing: one E0230 per `impl` at the interface path, naming every missing member in
    declaration order.
  - Mismatch: one E0230 per member at its name token, naming the first difference, related to
    `I`'s `FnSig` when in the same file.
  - Extra (a `fn` or `let` that `I` does not declare as a `FnSig`, a law's name included): one
    E0230 per member at its name token. A `pub` on it keeps its E0232 (two roots).
  - `impl Data for T`: one E0230 at the interface path, "`Data` is implemented by the compiler";
    its members are not checked.
- **MC-10.** `I` says `take self`, the impl writes `self`: E0230 by rule 1. The impl writes
  `take self` on a non-resource: E0502 alone, as now, whether `I` takes or reads (its fix writes
  `self`, which then matches a reading `I`).
- **Clauses.** A `requires` on an impl function is E0230 at the clause (IM-10); `ensures` and
  `noalloc` are accepted; `deprecated use` is already E0171 (MD-1).
- **Operator purity** (DOC-SPEC 6, "Methods of the operator interfaces must be pure"). It follows
  from E0230: `Add.add`'s signature takes no capability, so an impl that adds one does not match,
  and a capability cannot be reached otherwise.
- **Exposure (E0197).** New `types/exposed.rs`. For each `pub` item of the file, every `PathType`
  in its public surface that names a non-`pub` type or interface of this module (unqualified, or
  through the module's own name) is E0197 at that `PathType`, once per (item, name). Surfaces:
  `pub fn` and `pub foreign fn` (parameters, result, bounds); `pub let` (annotation); a `pub` member
  of an inherent `impl` of a `pub` type (same parts; `Self` exempt); a `pub` record's fields and a
  `pub` sum's payloads (not `pub opaque`: its fields are private); a `pub` newtype's or
  refinement's base (not opaque); a `pub interface`'s `FnSig`s and bounds; a `pub type`'s own
  bounds. Members of `impl I for T` are exempt: `I`'s own signature is the surface. No fix: either
  item could change.
- **Type parameter names (E0160).** In `scope.rs`, where `TypeParams` are pushed: a name that
  `type_known` already accepts (an enclosing type parameter, a module type or interface, a prelude
  type or interface) is E0160 at the parameter's token. The parameter still binds and wins inside
  the item, so nothing cascades.

## Errors and recovery

- E0231 (misplaced) suppresses the entry's duplicate and unconstrained checks, not its E0230: the
  members are still wrong. An `impl` with E0231 still serves lookup, so its uses do not cascade.
- `impl Data for T`: E0230 alone, no placement or member check.
- A call to a mismatched impl function is `Unknown` (`Env::mismatched`).
- A wrong-kind name (E0199, IM-8): the `impl` has no interface, so nothing else is checked for it;
  an interface as a type lowers to `Unknown`.
- E0230 never changes lookup: a missing member is still `Found::Iface { item: None }` (open).
- `impl` on an unresolved interface or target: E0199 already; nothing here.
- E0197 (exposure) changes no type; uses in other modules see the type as before.

## Spec gaps

| ID | Question | Reading |
| --- | --- | --- |
| IM-1 | Code for a second `impl` of one interface for one type | E0231: the Coherence bullet that states the rule cites it. Spec defect candidate: E0231's gloss says "misplaced" |
| IM-2 | "The module that defines the type" for `List<Money>` | The head's module: `impl Show for List<Money>` in Money's module is E0231 |
| IM-3 | Code for `impl Data for T` | E0230: the impl cannot conform, the interface has no members a program writes |
| IM-4 | Parameter names in E0230's comparison | Labeled names must match (they are labels at the call); positional names are free |
| IM-5 | A private type in a `pub` signature: allowed? which code? | Rejected, E0197 at the type: the item's callers in other modules could not name its types. Spec gap, owner user |
| IM-6 | A type parameter named like a visible type | E0160: DOC-SPEC 7's "no shadowing", applied to the type namespace. Spec gap, owner user |
| IM-7 | Members of `impl I for T` in the exposure check | Exempt: their signatures are `I`'s |
| IM-8 | An interface where a type is written; a type in an `impl` header's interface slot (DOC-SPEC 6: "It is not a type") | E0199, as VA-1 does for a type used as a value; no code is given |
| IM-9 | "One implementation per interface and type" for `Holder<Int>` and `Holder<String>` | The full type: both are allowed, since they do not overlap. Placement (IM-2) reads the head |
| IM-10 | Clauses on an impl function | `requires`: E0230 at the clause, as a caller through `I` cannot see it. `ensures`, `noalloc`: accepted |
| IM-11 | An impl result narrower than `I`'s (`Result<T, A>` for `Result<T, A \| B>`) | E0230: "same signature" is read as equal types, not set inclusion |
| IM-12 | An `impl` parameter that its target does not use (`impl<T> Conv<T> for Coin`) | E0231 at the parameter: it would implement the interface once per argument |
| IM-13 | Where E0230 goes ("reported at the `impl`") | Missing members: the header's interface path. A mismatched or extra member: its name, inside the `impl` |
| UN-1 | A bare union as an `impl` target (`impl I for A \| B`) | Checked for E0230 like any target; the union itself is not reported, since DOC-SPEC gives no code for a bare union outside `Result`. Spec gap, owner user |

IM-6 uses E0160, not E0196: E0196 is for items of a module, and a type parameter is not one.

MB-16 and MC-10 are closed by this note (E0230). MB-4 stays: its root is now reported.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0029-impls` | Accepts | Conforming impls of package, generic and prelude interfaces (`Ord`, `Show`, `Add`); `Self` and the type's name; `I<Int>` with `T` substituted; positional parameter names differing from `I`'s; `Show` for `Slot<Int>` and `Slot<String>` (IM-9); `ensures` and `noalloc` on an impl function (IM-10); `impl` in the interface's module for a prelude type; in the type's module for a prelude interface; a blanket impl of the module's own interface; two interfaces for one type; `Holder<Int>`/`Holder<String>` for different interfaces; a type parameter named `T` beside a type `Tree` |
| `check/0030-pub-signatures` | Accepts | `pub fn` over `pub` and `pub opaque` types; a private `fn` over a private type; a `pub opaque` record with a private field type; `impl Show for Secret` |
| `check/1082-impl-conformance` | Rejects | E0230: missing (two names, one diagnostic; moved from `022-members`'s `impl Area for (Int, Int)`), receiver mode, `self` for `take self` (MC-10), `take self` on a non-resource stays E0502, parameter count, side of `;`, mode, type, label name, result, an own type parameter, an extra `fn`, an extra member with `pub` (E0232 and E0230, MB-16), a member named like a law, `impl Data for T`, a `requires` clause (IM-10), an `Io` parameter on `Add.add` (purity), a narrower `Result` (IM-11), a function-type target, a call to a mismatched member with no E0200 |
| `check/1083-misplaced-impl` | Rejects | E0231: `impl Show for Int`, `impl Show for List<Money>` in Money's module (IM-2), a blanket impl of a prelude interface; a misplaced impl's missing member still E0230; inherent `impl Int`, `impl List<Int>`, `impl money.Money`; `impl Data for String` is E0230 alone |
| `check/1084-duplicate-impl` | Rejects | E0231: the same interface twice for one type; blanket and specific; `Holder<T>` and `Holder<Int>`; `Conv<Int>` and `Conv<String>` for one type; the earlier impl unflagged; E0220's clash unchanged; `impl<T> Wrap<T> for Coin` (IM-12) |
| `check/1085-private-in-pub` | Rejects | E0197 per surface listed above, once per (item, name); a private interface in a `pub fn`'s bound |
| `check/1086-type-param-shadows` | Rejects | E0160 on `fn f<Money>`, `type Box<Int>`, `fn g<Ord>`, `impl<T> X<T> { fn h<T>() }`, `fn pair<T, T>`, `type Two<U, U>`; one diagnostic each, no cascade in the body |
| `check/1087-interface-not-a-type` | Rejects | E0199 for `impl Money for Coin`, `impl Int for Coin`, `x: Named`, `List<Show>`, `Option<Ord>`; no E0200 at the uses |
| `check/0022-members` | Accepts | Loses `impl Area for (Int, Int)` (now in 182) |
| `check/0013`, `022`, `027`, `167`, `170` | — | A `pub fn` over a private type made private; `135` and `165` keep the new E0197, which is MB-4's root |
| `check/1079-pub-in-impl` | Rejects | Gains E0230 for the extra members (MB-16) |
| `check/1080-take-not-resource` | Rejects | Unchanged: `take self` where `I` reads is E0502 alone |

## Review

- spec-reviewer (design, 2c1c397): fix-then-ship. MAJORs fixed: function and union targets
  checked (`ImplKey::Other`; UN-1 recorded); the wrong kind in a header or a type position (IM-8);
  header arity deferred to 018 with E0230's comparison skipped meanwhile; `impl Data` alone, calls
  to mismatched members untyped, MC-10's `take self` E0502 alone; sibling type parameters; IM-9;
  inherent placement; clauses (IM-10) and narrower results (IM-11). Owners named: EX-4's `Show`
  and arity go to 018; operator purity follows from E0230 (pinned). MINORs fixed: IM-13 (span),
  the E0160-not-E0196 reason, IM-12. Not split out: E0197 and E0160 stay in 009a (small).
- spec-reviewer (review, 96a54a0): fix-then-ship. MAJORs fixed: an interface among the header
  interface's arguments is E0199 (`kinds.rs` walks the slot's `TypeArgs`); `pub let` in an inherent
  `impl` is in the exposure check; a `let` named like an interface function is one E0230 at the
  `let`. MINORs fixed: inherent `impl`'s unused parameter (E0231), the overlap message's order,
  "a prelude interface" wording. MINOR assigned to 018: a type used as a bound.
- rust-reviewer (review, 96a54a0): fix-then-ship. MAJORs fixed: the nested header slot (as above);
  no duplicate against a target holding `Unknown`. MINORs fixed: doc comment placement, "an
  interface", union-target and reversed-blanket cases, `mismatched` computed in `lib.rs` (no
  `env` → `impls` cycle). Deferred: `misplaced` rebuilt per file and the O(n²) duplicate search
  (fine at spike sizes); shared AST-walk helpers between `kinds.rs`, `exposed.rs` and `impls.rs`.
