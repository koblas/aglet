# 634: Attributes and @deprecated migrations

**Implements:** DOC-SPEC 5 "Attributes" and "Deprecation" (rev 801), grammar `Attribute`/`AttrArg`
(section 2), `api.agli` format (section 4), formatter "Layout and rewrites" (section 14); handoff
notes D-56, D-57 (rev 196), which replace D-29. **Status:** built

## Scope

One change, as D-56 asks: the attribute form with its five rules and four names, the safe fix for
the old spellings, and D-57's body-as-migration. Supersedes #579 (the replacement-signature message
goes away with the replacement). Out of scope, unchanged by this slice: the `@noalloc` check
(`contract-allocation-forbidden`, not built), budget semantics and `agl bench` (not built), the
`test-bench-misplaced` rule (kept as is), deprecating variants and fields (spec: not in 0.1).

## Design

**Lexer** (`agl-syntax/src/token.rs`, `lexer.rs`). New `Punct::At` for `@`. `Keyword::Deprecated`,
`Noalloc`, `Budget` removed: the three words lex as `Lower` (rule 5). `use`, `time`, `allocs`,
`bytes`, `copied` are already plain words.

**Parser** (`parser/items.rs`, new `parser/attrs.rs`). `Attribute = "@" lower ["(" AttrArg {","
AttrArg} [","] ")"]`, `AttrArg = [lower ":"] Expr`; nodes `SyntaxKind::Attribute`, `AttrArg`.
`item` parses doc lines, then `{ Attribute NL }`, then the item. The attributes stay children of the
item node, as doc lines do. `member` (impl bodies) does the same. In a block, a statement position
that starts with `@` parses the attributes, reports them, and goes on with the statement. Empty
parens `@x()` parse (the check reports them). The old `Clause` alternatives for `noalloc` and
`deprecated use`, and `bench … budget(...)`, are still parsed, as words, only to report them
(below); `SyntaxKind::Budget` and `FnPath` survive only for that.

**Placement and order.** Doc lines and attributes may interleave above a declaration; the
formatter prints doc lines first, then attributes in table order (rule 4: layout). An attribute
followed by its declaration on the same line (`@noalloc fn f()`) parses; the formatter breaks the
line (AT-14). Misordered attributes are a layout difference like any other. `@` in expression
position, on a record field or a variant, or with nothing after it to end of file or `}`, is
`syntax-attribute-forbidden`.

**Attribute check** (new `agl-syntax/src/attrs.rs`, run by the parser on each attribute list, so
`agl fmt` and `agl check` see the same diagnostics). Per attribute, first match wins, one
diagnostic per attribute:
1. Name not in {deprecated, noalloc, budget} → `name-attribute-unknown` on the name, with the
   nearest known name as a hint when within edit distance 2. Its arguments are not checked.
2. Wrong host → `syntax-attribute-forbidden`. Hosts: `deprecated` on a fn (module level or in any
   `impl`) or a type; `noalloc` on a fn; `budget` on a bench. Any attribute on a statement, an
   interface member, an `interface`, `impl`, `let` constant, `foreign` item, or with no
   declaration after it, is forbidden. A second attribute of the same name on one declaration is
   forbidden (AT-2). `@deprecated` on a function inside `impl I for T` keeps
   `name-impl-deprecation-forbidden` (MD-1) and is reported by the checker as today.
3. Arguments → `call-attribute-arguments-mismatch`: empty parens are a mismatch for every
   attribute (one spelling, INV-8); `deprecated` takes nothing or one unlabeled plain string
   literal (AT-12); `noalloc` takes nothing; `budget` takes
   one or more labeled arguments from `time`, `allocs`, `bytes`, `copied`, each at most once. A
   bench with no `@budget` gets the same name on the bench's name (AT-3).
The *values* of budget arguments are checked in the checker (`FnCx::Bench`, where the old
`Budget` nodes were typed): `time:` a `Duration`, the others `Int`, each a constant in the sense
of a `let` constant's initializer (rule 3), reusing that check. A non-constant or wrongly typed
value is `call-attribute-arguments-mismatch` (`@budget(time: f(io))`, `@budget(time: 5)`), not a
type error.

**Stale spellings** (parser, `syntax-attribute-spelling-stale`, one per stale clause, each with a
safe fix built from the syntax tree):
- `noalloc` clause → delete the clause, insert `@noalloc` on its own line above the item (after
  doc lines, at the item's indentation).
- `bench "n" budget(a: x, …)` → `@budget(a: x, …)` above, `budget(...)` removed.
- `deprecated use R` → `@deprecated("use R")` above, clause removed, body kept (AT-8): the
  function keeps computing what it computed. `deprecated` with no `use` → `@deprecated`.
- The fix is offered only when its result is valid: no fix where the attribute would be
  forbidden (an interface member, a `foreign fn`, `@deprecated` inside `impl I for T`); where the
  declaration already has the attribute, or for a second stale clause, the fix only deletes the
  clause.
After the report, the declaration is treated as carrying the attribute, so no cascade follows.

**Deprecation** (`agl-check`: `deprecate.rs` loses the replacement resolution and E0171-family
signature check; `scope.rs` `deprecated_use` and `member.rs` `deprecated_method` build an inline
fix instead of a `Rename`). `Deprecations` records per function: the message, and, when the body is one expression or one
`return e`, the migration `Inline { body expr, params: Vec<(name, label, mode)>, refs }`, where
`refs` lists every item, field, constructor and method the body names with its owner module and
visibility. Condition 1 is decided at each use: every entry of `refs` must be visible from the
*caller's* module (visibility is per module; an opaque type's fields, a private helper, count).
No fix at all (AT-11) when the body contains `?`, or a `return` other than the outer one, since
inlined they would leave the caller.
At a use (outside test files): `name-function-deprecated`, its text carrying the message. Fix:
- Text substitution over the body's source: each name token resolving to a parameter (including
  `self`) is replaced by its argument's text, matched by position then label; an argument that is
  not atomic (name, literal, call, field, index, paren) is wrapped in parens; so is the whole body
  when not atomic and the call sits inside an operator. Items the body names are qualified for
  the caller through the existing `Rename`/`settle_renames` import handling (adds the import the
  file lacks).
- **Safe** only if the body has no numeric literal outside a call argument (a literal typed by
  the result type would retype at the call site: `fn z() -> Int32 { 0 }`; AT-11 sends such a
  body to review), and when every argument is pure (AT-4: a literal, a local or `self`, a constant, or a field
  access on a pure value) or each parameter occurs exactly once, in declared order, and no
  occurrence sits under a lambda, a match arm, an `if`/`else` branch or the right of `&&`/`||`
  (AT-5). Otherwise **review**: `let p = arg` lines, in written order, inserted before the
  statement holding the call, with fresh names (AT-6: a name that is not bound or used anywhere in
  the enclosing function, so #631's same-block rebinding cannot arise), and the body inlined over
  those names. No review fix when the call is not inside a block statement (a constant
  initializer, a contract clause, a loop condition); a safe fix there is still offered (AT-7). No
  fix at all for a non-call use (`xs.map(old)`) or a parameter with a mode (`mut`/`take`).
- **Capture** (AT-9): no fix when a name the body resolves to an item is bound locally at the
  call site (#627 lets a binding shadow a visible name), or when a free name of an argument's text
  is bound by a binder inside the body (a lambda parameter, a match or `let` binding), or when a
  qualifier the fix would import clashes with a local name (as N-29). The diagnostic still
  carries the message.
- Uses inside the body of another `@deprecated` function are not exempt (AT-13): the spec says
  any use, and the fix inlines the later migration into the earlier body, so chains settle.
- Calls into a dependency use the body as loaded from that dependency, which `api.agli` now shows.
  A body naming a non-`pub` item gets a fix inside its own package and none in a dependent.
**Deprecated type**: `@deprecated` or `@deprecated("m")` on a type (AT-10: the message stays
optional, as the table gives it for every host). Every use of the type name outside its own
declaration, its own `impl` headers and bodies, is an error, test files exempt as for functions
(AT-1), no fix (AT-1: name
`name-function-deprecated`; the spec table has no type-specific name).

**Fix plumbing.** `agl fix` (`main.rs` `fix_package`) applies the fixes of every diagnostic in the
check report, parse diagnostics included, so the stale-spelling fix needs no new plumbing. `agl fmt`
on a file with an old spelling reports the parse error and leaves the file, as for any syntax
error; `agl fix` is the route (D-62).

**Formatter** (`fmt/build.rs`, `fmt/clauses.rs`). Attributes print after doc lines, one per line,
sorted by table order (deprecated, noalloc, budget; unknown names after, in written order);
arguments laid out as a call's. Never rewrites old spellings (D-62). Old clause layout code goes.

**api.agli** (`api/mod.rs`, `api/diff.rs`). Attributes print above the header in canonical order.
A deprecated function prints its body (formatter layout) when it has a migration whose `refs`
are all visible outside the module (pub items, pub fields); otherwise the header only, so no
private name leaks. `--diff`: adding `@deprecated`, or changing a deprecated function's body, is minor
(`without_deprecation` strips the attribute line and the body).

**Registry**: add the four names; retire `name-deprecated-replacement-invalid` and
`syntax-deprecated-clause-duplicate` (rows in `docs/diagnostic-names.md` updated).

## Errors and recovery
Every attribute diagnostic leaves the declaration parsed as if the attribute were absent (unknown,
forbidden, bad args) or present (stale spelling). Must not emit: a parse error for the item after a
bad attribute; `name-binding-unused` for a parameter used only in a replaced body; a second
deprecation error for a use already reported.

## Spec gaps (rows in docs/decisions.md, prefix AT-)
- AT-1 Uses of a deprecated type report `name-function-deprecated` (no type name in DOC-SPEC 14);
  own declaration and own `impl` headers exempt. Ruling issue opened for the name.
- AT-2 Repeating an attribute is `syntax-attribute-forbidden` (rule 4 says one per line, in
  order; the table allows each once).
- AT-3 A bench without `@budget` is `call-attribute-arguments-mismatch` (a bench "must have one";
  no budget = no limits, as `@budget()` with none).
- AT-4 Pure argument: literal, local, `self`, constant, field access on a pure value.
- AT-5 "Used once in declared order" counts source occurrences; one under a lambda, match arm,
  branch or short-circuit right side does not count as once.
- AT-6 Review fix let names: the parameter name, suffixed `_2`, `_3` … when visible at the site.
- AT-7 No fix for a call outside a block statement, a non-call use, or a moded parameter.
- AT-8 Stale `deprecated use R` fix keeps the body and writes `@deprecated("use R")` (design
  review: replacing the body changes what un-migrated callers compute, and the parser cannot
  resolve `R`).
- AT-9 Capture: no fix when the inlined text would resolve differently at the call site.
- AT-10 `@deprecated` on a type takes an optional message, as on a function.
- AT-11 No fix for a body with `?` or an inner `return`; a body with a numeric literal outside a
  call argument gets a review fix, not a safe one. D-57's safe rule misses both (ruling issue).
- AT-12 The `@deprecated` message is a plain string literal (rule 3 allows a name or call; a
  message has no use for either).
- AT-13 A use inside another deprecated function's body is not exempt.
- AT-14 Doc lines and attributes may interleave, and an attribute may share its declaration's
  line; both are layout, which the formatter canonicalises.
AT-1, AT-3 and AT-11 go to one `ruling` issue.

Fix pass (rulings on #643): AT-11 widened, a context-typed literal (number, `[]`, `None`) from
the body or an argument that is not a whole call argument means no fix; AT-17 a call in the body
ending before the last parameter occurrence makes the once-in-order fix review; AT-18 a parameter
the body never uses gets a fix only for a literal argument; AT-19 a deprecated function's call to
itself is not a use. Also: AT-6 `let` names are claimed per enclosing function across both passes
(`inline::Names` in `Deprecations`), never take a body binder, and `self` binds as `receiver`; AT-7
no review fix in a later `else if` condition, no fix for a call whose arguments do not fit the
declaration or, inside a placeholder, whose inlined text holds a string literal. Type paths and
constructor patterns in the body are refs; `Self` or a type parameter there means no fix. A
multi-line body is reindented to the call's line. The method fix adds imports as the function fix
does (`inline::texts`, `scope::import_edits`). `api.agli` prints the shown body without comments
and with canonical qualifiers.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| parse/0 attributes-on-items | accepts | grammar, three hosts, doc then attrs, words as names (rule 5) |
| parse/1 attribute-unknown | rejects | name-attribute-unknown + hint |
| parse/1 attribute-forbidden | rejects | statement, interface member, const, @budget on fn, @noalloc on type, repeat (AT-2) |
| parse/1 attribute-arguments-mismatch | rejects | each attribute's argument shape; bench without @budget (AT-3) |
| parse/1 attribute-spelling-stale | rejects | the three old spellings |
| fix/1 stale-spellings-rewritten | fix | safe fix output for each spelling (AT-8) |
| fmt/0 attribute-order | fmt | order, doc lines, arg layout |
| check/0 deprecated-in-tests | accepts | test-file exemption; deprecated fn's own body |
| check/1 deprecated-message | rejects | message in diagnostic; body not single expr → no fix |
| check/1 deprecated-type | rejects | type uses (AT-1) |
| fix/1 deprecated-inline-safe | fix | pure args; params once in order; method; qualified + import |
| fix/1 deprecated-inline-review | fix | lets in order, fresh names (AT-5, AT-6) |
| check/1 deprecated-no-fix | rejects | value use, moded param, `?` body, inner return, private helper / opaque field from another module (AT-7, AT-11, condition 1) |
| fix/1 deprecated-inline-return | fix | `return e` body; safe fix in a const initializer (AT-7); literal body → review (AT-11) |
| check/1 attribute-values | rejects | `@budget(time: f(io))`, `@budget(time: 5)` |
| parse/1 attribute-forbidden-places | rejects | expression position, field, variant, foreign, impl, interface, `@` at EOF |
| fmt/0 attribute-layout | fmt | attribute above doc line, misordered, same line as decl (AT-14) |
| check/0 deprecated-type-own-uses | accepts | own declaration and impl, test file, no message (AT-1, AT-10) |
| fix/1 stale-on-forbidden-host | fix | stale clause on interface member/foreign/impl-for: no fix; already-attributed: delete only |
| fix/1 deprecated-capture | rejects | local shadows a body item; argument captured by a lambda (AT-9) |
| check/1 deprecated-dependency | fix | dependent package call: fix from the dependency's body, import added; body naming a private item → no fix there (builds on check/1471) |
| api/0 deprecated-body-shown | api | attribute + body; noalloc; type message; diff minor |
Existing cases with old spellings (≈60) are rewritten to the attribute form; parse/0040, 1067,
1070, 1075 become stale-spelling cases; lex/0002 drops the three keywords. `@` stops being `lex-character-invalid`: lexer test
`unexpected_runs_report_once` (`@@@@ x`), lex/1018-unexpected-character and lex/1029-unexpected-run
switch to another invalid character. check/1471 is re-blessed (#579 text gone).

## Build phases
A: lexer, parser, attribute check, formatter, stale-spelling fix, the old-spelling cases flipped.
B: inline migration, capture, deprecated types, dependency calls. C: `api.agli` and `--diff`,
registry and `docs/diagnostic-names.md`, `guide.md`.

Round-2 closing fix: AT-11 restated (context-typed body or argument, incl. generic variants, gets a fix
only at a site whose expected type is the declared result type); no fix inside an f-string placeholder
when the inlined text holds a string, a brace or a line break (IMP-7). Left open: #653.

## Review
- spec-reviewer (design, 40b79c03): fix-then-ship — 7 MAJOR folded into the note at fbb124fa (AT-8 reversed: keep the body)
- spec-reviewer (review, 0c5bf728): fix-then-ship — 8 MAJOR fixed in 4b6bdbe2, 3 MINOR fixed; budget evaluation deferred (#651)
- rust-reviewer (review, 0c5bf728): fix-then-ship — 6 MAJOR, 3 MINOR fixed in 4b6bdbe2
- spec-reviewer (round 2, f89e0cf0): fix-then-ship — 2 MAJOR fixed in b321e71c; remainder #653
- rust-reviewer (round 2, f89e0cf0): ship

## Seen, not filed
- `Names::with` falls back to no fix on re-entry (`try_borrow_mut`); safe, but would hide a re-entrancy bug.
- `api.agli` prints derived lines before a shown deprecated body; the spec is silent.
