# 629: No rebinding in the same block

**Implements:** DOC-SPEC 7 "Shadowing is allowed" rev 592 (ruling #629, D-50 rev 179), DOC-SPEC 14 E0160 row; E0161.
**Amends:** design 615 (Scope, "Rebinding in the same block is allowed"). **Status:** reviewed

## Scope

A binding may shadow a name from an enclosing scope (an outer block, a parameter, a module item,
an imported module) but not a name already bound earlier in the same block. That is a further
E0160 `name-shadowing-forbidden` cause, next to design 615's (same binding form, type
parameter; the alias cause left E0160 with #618). Breaking: programs accepted since #627 that rebind in one block are
rejected.

Still legal: `let x` in an inner `{ }`, a loop body, a match arm or a closure over an outer `x`;
`let x = x + 1` in a function's top block over a parameter `x`; a local over a module item or an
import.

## Design

All in `agl-check/src/scope.rs`, `activate`.

- **Statement bindings.** A binding is a *statement binding* when its `form` (design 615) is a
  `LetStmt`, `VarStmt` or `GuardStmt` (the guard's pattern, not its `GuardElse` name). Every
  other form is a *header binding*: parameters (`FnDecl`, `LawDecl`, `Lambda`), `for` and
  `while let` patterns, a guard's `else` name, match and select arm patterns. Header bindings
  are activated into a scope before any statement of it runs (a loop's and an else block's
  names are put into the body `Block`'s scope on entry), so they belong to the enclosing scope
  for this rule, as DOC-SPEC 7 says of a parameter (SG-10 extends it to the other headers).
- **Check.** After the same-form check (which keeps its own message and wins), a statement
  binding clashes when the innermost visible binding of its name is a statement binding in
  `self.scopes.last()`.
- **Message.** `` `x` is already bound in this block `` at the new name, related
  `` `x` is bound here `` at the binding it would hide (the innermost earlier one). No fix: a
  rename has to touch every later use, and `var` + assignment changes the meaning when the types
  differ.

## Errors and recovery

The same-block clash, unlike the same-form one, **keeps** the new binding: it is activated and
hides the earlier one as before #629, so later uses get its type and mutability (no E0400 on
`total = …` after `var total`, no type cascade). The hidden earlier binding keeps DOC-SPEC 7's
"a binding that is shadowed before it is read is reported as unused": if it is never read it is
also E0161, a second root cause (renaming the new binding leaves it unread). That E0161's
`_` fix is Review, never upgraded to Safe by N-15: applying it also clears the E0160, and `_`
picks one reading of intent where an assignment may have been meant. A third rebinding
in the block is its own E0160, related to the second. When one pattern both rebinds a block
name and repeats its own name (`let x = 1` then `let (x, x) = p`), each `x` gets its own E0160:
"already bound in this block" at the first, "bound twice in this pattern" at the second.

## Spec gaps

- **SG-10** Which earlier bindings count as "the same block": only `let`, `var` and guard-pattern
  bindings of the same `{ }`. Header bindings (parameters, `for`/`while let` patterns, a guard's
  `else` name, arm patterns) are the enclosing scope, so `for x in xs { let x = x * 2 }` and
  `guard … else e { let e = … }` are legal. Recovery keeps the new binding. Pins: `check/0149`
  (`loops`, `parse`, `drained`, `pump`), `check/1012` (`mixed`, `unread`), `check/1014`.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/0149-shadow-enclosing-scope | accepts | inner `{ }`, loop body over loop var and over outer local, match arm pattern and arm-body `let`, closure param and closure-body `let`, param in top block, `else e` then `let e`, `while let` and select-arm binders then `let`, module fn, import |
| check/0139-shadow-local | accepts (narrowed) | `rebind` and `mixed` move to 1012; inner block kept |
| check/1012-rebind-same-block | rejects | `let x`/`let x`; `let`→`var`; `var`→`let`; `var`→`var`; #629's `mixed` (one E0160 at the second `total`, no E0400 on `total = …`); a third rebinding is its own E0160; `unread`: E0160 plus E0161 on the unread first |
| check/1014-rebind-pattern-same-block | rejects | `let (x, y)` after `let x`; guard pattern after `let n`; `let n` after a guard pattern; two `let`s in a loop body, a closure body, an arm body; `let x` then `let (x, x)` (two E0160s) |
| check/1495-shadow-before-read-unused | rejects (re-blessed) | `twice`: E0160 plus E0161; `read_first`: E0160 only; inner-block E0161 kept |
| agl-run/0006-shadowing-values | runs (narrowed) | same-block rebinding removed; inner shadow, closure capture, module fn kept |
| check/1016, 1059, 1500, 1502 | reject (byte-identical) | same-form clashes keep their message |
| other cases, examples, guide snippets, g1 tasks | unchanged | the reviewer's scan found no other same-block rebinding; any found is listed in the PR |

Text: `codes.rs` E0160 summary and explain, `docs/diagnostic-names.md:298`,
`docs/toolchain/diagnostics.md:94`, `crates/agl/src/guide.md:135` add the cause.

## Seen, not filed

## Review

- spec-reviewer (design): fix-then-ship — 3 MAJOR (E0161 kept per DOC-SPEC 7; both-causes case; while-let/select accepts) and 2 MINOR fixed in the note and cases; MINOR 3 (DOC-SPEC 14 row) done by the user at rev 592
