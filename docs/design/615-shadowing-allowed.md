# 615: Shadowing is allowed

**Implements:** DOC-SPEC 7 "Bindings and assignment" (rev 569, D-50, DELTA-25), E0160, E0161.
**Amends:** design 006 (Activation, line 112 on), decisions N-10 wording. **Status:** built

## Scope

A `let`, a `var`, a parameter (of a `fn`, a `law` or a lambda) or a pattern binding may reuse
any visible name: a local, a parameter, a module item or an imported module. The new binding is
the name's meaning from its declaration to the end of its block; the outer meaning is visible
again after. Rebinding in the same block is allowed (`let x = 1` then `let x = x + 1`).

Still E0160 (`name-shadowing-forbidden`): one name bound twice in a single binding form (one
pattern, or one parameter list); a type parameter that reuses a visible type's name (unchanged,
IM-6); a prelude name cannot be redefined. A type parameter is the one upper-case binding, so
"prelude name" reaches it: `fn pick<Some>` is E0160 like `fn pick<Int>` (SG-5, new: today
only prelude types and interfaces are caught). An item that redefines a prelude name stays E0196
`name-prelude-redefinition-forbidden` (N-20, `check/1038-redefine-prelude`). A binding shadowed
before it is read is E0161, like any other; a parameter never is (N-5, SG-7).

Not in scope: an import alias equal to a module item (`imports.rs:237`, `check/1117`, `check/1017`
third import) is two module-level meanings in one scope, not a binding in a block; it stays E0160
unchanged until ruling #618 (SG-4). `import a.b.item` stays `import-item-forbidden`.

## Design

All in `agl-check/src/scope.rs`; the type pass, lowering and the interpreter already resolve a
use through `Resolved.locals` (binding id → frame slot), so they need no new lookup.

- **Binding form.** `Binding` gains `form: u32`, the node of the binding form that introduced it:
  the nearest open `FnDecl`/`LawDecl` (for `Param`), `Lambda` (for `LamParam`, and for patterns in
  a lambda's tuple parameter), `MatchArm`, `SelectArm`, `LetStmt`, `VarStmt`, `ForStmt`,
  `WhileLetStmt`, `GuardStmt`, `GuardElse`, or, for an `IsPat`, the form of its enclosing pattern (there is no `is` expression).
  A signature's parameter list (`FnSig`, `foreign fn`) binds nothing (N-10) but is still one
  parameter list: a repeated name there is E0160 too (SG-6, new). A
  guard's pattern and its `else` name are two forms: the else name is visible only in the else
  block and the pattern only after the guard, so `guard let Ok(n) = e else n { … }` is legal.
- **`activate`.** Clash only when the innermost visible binding of the name has the same `form`.
  The module-item and import branches go away. Otherwise push onto `visible` and the current scope,
  as today; `pop_scope` restores the outer meaning and reports E0161 for an unread binding,
  so a binding shadowed in its own block before a read is reported when the block closes.
- **Dropped binding** (same-form clash only) keeps today's handling: in scope to mark its uses
  `Resolved.shadowed`, never reported unused, uses resolve to the first binding.
- **Locals hide modules in value position.** `a.f()`, `a.b` and `a.T(…)` with a local `a` visible
  are field or method access on the local (`dotted_qualifier`, `field_expr`, `import_target`
  already look at `visible` first). The receiver-freezing check (`frozen`, ~line 2398) and any
  other lookup of `imports.by_name` or `table.lower` reached from a value `NameExpr` must check
  `visible` first. Qualifiers in type position (`PathType`), constructor patterns (`CtorPat`),
  bounds and `FnPath` name modules only: a local is never a namespace there (SG-2).
- **Message.** Same-form clash: "`x` is bound twice in this pattern" or "… in this parameter
  list", related span at the first. `type_param_clash` wording keeps "there is no shadowing" off:
  "`T` is already a type of this module: rename the type parameter".
- **Code text.** `name-shadowing-forbidden` is narrowed, not renamed or retired: names are stable
  once released (DOC-SPEC 14), and the remaining causes are still a name reused where it must not
  be (SG-1). Its summary and explain text (`agl-syntax/src/codes.rs:376`) are rewritten to the
  three causes; `docs/diagnostic-names.md:298`, `docs/toolchain/diagnostics.md:94` follow.
- **Fixes that write a name at a use.** A fix that writes a bare lower-case name or qualifier
  where a local of that name is visible would rebind the use to the local. The E0155 fix
  (`std.string.debug` → `string.debug`, scope.rs ~1283) is offered only when no local named
  like the qualifier is visible there; the E0170 rename and every other fix that writes a
  qualifier or a bare function name at a use get the same guard (`check/1497`).
- **Fixes.** `cannot_import` (no import fix when a local of that name exists) and `test_fns.rs`
  `free` (rename avoids a local's name) stay conservative: they now avoid confusion, not an error.
  The formatter has no name logic. E0161's fix on a shadowed-before-read `let` is unchanged
  (review, `_`).

## Errors and recovery

E0160 same-form: drops the second binding; no E0161 on either, no type cascade on uses
(`Resolved.shadowed`). E0161 on a shadowed unread binding: one per binding, at block end. An
import whose only mention was a shadowing binding is now unused: E0162 (`check/1015`).

## Spec gaps

- **SG-1** Name: narrow `name-shadowing-forbidden` to the remaining causes (DOC-SPEC 14 stability).
- **SG-2** A local hides a module only in value position; type paths, constructor patterns,
  bounds and deprecation paths always name modules.
- **SG-3** "Single pattern or parameter list" = one binding form as listed above; a lambda's tuple
  parameters and plain parameters are one list; a match arm's pattern is one form, so `a | b`
  alternatives (if any) are one form.
- **SG-4** Import alias equal to a module item stays E0160: not a binding in a block. DOC-SPEC 7's
  list is closed, so this is ruling #618.
- **SG-5** "A prelude name cannot be redefined" (E0160) reaches type parameters, the one
  upper-case binding: any prelude name, constructors (`Some`, `Ok`, `Less`) included. Items keep
  E0196 (DOC-SPEC 14's row).
- **SG-6** A repeated name in a signature's parameter list (`FnSig`, `foreign fn`) is E0160,
  though those parameters bind nothing (N-10).
- **SG-7** A parameter shadowed before it is read is not E0161: parameters are never reported
  unused (N-5), and "like any other" keeps that.

The notes tab's IMP-14 ("No shadowing") and IMP-26 ("a local cannot share a name with an
imported module") in the cached rev 154 contradict DOC-SPEC 7 rev 569; DOC-SPEC is normative.
Decisions CL-6, TN-6 and PK-1 cite E0160 as a reason in passing; they are not amended here.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/0139-shadow-local | accepts | inner `let x` over outer, outer after block, rebinding `let x = x + 1`, `var` over `let` and back |
| check/0143-shadow-parameter | accepts | param named like its fn, `let` over param, arm over param, lambda param over local, test-file lambda param over item, param shadowed before read (SG-7) |
| check/0144-shadow-module-item | accepts | local over a sibling file's fn, `let helper = helper()`, fn again after block, local closure called over fn |
| check/0145-shadow-imported-module | accepts | param and `let` over an import, `string.len()` on the local, module after block |
| check/0146-shadow-guard-and-loop | accepts | guard `else problem` over a local, `for x` over a local, guard pattern `n` and `else n` (SG-3) |
| check/0147-local-hides-module-value-only | accepts | type path and constructor pattern under a local of the module's name (SG-2) |
| check/1013-shadow-parameter | rejects (narrowed) | `fn add(a; a)`, lambda `fn(x, x)`, interface signature `by, by` (SG-6) |
| check/1016-shadow-pattern-and-closure | rejects (narrowed) | `let (a, a)`, `Some((n, n))`, lambda `fn((b, b))`, `fn(a, (a, b))` (SG-3) |
| check/1059-no-type-cascade | rejects (rewritten) | `let (x, x)` then `x + n`: one E0160, no type cascade |
| check/1103-test-file-item-used | rejects (E0160 gone) | local `helper` hides the test-file item: no E0801, no E0160 |
| check/1015-shadow-imported-module | rejects (E0162 now) | import mentioned only by a shadowing param |
| check/1495-shadow-before-read-unused | rejects | E0161 for a rebinding before read and for an outer binding only read under a shadow |
| check/1496-type-param-prelude-name | rejects | `fn pick<Some>`, `type Box<Ok>` (SG-5) |
| check/1497-dotted-qualifier-under-local | rejects | E0155 under a param named like the qualifier: no safe fix |
| check/1498-assign-through-shadow | rejects | E0400 on the inner `let`, outer `var` still assignable after |
| check/1086, 1150, 1117, 1017, 1038 | reject (unchanged) | type parameters, alias (#618), item import, prelude item |
| check/0148-deprecation-path-under-local | accepts | a `deprecated use rates.rate` path under a parameter `rates` (SG-2) |
| check/1499-qualify-fix-under-local | rejects | E0170 and E0199 under a hiding local: no fix, message names the hiding local (SG-8) |
| check/1500-shadow-over-dropped-twin | rejects | an inner shadow over a dropped twin keeps its type errors |
| check/1501-deprecated-import-fix-past-other-local | rejects | a local in another function no longer blocks E0170's add-import fix |
| check/1502-bound-twice-in-each-form | rejects | `foreign fn`, `law`, `for`, `while let`, guard pattern repeats |
| check/1503-withheld-qualifier-leaves-import-unused | rejects | an import reached only by a withheld fix is E0162 |
| agl-run/0006-shadowing-values | runs | rebinding, inner shadow, outer after block, closure capture before shadow, shadowed module fn |

Cases 1012 and 1014 are deleted: their programs are legal and live on in 0139 and 0144.
`1013/src/main_test.agl` moved to 0143.

## Seen, not filed

- After E0162's fix removes `import app.quotes` in `check/1503`, E0199's "import that module and write `quotes.Priced`" branch still suggests a spelling a local hides.

- A repeated positional parameter of one type also gets `call-positional-type-duplicate` (E0310) at the same span: a separate rule, odd text.

## Review

- spec-reviewer (design, 6559805b): fix-then-ship — 7 MAJOR folded into the note before code; rulings #618, #624
- spec-reviewer (review, 46532978): fix-then-ship — 3 MAJOR (N-29 add-import fix, records, #624) fixed in 21b6eff8 and aed48aa9, 3 MINOR fixed, 1 MINOR deferred (#625)
- rust-reviewer (review, 46532978): fix-then-ship — 1 MAJOR (form coverage) and 3 MINOR fixed in 21b6eff8
- #625 (deferred MINOR) fixed later: the type pass's `.of` fix now follows SG-8 (decision SG-11).
- rust-reviewer (#625 fix, ef31bb19): ship — 1 MINOR (range start unpinned) fixed with a `let` case in check/1637, 1 MINOR (a String per local in `local_ranges`) left: not measurable now
