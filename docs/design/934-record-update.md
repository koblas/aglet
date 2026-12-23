# 934: record update

**Implements:** DOC-SPEC 2 (`Args`), 7 "Record update" (rev 858, D-85). **Issue:** #934.
**Status:** built

## Scope

`Config(port: 8080, ..base)`: parse, format, check, `agl run`, `agl build`, `agl explain`, docs.
Not here: the invariant check on the result (#937). It goes at the hook named under *Lowering*.

## Design

**Syntax.** A new node `ArgRest = ".." Expr`, a child of `ArgList` beside `Arg`. It is its own
kind, not an `Arg` with dots, because most readers of a call's arguments filter on `Arg` and
match them to parameters. `exprs.rs::args` reads it wherever an argument may start, and reports
a misplaced one the way `patterns.rs` does for `..` in a pattern. `..<` and `..=` stay
`syntax-range-value-forbidden`, and so does the `..` of `f(a..b)`.

**Formatter.** `..base` is one list item: no space after `..`, and a trailing comma when the list
is broken, as the grammar allows.

**Checker** (`infer.rs::match_args`). For a call with an `ArgRest`:

1. The callee must be the constructor of a record type (`RecordDef`, or a std record). Anything
   else is one `call-arguments-mismatch`, `old(n, ..c)` included (`old.rs` filters on `Arg` and
   would see one argument). A callee that did not resolve adds nothing.
2. The written labels must be a subsequence of the declared fields.
3. The base is matched as one more argument, after the written ones, whose parameter has the
   call's result type. It is so in every place that pairs arguments with parameters: `expects`,
   `open_arg_joins`/`close_arg_joins` (a type parameter joins over the base too, or
   `Pair(left: "s", ..p)` with `p: Pair<Int>` would pass), `plan_call_site`, `path_args` and
   `feed_mismatched_args` (a bad base feeds the result, so no `type-annotation-missing` follows).
   So the base also decides type parameters that only unchanged fields use.
4. Every field written: `call-update-rest-unused`.
5. The record is declared `resource type` (a std record: one that holds a resource): one
   `call-arguments-mismatch`. No other record can hold a resource: the field, or the type argument
   that puts one there, is `resource-storage-forbidden` already, and the update adds no report. A base that holds
   a resource is dropped from the flow pass unreported: it is not checked against a loan, need not
   be finished, and is not consumed for a later use, so no `resource-*` report follows it.

One report per call, the first that holds of 1, 5, 2, 4, then a base of another type (3): the fix
of an earlier one removes `..base`, or changes what it must be.

The base is read, not given away: it can be used afterwards. It is the last position of the call
for `call-arguments-overlapping`, a read. `@noalloc`, captures, intervals, name use and `?` see it
as they see any argument's expression. Checks on what a constructor stores (`expected_second_class`)
use every field of the type, not only the written ones.

Every walker of `ArgList` is audited: those that take all its children (`match_args`, the
`ArgList` exit in `infer.rs`, `linear.rs`, `capture.rs`, `interval.rs`, `convert.rs`, `join.rs::held`,
`wrapped.rs`) and those
that filter on `Arg` (`lower/body.rs`, `scope.rs`, `inline.rs`, `old.rs`), which must not lose the
base where they walk for effects.

**Lowering.** A new IR node, built in one place (`lower/body.rs::record_update`):

```rust
/// Record `ty` with `fields` (declaration index, value) evaluated in order, then `base`;
/// every other field is `base`'s.
Expr::Update { ty: TypeId, targs: u32, fields: Vec<(u32, Expr)>, base: Box<Expr> }
```

`let` temporaries and a `Construct` would need no new node, but the LLVM emitter types an argument
from the field it fills (`construct` passes `want`), and a `let` has no such type: `None` or `[]`
would not build. In both backends the written values are held until the record is built, the base
is evaluated after them, and each unchanged field is retained (shared, not deep-copied). A base
made for the update is released after. An early exit in the base (`..load()?`) releases the
written values. **#937's hook:** `record_update` is the only maker of `Expr::Update`, and its
result is where the invariant check wraps.

## Errors and recovery

| Input | Diagnostic | After it |
| --- | --- | --- |
| `Config(..b)` | `syntax-rest-pattern-misplaced`: a field is written before it | node kept |
| `Config(..b, port: 1)`, two bases | `syntax-rest-pattern-misplaced`, once per call | node kept |
| `Config(port: 1, ..mut b)`, `..take b` | `syntax-token-unexpected` at the mode (RU-6) | node kept |
| `Config(port: 1, ..)` | `syntax-token-unexpected`: expected a value after `..` | node kept |
| `f(1, ..b)`, a variant, a newtype, a method, a conversion, a function value | `call-arguments-mismatch` | base typed with no expectation; the call has its result type |
| unknown, repeated, misordered or unlabelled field | `call-arguments-mismatch`, no fix | base still expects the type |
| base of another type | `type-value-mismatch` at the base | |
| resource type | `call-arguments-mismatch` | no resource report on the base |
| every field written | `call-update-rest-unused` | |
| opaque type outside its module | `name-constructor-private` alone (it exists already) | |

## Spec gaps

- **RU-1 `call-update-rest-unused`.** Not in the section 14 table (section 16 lists it).
  Registered as provisional under the name section 7 gives. The fix removes `, ..base`: safe when
  the base is a place and the record type is not generic, review otherwise. A computed base may
  have an effect, and the base of a generic record may decide its type arguments
  (`Pair(left: 1, right: 2, ..p)` with `p: Pair<Int32>`). A
  one-field record is always this error: any update of it writes every field.
- **RU-2 misplaced `..base`.** Section 14 has no name. `syntax-rest-pattern-misplaced` already
  says "last, and after at least one"; its text now covers both places. One meaning, one code.
- **RU-3 no update form for this callee.** Section 7 allows only record types and never a resource,
  and names no code. `call-arguments-mismatch`: the arguments do not fit what is called.
- **RU-4 field order.** Section 7 is silent; section 4 has fields in declaration order at a
  constructor, so the written ones keep that order (INV-8, one spelling).
- **RU-5 type arguments.** "`base` has the record's own type" is read as the same instantiation.
- **RU-6 no mode on the base.** The grammar has none; it is a read, and overlaps as one.

## Conformance plan

| Case | Kind | Pins |
| --- | --- | --- |
| `parse/0058-record-update` | accepts | tree; trailing comma; a call with a base inside a base |
| `parse/1192-update-rest-misplaced` | rejects | RU-2: no field, not last, twice; `..` with no value |
| `fmt/0038-record-update` | accepts | spacing; broken list |
| `check/0164-record-update` | accepts | issue's example, generic record, base used after, own-module opaque, `pub` record of another module, std record, closure over the base, `@noalloc`; a lambda field typed by the base |
| `check/1548-update-not-a-record` | rejects | RU-3: function, method, variant, newtype, function value, prelude `Some`; a deprecated function, whose fix is withheld |
| `check/1555-update-old` | rejects | `old(n, ..c)` in a contract |
| `check/1556-update-base-joins` | rejects | step 3 under a `let` with no type: `Pair(left: "s", ..p)`, an `Int` beside `Pair<Percent>`, `..5`, `..missing`: one report each |
| `check/1549-update-fields` | rejects | unknown, repeated, misordered (RU-4), unlabelled; the one field of a record labelled, or written twice |
| `check/1550-update-base-type` | rejects | another record; another instantiation (RU-5) |
| `check/1551-update-resource` | rejects | resource record; a parameter that may be one; no cascade |
| `check/1552-update-opaque-elsewhere` | rejects | one report |
| `check/1553-update-rest-unused` | rejects | RU-1, one-field record included; safe and review fixes; precedence over a base of another type |
| `check/1554-update-base-checks` | rejects | overlap both ways: a field changes the base, the base changes what a field reads (RU-6); base that allocates in `@noalloc`; unknown name in the base |
| `fix/0028-update-rest-unused` | accepts | the safe fix |
| `agl-run/0194-record-update` | run, build | order of effects with the written field after an unchanged one; base unchanged; `None`, `[]` and a literal written; base a call result; `c = C(n: c.n + 1, ..c)`; nested update; generic; module constant; std record |
| `check/1557-update-one-report` | rejects | the precedence of the reports; no fix that would delete a comment |
| `check/1559-update-base-from-result` | rejects | `..c?` where only the error side of `c` holds a resource: a right update, and the rules for `c` still apply |
| `check/1558-update-resource-base-one-report` | rejects | RU-3: no loan, consumed, unfinished or capture report beside the one that rejects the update; a field that holds no resource, and another use in a closure, still have theirs |
| `fmt/1050-record-update-spacing` | rejects | the spacing the formatter restores |
| `agl-run/0199-update-shapes` | run, build | function values, boxed fields, a generic function, a match arm, a closure, `ensures`, a base that returns, a `Trap` |
| `agl-run/0195-update-base-exits` | run, build | `..load()?` that fails after a heap field was made; a written field that returns |

`agl-run/0194` also pushes to a shared list field of the result and of the base: neither sees the
other's. `crates/agl/tests/work.rs` pins that an update copies no list buffer, and the first push
after it copies one. The leak check of the build suite runs on both `agl-run` cases.

## Seen, not filed

- `Add.add(p, p, p)`, and so `Add.add(p, ..p)`, gives two reports for one call
  (`call-method-receiver-missing` and `call-arguments-mismatch`).
- `agl build` refuses `todo` everywhere, so `Config(port: 1, ..todo)` runs only under `agl run`.

## Review

- spec-reviewer (design, dc13917a): fix-then-ship — 5 MAJOR and 3 MINOR, all fixed in the note
- spec-reviewer (review, d3862c1f): fix-then-ship — 2 MAJOR (a rejected resource update also got a loan, consumed or capture report; no case for it), fixed in 96864f1e
- rust-reviewer (review, d3862c1f): fix-then-ship — the same MAJOR, 1 MAJOR (branches no case reaches), 1 MINOR (the diagnostic index reset for each faulty update), fixed in 96864f1e
- spec-reviewer (round 2, ad0a16d8): fix-then-ship — 1 BLOCKER (`..c?` over `Result<Config, Conn>` dropped `c` unreported, so a resource could be finished twice), fixed with `check/1559`
