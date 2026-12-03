# 014: Slice 008g, SQL statements

**Implements:** DOC-SPEC 1 ("where a rule asks for a plain literal, an `f` literal is rejected
… a SQL statement (E0910)"), 13 ("A SQL statement must be a plain string literal, with values
passed separately (E0910)"), and the user's ruling T-17 (the statement is a type,
`sql.Statement`). **Picks up:** CHK-1, N-19. **Status:** built

## Scope

| In | Out |
| --- | --- |
| `std.sql` exports `opaque type Statement`; a plain literal typed `Statement` from context; E0910 for any other `String` where a `Statement` is expected; E0197 for `sql.Statement(…)`; E0163's add-`f` fix withheld from a literal typed `Statement` | `std.sql`'s functions, pools and `Tx` (DOC-SPEC 13 has no listing: STD-1). Until they are listed, E0910 fires only where a package signature or annotation names `sql.Statement`. A prelude or std call returning a string (`name.trim()`, `sql.raw(…)`) is `Unknown` and passes silently (T-2). Which operators `Statement` supports |

## Design

**`std.sql`** (`std_lib.rs`) stays open: any member resolves, as now. It gains one listed type,
`("Statement", true)`, so `sql.Statement` lowers to `Ty::Named(Def::Std("sql", "Statement"))`
and is nominal. The unit test `open_modules_list_nothing` becomes "open modules list no values
or constructors".

**E0197 in an open module** (`scope.rs::member`). Today E0197 and E0199 on std members fire
only for closed modules. A listed type of an open module now gets the closed module's opaque
check, so `sql.Statement(f"…")` is E0197 and is no way round E0910 (SQ-7). Unlisted members
stay accepted.

**Literals** (`infer.rs`). A `StringLit` whose form is `Plain` or `Block` is typed `Statement`
when its expected type is `Statement`, as an integer literal takes `Int8` from context. Every
other literal is `String`. Through an inference variable this does not happen: a literal is
`String` unless the expectation is already `Statement` when it is typed (SQ-2).

**E0910** (`infer.rs::mismatch`). Where the expected type is `Statement` and the found type is
`String`, the mismatch is E0910 instead of E0200:

| Found | Message |
| --- | --- |
| An `f` literal | "a SQL statement must be a plain literal: an `f` literal would put values into the SQL text; write the values as parameters" |
| Any other `String` (a name, a call) | "a SQL statement must be a plain literal written where the statement is expected, not a `String` value; write the SQL in place and pass values as parameters, or give a name bound to a literal the type, as `let q: sql.Statement = "…"`" |

E0910 replaces E0200 wherever one value meets a `Statement` expectation: a `let`, an argument, a
return, a constant, a record field, a list element, an `if` or `match` branch, `Some(…)`. Two
places keep E0200:
- a container whose element types differ (`List<String>` against `List<sql.Statement>`). The
  container is not a statement, and E0910 already fires on an element that meets the
  expectation itself (SQ-6);
- an operator operand: `s == name` asks for no SQL (SQ-5).

No fix: removing `f` would leave the values' placeholders as text (N-19). `Statement` where
`String` is expected is E0200 (no conversion, T-17).

**One root cause.**
- `"a" + b` and `"…%d" % n` already have E0038 or E0042. Such an expression stays `String`,
  but it, and a chain on it, gets no E0910 (SQ-3).
- `sql.Statement.of(…)`, or any member of the type, is E0199 (SQ-8).
- E0163's fix: the scope walk records each E0163 with its literal node
  (`Resolved::plain_fixes`, as `of_fixes`). When the type pass types that literal `Statement`,
  `types::check_file` drops its fix "embed the values with an `f` literal", which would give
  E0910. The fix "keep the braces as text" stays.

## Errors and recovery

| Code | When | After it |
| --- | --- | --- |
| E0910 | A `String` that is not a plain literal where a `Statement` is expected | Typed `Statement`, as E0200 types the expected type |
| E0197 | `sql.Statement(…)` | `Unknown` |
| E0163 | Unchanged; on a literal typed `Statement`, no add-`f` fix | — |

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| SQ-1 | Does a `"""` block count as a plain literal? | Yes (T-17): its form is plain, only its layout differs |
| SQ-2 | `let q = "select 1"` then `run(q)`: the literal's type was settled before `run` asked | E0910, as `let x = 3` then `small(x)` with `small(n: Int8)` is E0200 today. To name a statement, annotate it: `let q: sql.Statement = "select 1"` |
| SQ-3 | `"select " + table` where a `Statement` is expected | E0038 (or E0042 for `%`) alone: the operator is the root cause |
| SQ-4 | `Statement` where `String` is expected | E0200: no conversion (T-17) |
| SQ-5 | `s == name` with `s: sql.Statement`, `name: String` | E0200: an operator operand asks for no SQL. A plain literal operand (`s == "select 1"`) is typed `Statement`, as `x == 3` types `3` from `x` |
| SQ-6 | A literal reaching a `Statement` through a branch, a generic argument or a container (`if c { "a" } else { "b" }`, `id("…")`, `["a", "b"]`, `Some("…")`) | Accepted: the expectation flows down, as for `Int8`. A container of `String` against one of `Statement` is E0200 |
| SQ-7 | `sql.Statement(…)`, the opaque type's constructor, in an open std module | E0197, as for a closed module's opaque type |
| SQ-8 | `sql.Statement.of(…)` | E0199: the type has no members (T-17, no conversion) |
| SQ-9 | A literal pattern against a `Statement` | E0200: a literal pattern is a `String`; compare statements with `==` |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0026-sql-statements` | Accepts | A plain literal and a block literal passed to a package function taking `sql.Statement`; `let s: sql.Statement = "…"`; a constant; a `Statement` name passed on (wrappers compose); a `Statement` returned; plain braces with no binding; `if` and `match` branches of literals, `id("…")`, `Some("…")`, a list of literals (SQ-6); `s == "select 1"` (SQ-5) |
| `check/1073-sql-statement-not-literal` | Rejects | E0910 for an `f` literal, an `f` block literal, a `String` parameter, a `let` name typed by inference (SQ-2), a package function returning `String`, a return, a constant, a record field, a list element, `Some(name)`, one `if` branch. E0038 alone for `"a" + b` and E0042 alone for `"%d" % n` (SQ-3). E0197 for `sql.Statement(…)` (SQ-7). E0200 for `Statement` where `String` is expected (SQ-4), `s == name` (SQ-5), `List<String>` to `List<sql.Statement>` (SQ-6). `name.trim()` silent (STD-1). E0163 on `"select {name}"` at a `Statement` with only the braces fix |

## Review

- spec-reviewer (design, r1): fix-then-ship. BLOCKER fixed: `sql.Statement(…)` was silent in an
  open module (SQ-7). MAJORs fixed: the `+`/`%` cascade (SQ-3, `Unknown` after E0038/E0042);
  operator operands (SQ-5); branches, generics and containers (SQ-6); std calls named out of
  scope with a pin; the case plan widened. MINOR fixed: the message for a name bound to a
  literal. MINOR recorded: `let u: Int = a + b` gives an E0200 at `a` beside E0038
  (pre-existing, open item TY-3).
- rust-reviewer (review, fd852eb): fix-then-ship. MAJOR fixed: a chain after E0038/E0042
  (`name + id + id`) gave an E0200; the chain now stays settled, pinned. MINORs fixed: the dead
  `lt` parameter; the empty `else if` branch; `fixes.remove(0)` replaced by a retain on a shared
  title; one `str_form` helper for the three literal-form tests.
- spec-reviewer (review r2, fd852eb): fix-then-ship. MAJOR fixed: `sql.Statement.of(…)` was
  silent; now E0199 (SQ-8). MINORs fixed: SQ-5 looks through parentheses, blocks and branches
  (a unit test for parentheses, which `agl fmt` strips); a pattern against a `Statement`
  recorded (SQ-9) and pinned; the operator expression stays `String`, so only E0910 is
  suppressed after E0038/E0042 (SQ-3); the records land in the slice's commit.
