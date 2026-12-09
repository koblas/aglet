# 660: label fixes for tuple-style variant patterns and calls

**Implements:** DOC-SPEC 2 "Constructor patterns" (rev 815, line 231), DOC-SPEC 4 constructor
labels (line 410), DOC-SPEC 14 fix applicability (lines 2043-2044). **Status:** built

## Scope

G1 runs 1 and 2 (#659) wrote `Plus(left: Expr, right: Expr)` as a tuple variant: patterns
`Plus(l, r)`, calls `Plus(Num(1), x)`. The labelling rule stays. This slice makes the repair one
`agl fix` step and the cause readable:

1. `agl guide`: after `Rect(width, height) => width * height`, one sentence: with two or more
   fields a bare name in a pattern is the field's own name; rename with `Rect(width: w, height: h)`.
   The sentence goes in prose under the example block (a second `Rect` arm there would be
   redundant); a hidden block pins `Rect(width: w, height: h) => w * h` as accepted and
   `Rect(w, h)` as `match-field-unknown`.
2. A safe fix on the pattern diagnostic and on the constructor call's `call-arguments-mismatch`,
   when the parts are all positional and as many as the fields.
3. Messages name the fields (pattern) and say that labels are required (call).

Records built positionally (`Point(1, 2)` for `Point = { x: Int, y: Int }`) go through the same
call check and get the same message and fix (VL-4). `docs/tour/04-records.md` quotes that
message as captured `agl check` output, so it is re-captured. Not here: the docs site pages
repeating the `Rect` pattern example (`docs/language/match.md`, `docs/tour/05-sum-types.md`).

## Design

**Positional label fix**, one rule for patterns and calls. Given the constructor's fields
`f1..fn` (n ≥ 2, declaration order) and the parts `p1..pk`:

- offered only when every part is positional (no `field:` label, no `..`) and k = n;
- not offered when some part is a bare name equal to a field other than its own position's
  (`Plus(right, l)`, `Plus(right, left)`): that reads as a swap, and labelling by position would
  guess intent (DOC-SPEC 14 "review" territory). See VL-2;
- edits: insert `fi: ` before part i, one insertion per part. In a pattern, a part that is
  already the bare name `fi` stays bare (`Plus(left, r)` → `Plus(left, right: r)`); in a call it
  gets the label (`left: left`), since a call has no shorthand. Insertions only: no text is
  deleted, so comments survive.
- applicability `Safe`: the code did not compile, and the result binds or passes the same parts
  in the same order the author wrote them.
- unused names: a positional name the label fix labels with another field's name (a stray: `r`
  in `Plus(l, r)`) is a binding once fixed. When that binding is unused, the label fix writes
  `right: _` for it instead of `right: r`, and the stray's `name-binding-unused` is dropped:
  the pattern diagnostic is its root cause, and the unused fix `r: _` would collide with the
  insertion (`right: r: _`). So the label fix alone leaves a clean arm, and reveals nothing
  (C-3). This extends MC-7 from the first stray to every stray of a pattern that gets the fix;
  a pattern without the fix keeps MC-7 as it is (VL-5).

**Pattern side**, `crates/agl-check/src/types/infer/pattern.rs`, `field_patterns`. The reported
problem stays one per pattern (the `note` closure keeps the first). After the loop, when the fix
rule holds, attach the fix (title "label the fields") to that one reported diagnostic, whether
it is `match-field-unknown` (`Plus(l, r)`, `Plus(x, _)`) or `match-field-form-invalid`
(`Plus(Num(n), x)`, `Plus(_, _)`): the first problem in the pattern is the one reported.
`field_patterns` serves record patterns too, so `Point(a, b)` gets the same fix (VL-4). Nested patterns are their own patterns: each gets its own fix.

`match-field-unknown` message: `` `Plus` has no field `l`: its fields are `left`, `right`, and a
pattern names each one, as `left` or `left: l` `` (the field list in declaration order; the
example uses the first field and the stray label).

**Call side**, `crates/agl-check/src/types/infer.rs`, `match_args`, at the
`call-arguments-mismatch` emit. When the callee is a constructor (a sum variant or a record) whose
fields are all labelled (n ≥ 2) and the call has at least one unlabelled argument, the message
adds `` : a constructor with two or more fields takes each one by label, in declaration order,
as `Plus(left: …, right: …)` ``. When the fix rule also holds, attach the fix (title "label the
arguments"). The builder finds how the checker knows a callee is a constructor (the node →
constructor map near line 922).

**Call recovery.** When the fix rule holds, the call's recovery gives argument i the expected
type of field i, as the fixed call will be checked; otherwise `Bag([], None)` for
`Bag = { items: List<Int>, tag: Option<String> }` adds `call-type-argument-missing` on `None`,
a cascade the label fix also clears (one diagnostic per root cause; C-3).

## Errors and recovery

No new diagnostics; counts unchanged: one per pattern, one per call (probed on `main`:
`Plus(l, r)` gives one `match-field-unknown`; `Plus(Plus(a, b), c)` gives one
`match-field-form-invalid` for the outer pattern and one `match-field-unknown` for the inner, two
patterns, two fixes whose insertions do not overlap). C-3: each fixed site in the cases is clean
after its fix alone (no unused binding, no type error), so exactly its diagnostic disappears. After the fix the sites type-check as usual; a wrong argument type then
shows as `type-mismatch`, a separate root cause. Wrong count, mixed labelled and positional
parts, or a swap: the same diagnostic, `fixes: []`.

## Spec gaps

- VL-1: the spec does not say whether these diagnostics carry a fix. Reading: a safe fix, per
  #660, under the rule above.
- VL-2: a bare name that is another field's name blocks the fix (swap guard).
- VL-4: records built or matched positionally get the same message and fix: DOC-SPEC 4 states
  the labelling rule for every constructor with two or more fields.
- VL-5: the label fix writes `field: _` for an unused stray name and drops that name's
  `name-binding-unused` (amends MC-7).

VL-1 to VL-5 become rows in `docs/decisions.md`, each naming its case, with one `ruling` issue.
- VL-3: the fix covers a non-name positional part (`Plus(Num(n), x)`), whose diagnostic is
  `match-field-form-invalid`.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/0153-ctor-labels-renamed | accepts | `Plus(left: l, right: r)`, `Plus(left, right: r)`, nested, labelled variant and record calls |
| check/1521-ctor-positional-pattern | rejects | fix on `Plus(l, r)`, `Plus(left, r)`, `Plus(Num(n), x)`, `Plus(_, _)`, record `Point(a, b)`, unused stray `Plus(l, r) => eval(l)` → `Plus(left: l, right: _)`; no fix on `Plus(l, ..)`, `Plus(a)`, `Plus(a, b, c)`, `Plus(l, right: r)`, `Plus(right, l)`; nested `Plus(Plus(a, b), c)` two fixes; message lists fields; one per arm |
| check/1522-ctor-positional-call | rejects | fix on `Plus(Num(1), x)`, `Plus(left, x)`; `Point(1, 2)` record, `Bag([], None)` with no cascade; no fix on `Plus(Num(1))`, three args, `Plus(Num(1), right: x)`, `Plus(right, left)`; message names labels |
| fix/0022-ctor-positional-labels | accepts | `agl fix` clears a whole file of positional patterns (one with an unused name) and calls, exit 0 |
| fix/1008-ctor-positional-wrong-count | rejects | `agl fix` leaves a wrong-count pattern, exit 1 |

## Seen, not filed

- A positional call to a function with labelled parameters (`fn f(; a: Int, b: Int)`, `f(1, 2)`)
  gets the plain `call-arguments-mismatch`, without the new message or fix.
- `Plus(left: _, right: _)` and `Plus(left: _, ..)` are both accepted: two spellings of one
  pattern (INV-8). Predates this slice.
- `Plus(x, x) => 0`: the double-bound stray's label fix writes `left: _, right: x`, and `x` is
  then unused; a second `agl fix` settles it.
- MC-7's fix on a later stray (`b` in `Plus(a, b, c)`) writes `b: _`, a label that is not a field.

## Review

- spec-reviewer (design, f7c66f2a): fix-then-ship — 3 MAJOR (unused-binding fix collision, call
  cascade, record patterns) and 2 MINOR (`..` case, `Plus(x, _)` code) folded into the note
- spec-reviewer (review, f908c14f): fix-then-ship — 1 MAJOR (decisions rows) recorded, 1 MAJOR
  (VL-5 no-fix case) fixed in 435aa753, 1 MINOR (call recovery cases) fixed, 1 MINOR (pattern
  parts typed by field) deferred (#673)
- rust-reviewer (review, f908c14f): ship — 3 MINOR fixed in 435aa753

Departures: a labelled unknown field keeps the plain message (VL-6, case 1523); the guide's hidden
blocks sit in the section's existing hidden group, since a hidden block under the first example
opened a package the later `file=` blocks joined.
