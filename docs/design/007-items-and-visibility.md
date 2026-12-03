# 007: Items and visibility

**Implements:** DOC-SPEC 3 (imports used qualified, variants named through their module,
visibility, `pub opaque`, prelude), 5 ("Deprecation": E0170, E0171), 13 (std module contents),
14 (codes E0150–E0199), 15 (build order step 2, second part; `check/` cases).
**Pitfalls:** IMP-26 (unchanged). **Picks up:** CHK-2 (the `deprecated use` path, E0170,
E0171), N-18. **Status:** built

## Scope

| Code | Rule |
| --- | --- |
| E0199 (extended) | An upper-case name that resolves to nothing; a member `m.x` that module `m` does not have |
| E0197 (provisional) | A member of another package module that is not `pub`, or the constructor of a `pub opaque` type |
| E0196 (provisional) | Two items of one module with one name in one namespace; an item named after a prelude name |
| E0170 | A use of a deprecated function, with a safe fix to the replacement |
| E0171 | A `deprecated use` replacement that does not resolve, is not visible where the deprecated function is, has another signature, or is itself deprecated |
| E0161 (fix) | `V(x)` gets its safe fix when `V` is a package, prelude or std constructor (N-18) |

**Left for later.** E0170 on method-call syntax `x.old()` and on interface calls needs the
receiver's type (slice 008, CHK-2). The `pub` of an `impl` member beyond what E0171 needs, field
visibility through `pub opaque`, members of `Type.member`, and a private type
in a `pub` signature are slice 008's. Clashes of a type parameter with a type name are slice
009's. `Self` outside an `impl` or interface is not checked. E0171's type comparison (N-27) is a
stand-in that slice 008's type identity replaces.

## Design

**Namespaces.** Each module has three: *values* (top-level `fn`, `let` constants, `foreign fn`),
*types* (`type`, `interface`, `foreign resource type`) and *constructors* (variants, and the
name of a record or newtype, `type X = new T`). A refinement is built with `.of`, so it is not a
constructor. A type name and a constructor name meet only when the constructor is that type's
own: its record or newtype constructor, or a variant of the same name, as the prelude's `type
Cancelled = | Cancelled` (N-21). Any other meeting is E0196.

**Item tables** (`items.rs`). The current `ItemTable` grows to:

```rust
pub(crate) struct Item {
    unit: usize, span: Span, kind: ItemKind,
    public: bool, // for a constructor: its type is `pub` and not `opaque`
    node: u32, fields: usize, owner: u32, // owner: a constructor's `TypeDecl`
}
pub(crate) struct ItemTable {
    lower: HashMap<String, Item>,     // values
    types: HashMap<String, Item>,     // types and interfaces
    ctors: HashMap<String, Item>,     // constructors
    methods: HashMap<String, HashMap<String, Item>>, // inherent `impl T { fn … }`, by type, for 5's deprecation
}
```

The first declaration wins; two functions of one name on one type's inherent `impl` blocks are
E0196 too. A later one with the same name in the same namespace is E0196, at the
later (path, offset), with `related` when in the same file (as E0152). Variants keep E0152; a
variant that repeats a record or newtype constructor is E0196. A type or constructor whose name
is in DOC-SPEC 3's prelude list is E0196 and is not added, so uses resolve to the prelude.

**Std tables** (`std_lib.rs`): one `const` table per std module from DOC-SPEC 13 (and 11 for
`std.task`): its values, types (opaque or not) and constructors with field counts. *Closed*
modules, whose listing is complete, are checked: `string` (`concat join debug`), `time`, `json`,
`task` (plus `Sender Receiver Locked`, EX-7), `fs`, `net`, `http`, `proc`, `c` (only `Size`
and `Str`: the sized integers are the prelude's, N-31). The prelude includes `TrapKind`'s
variants (N-24). An opaque std type has no constructor: `time.Duration(5)` is E0197. *Open* modules, with no listing, accept any member: `list`, `math`,
`bytes`, `service`, `sql` (N-23). `Target::Std` carries the module name. Dependencies stay
unchecked.

**Upper-case names** (`scope.rs`, in the existing walk). A stack of type-parameter frames: on
entering a `TypeDecl`, `InterfaceDecl`, `ImplDecl`, `FnDecl` or `FnSig`, its `TypeParams` names
push a frame, popped on leave.

| Where | Unqualified `Upper` must be | Qualified `m.Upper` must be |
| --- | --- | --- |
| `PathType`, a `TypeParam` bound (`[ lower "." ] Upper`, N-30) | a type parameter in scope, a module type, or a prelude type | a type of `m` |
| `CtorPat` | a module or prelude constructor | a constructor of `m` |
| `NameExpr` | a module or prelude constructor or type | — |
| `FieldExpr` with base `NameExpr` `m` bound to an import | — | the base of another `FieldExpr` (`m.Money.usd`): a type of `m`, else a constructor; otherwise a constructor of `m`, else a type of `m` (an opaque std type's name used as a value is E0197; an opaque package sum's name used as a value waits for slice 008, VIS-1) |

A lower-case member `m.x` (`FieldExpr`) must be a value of `m`. `m` is an import only when the
base name resolves to an import and not to a local or an item; otherwise the `FieldExpr` is a
field or method access, which is slice 008's.

For a package module `m`: a missing member is E0199; a member that is not `pub`, or a
constructor that is not exported, is E0197. For a closed std module: missing is E0199. Each is
reported once per (qualifier, name) per file, as N-17. The import is marked used either way.

**A variant named without its module.** An unqualified upper name that resolves nowhere is E0199.
Each unresolved use is recorded with the namespace it needs. When exactly one import of the file
exports the name in the namespace of **every** use, the diagnostic carries one safe fix whose
edits prefix every unresolved use with `m.`, and that import is marked used. When an import
exports it only in the other namespace, or only a module the file does not import exports it,
the message says so, with no fix.

**Deprecation** (`deprecate.rs`, a pass after the walk, read-only on the trees).

*Resolving the path* (`FnPath = [ lower "." ] [ Upper "." ] lower`, N-26): exactly as the
same path in an expression. `f` is a function of this module, `T.f` an associated function of
type `T` of this module, `m.f` and `m.T.f` those of imported module `m`. A method's sibling is
written `T.f`, so each clause has one spelling (INV-8). `T.f` on a prelude type, and any path
into a std module (beyond the name existing) or a dependency, is accepted unchecked.

A qualifier that is not an import is E0199 (as for any qualifier). Every other failure is E0171,
one per clause, first failing check in this order:

1. The path resolves to a function or `foreign fn` (std: a listed value).
2. Visibility: a replacement in another module is `pub` (and its type is `pub`); when the
   deprecated function is `pub`, so is the replacement (N-28).
3. Not itself deprecated (a function naming itself included).
4. Signature (N-27): same parameter count; each parameter has the same name, the same side of
   `;`, the same mode and the same type; same result (`-> ()` when absent); same type
   parameters with the same bounds. Types are compared after resolution: a `PathType` becomes
   its defining module and name, a type parameter its position, `Self` the impl's type, and a
   union the sorted set of its members. Skipped when either side has a name that did not resolve
   (its E0199 is the root cause), and for std replacements (std signatures are not modelled).

*Uses* (E0170, in the walk): a `NameExpr` that resolves to a module function with a
`deprecated use` clause, a `FieldExpr` `m.f` to one of `m`, and an associated path `T.f` or
`m.T.f` to an inherent method. Not on uses inside `test <f>` of the same module (the inline test,
DOC-SPEC 12). A clause with E0171 or E0199 gives no E0170 at all: the clause is the root cause.
Message after DOC-SPEC 5's sample: ``error[E0170] `pricing.lookup` is deprecated: use
`pricing.price_of` ``, each name written as the use site would write it. The safe fix ("rename the
call to `pricing.price_of`", or "the use" when it is not a call) replaces the whole path when the
use site's file can name the replacement, and otherwise also imports the replacement's module
(N-29): same module or a prelude type needs nothing; an existing import of the module is used
(and counted used); else the fix adds `import <path>` in its sorted place, std, dependency and
package modules alike. When the rename takes away the only use of the path's own import, the fix
also deletes that import (or turns it into the new one when they share a place); with several
such uses, the last rename leaves the import for E0162 to remove in a second round. Two fixes
that add the same import carry the same edit, and applying edits makes an identical edit once,
so `agl fix` adds the import once. The one
case with no fix: the name the new import would bind is already used in the file, so the
message says why. Fixes are assembled after the walk, when every binding of the file is known; the import the fix
itself removes does not count as taking the name.

**N-18.** `field_count` asks the package tables for qualified package constructors, and the std
tables for std ones. Only a dependency's constructor stays unknown.

## Errors and recovery

The pass still runs only on a package that parses (N-1). Cascades it must not emit, each pinned
by a rejecting case:

- E0196: the dropped item's uses resolve (to the first, or as a dropped name); a dropped type
  keeps its variants; no E0199, no E0161.
- E0199 or E0197 on `m.x`: the import counts as used (no E0162); one diagnostic per name per file.
- E0199 on an unqualified variant: its fix removes every use's E0199 at once.
- E0171 on a replacement with an unresolved name: no E0171 from the signature check.
- E0171 or a qualifier's E0199 on a clause: no E0170 at the function's uses.
- E0170: one per use. Applied alone, its rename fix leaves no new diagnostic, E0162 included
  (the harness applies each fix alone).

## Spec gaps

| ID | Question | Choice |
| --- | --- | --- |
| N-20 | No codes for a duplicate item, a prelude redefinition, or a private member | **Ruled (2026-12-01):** E0196 (duplicate item, prelude name), E0197 (private member, opaque constructor), and E0199 also for an unknown upper-case name and an unknown member. DOC-SPEC 14 should assign them |
| N-21 | Which names share a namespace | Values, types and constructors are three namespaces per module. A type name and a constructor name meet only for the type's own constructor: its record or newtype, or its variant of the same name (`Cancelled`). A refinement has no constructor |
| N-22 | What `pub opaque` hides, syntactically | Its variants and its record/newtype constructor, in expressions and patterns. `m.T.f` and `m.T` as a type stay visible. `m.Upper` as the base of a `FieldExpr` is a type use; anywhere else a constructor use |
| N-23 | Std contents | DOC-SPEC 13's listings, with `std.c` as ruled in N-31 and EX-7's `Sender Receiver Locked` in `std.task`. `list`, `math`, `bytes`, `service` and `sql` have no listing and accept any member. `string`'s three functions are read as its whole listing |
| N-24 | `TrapKind`'s variants are not in the prelude list | **Ruled (2026-12-01):** they are in the prelude, so a `match` on a `TrapKind` can be exhaustive. The cost: `Assertion`, `Contract`, `Todo`, `OutOfMemory`, `StackOverflow` and `Overflow` can no longer name a module's type or variant (E0196) |
| N-25 | A variant named without its module | E0199; one safe fix prefixing every unresolved use in the file when exactly one import of the file exports the name in the namespace each use needs |
| N-26 | What a `deprecated use` path names | The same as that path in an expression: `f` a module function, `T.f` an associated function. A sibling method is `T.f`. Prelude-type, std and dependency paths are unchecked. In an `impl I for T` the clause resolves and is checked the same way, but the method is not keyed with `T`'s own functions: its uses (interface calls) wait for slice 008 |
| N-27 | "Same parameters … same result type" | Compared after name resolution; type parameters by position with their bounds; unions as sets; absent result is `()`; skipped on an unresolved name and for unchecked replacements. A stand-in until slice 008 |
| N-28 | "Visible wherever the deprecated function is" | A `pub` deprecated function needs a `pub` replacement; a replacement in another module must be `pub`, and so must its type. A dependency's replacement is unchecked until dependencies load |
| N-29 | E0170's reach and fix | **Ruled (2026-12-01): every caller gets a safe fix.** Free functions and associated paths; method-call syntax waits for slice 008. No E0170 when the clause has E0171 or E0199. The fix adds the replacement's import when the file lacks it; no fix only when that import's name is already used in the file. Uses in the deprecated function's own body and in another function's test are not exempt |
| N-30 | A bound cannot name another module's interface | **Ruled (2026-12-01):** `Bound = [ lower "." ] Upper`; a qualified bound resolves as a member type |
| N-31 | **Spec defect.** `std.c` declares the prelude's `Int8`…`UInt64` and a nonexistent `Int64` | **Ruled (2026-12-01):** `std.c` declares only `Size` and `Str` |
| N-32 | A deprecated method has no inline test | **Ruled (2026-12-01), as proposed:** the E0170 exemption applies to free functions only |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0011-upper-names-resolve` | accepts | Module and prelude types, variants, interfaces, record and newtype constructors; type parameters of `fn`, `type`, `impl`, `interface`; bounds; `Int.parse`, `Ord.cmp`; `type Ping = \| Ping` (N-21) |
| `check/0012-pub-members` | accepts | Package `pub` fn, const, type, interface, variant, foreign fn; std members (`json.Number`, `time.ms`, `task.Receiver`, `task.Closed`, `fs.NotFound`, `c.Size`); open std (`list.x`); dependency members; opaque `m.T` as a type and `m.T.f` (N-22); one name in two modules |
| `check/0013-private-within-module` | accepts | Private items and opaque constructors used across the files of their own module |
| `check/0014-deprecated-clause` | accepts | Valid clauses: same module, `m.f`, `T.f` sibling, std, dependency and prelude-type replacements; generic signatures alpha-equal, union order, tuple and function types; the inline test is exempt |
| `check/0015-deprecated-interface-method` | accepts | A deprecated method of `impl I for T` does not make `T`'s own method of that name deprecated |
| `check/1032-unknown-upper-name` | rejects | E0199 in a type, expression, pattern and bound; a type parameter outside its item; once per name |
| `check/1033-variant-not-qualified` | rejects | N-25: safe fix over every use; a bound is qualified like a type (N-30); no fix when the import exports only the other namespace, or when the module is not imported |
| `check/1034-unknown-member` | rejects | E0199 for `m.nope`, `m.Nope`, `json.Pair`, `time.nope`; no E0162 |
| `check/1035-private-member` | rejects | E0197 on a private fn, const, type, interface, foreign resource type, and a variant of a private type |
| `check/1036-opaque-constructor` | rejects | E0197 on `m.Money(…)`, a `m.Money(c)` pattern, an opaque sum's variant, `time.Duration(5)` and a `time.Instant(t)` pattern (N-22) |
| `check/1037-duplicate-item` | rejects | E0196: fn/fn across files, const/fn, type/interface, same file with `related`, a variant repeating a record constructor, an interface named like another type's variant (N-21), `foreign fn` against `fn`, a method declared in two `impl` blocks, a foreign resource type; no E0199 at uses of a dropped type or its variants |
| `check/1038-redefine-prelude` | rejects | E0196: `type Option`, variant `None`, `interface Show`, `type Trap`; the variants of `type Ordering = …` still resolve |
| `check/1039-deprecated-use` | rejects | E0170 with fix: same module, `m.f`, `m.T.f`, as a value, in its own body, in another function's test; a rename that also deletes the path's import |
| `check/1040-deprecated-use-no-fix` | rejects | E0170 without fix when the import it needs would bind a name the file already uses (a local) |
| `check/1041-deprecated-replacement-unknown` | rejects | E0171: `nope`, `m.nope`, `T.nope`, a constant; E0199 for a qualifier that is not an import; no E0170 at their uses |
| `check/1042-deprecated-replacement-signature` | rejects | E0171: name, label side, mode, type, result, count, bound; no E0171 when a signature names an unknown type (only its E0199) |
| `check/1043-deprecated-replacement-visibility` | rejects | E0171: `pub` with a private replacement; private in another module; a `pub` method of a private type, in another module and in this one |
| `check/1044-deprecated-replacement-deprecated` | rejects | E0171: replacement deprecated; a function naming itself; no E0170 at their uses |
| `check/1045-ctor-field-count` | rejects | N-18: safe E0161 fixes on `m.V(x)` and `json.Number(x)` (a dependency's, without fix, is in `check/1019`) |
| `check/1046-deprecated-use-unchecked` | rejects | E0170 with a fix for std, dependency and prelude-type replacements (N-29) |
| `check/1047-deprecated-use-adds-import` | rejects | E0170's fix adds the missing import: a package module in sorted place, after a commented last import, `std.string` taking the line of a dropped commented import, a dependency in a file with no imports and a commented `module` line, a new import whose name the dropped one frees |
| `parse/0043-qualified-bound`, `parse/1076-qualified-bound-malformed`, `fmt/1047-qualified-bound` | accepts, rejects, formats | N-30's `Bound` production |

`check/1019` is re-authored: `json.Pair` is not a `json.Value` variant, so its "unknown count"
example moves to a dependency. `check/0003` and `check/0008` used `string.to_int` and
`string.ParseError`, which DOC-SPEC 13 does not have; they now use `json.decode` and `json.Error`.

## Review

- spec-reviewer (design, a19dc33): fix-then-ship — 1 BLOCKER, 8 MAJOR folded into this
  revision: `deprecated use` paths read as expression paths (a sibling method is `T.f`); no
  E0170 on a broken clause and no fix on an unchecked replacement; the rename fix keeps imports
  consistent; std opaque constructors are E0197; refinements are not constructors; N-21 narrowed
  to a type's own constructors; N-25's fix is namespace-aware; 003 and 008 re-authored; gaps
  N-31, N-32 and the `impl I for T`, `foreign fn`, prelude and dependency replacement readings
  recorded. MINORs fixed: `m.T` as a path base falls back to a constructor, fix title follows
  DOC-SPEC 5's "rename the call", pins added. Not taken: cutting deprecation into its own
  slice; the task scopes it here, and N-27 says slice 008 replaces the comparison.
- rust-reviewer (review, 0dbab94): fix-then-ship — 2 MAJOR fixed in bcddb7b: methods of `impl I
  for T` and of non-path impls no longer share a key with `T`'s own (case 015); a function
  declared in two `impl` blocks is E0196. MINORs fixed: indexed unknown-name list, `render` in
  source order through `Import.name`, `Builder.owner` and the clippy allow removed, no
  `usize::MAX` sentinel, impl node kept in `Item.owner`, std table unit tests, richer signature
  pins. Narrowed, not fixed: several renames through one import leave it for E0162.
- spec-reviewer (review, 0dbab94): fix-then-ship — 4 MAJOR fixed: a bound gets no qualify fix
  (N-30); a `pub` deprecated function's replacement on a private type of this module is E0171;
  a dropped type keeps its variants and dropped names resolve, so E0196 has no E0199 cascade;
  cascade pins added (141, 144, 139's test, 146). MINORs fixed: private-type message, std
  constructor message (covers resource types), code texts, foreign resource type pins, N-24 and
  N-29 recorded for the user. Deferred to slice 008 (VIS-1): an opaque sum's name used as a value
  (`m.State`), and calls on refinements (`Positive(3)`).
- User rulings (2026-12-01) on N-20, N-24 and N-29 to N-32 applied: TrapKind variants in the
  prelude, `std.c` trimmed, qualified bounds in the parser and resolver, and E0170's fix adds
  the missing import.
- Spec revs 215 and 221 took in these rulings and N-2, N-8, N-14, N-15, F-1, F-20, F-26:
  E0196–E0199 are no longer provisional; `import app.pricing.lookup` (a path naming an item) is
  E0160, as rev 221's DOC-SPEC 7 words N-14 (`check/1017`); spec example 010 now formats.
- rust-reviewer (review r2, e007bb3): fix-then-ship — 1 MAJOR fixed: an added import lands after
  a line's trailing comment, and a replaced import takes its whole line. MINORs fixed: one shared
  `fmt::import_key`, `apply_edits` makes an identical edit once (unit test), more 147 pins, a
  comment on `cannot_import`'s conservative check.
- spec-reviewer (review r2, e007bb3): fix-then-ship — 1 MAJOR fixed: the import a fix drops no
  longer blocks the import it adds (147 `charge.agl`). MINORs fixed: the FieldExpr row, N-24's
  cost, repeated imports recorded, `c.Int32`/`c.Int64` in parse/0002, 011, 032 and fmt/0013 now the
  prelude's `Int32` and `Int`. Cycle argument confirmed.
