# 009: Slice 008b, patterns

**Implements:** DOC-SPEC 2 ("Constructor patterns", `SubPats`), 4 (a constructor with one field
takes it positionally), 7 (E0109, the `guard` pattern rule E0111, the patterns table).
**Picks up:** P-9, P-26, T-21's pattern half, CHK-2 (E0111, E0109's fix). **Status:** built

This note is numbered 009 because it is the next free design note. It is **slice 008b**, not the
"009 Generics and interfaces" slice of `docs/open-items.md`.

## Split

008b's row in `docs/open-items.md` is too big for one review, so it is cut in three (design
review r1). **008b, this note, is built in full.** 008c and 008d get their own notes.

| Part | Covers |
| --- | --- |
| 008b Patterns | One refutability predicate for E0109 (with the `guard let` fix) and E0111's inner pattern; constructor sub-patterns read as DOC-SPEC 2 says (one positional pattern for one field, field patterns for two or more), their labels and arity (P-9), the labeled one-field pattern (T-21) |
| 008c Members | Unknown fields and methods of a known type (T-14); methods of `impl I for T` found by lookup, blanket impls and impls on prelude types included; method-based E0028 and E0040 (L-19), with the parser's `.expect(`/`.take(` (both keywords, E0050 today) and an origin tag on `Unknown` so only std/prelude unknowns fire; E0400 on a `mut self` call (TY-1 #4); E0170 on method-call syntax; `pub` on `impl` members and fields through `pub opaque` (VIS-1); field-vs-method precedence |
| 008d Values | E0910 with `sql.Statement`, E0163's add-`f` fix dropped for it (T-17, CHK-1, N-19); E0171 on `Ty` identity (TY-1 #5, N-27); E0170 on interface calls and on methods of `impl I for T`; VIS-1's `m.State`, `Positive(3)`, `Type.member` |
| Flow checks | E0110, including a refutable `p` in `while let Some(p)` (DOC-SPEC 7: "No other pattern is allowed") |
| Slice 009 | VIS-1's private type in a `pub` signature, a type parameter named like a type |

## Design

All of it is in the type pass. A new module `types/pattern.rs` holds the refutability predicate
and the sub-pattern reader; `infer.rs::ctor_pattern` calls the reader, and the `LetStmt` and
`GuardStmt` handling call the predicate after the pattern is bound.

**Sub-patterns** (DOC-SPEC 2: "`SubPats` is one positional pattern when the constructor declares
one field, and field patterns when it declares two or more. A bare `field` binds a variable of
that name"). The parser gives a generic list of `FieldPat` (`label: p`), `Pattern` and
`RestPat` (P-9). Once the constructor resolves and its owner type fits the value (a shape E0200
otherwise, as in 008a), with `n` declared fields:

| `n` | Written | Reading, and the E0200s |
| --- | --- | --- |
| 0 | `V` | Accepted |
| 0 | `V(…)` | E0200 "`V` has no fields", no fix |
| ≥ 1 | `V` bare | E0200 "`V` has n field(s): write `V(…)`", no fix |
| 1 | `V(p)` | `p` against the field, any pattern |
| 1 | `V(label: p)` | E0200 "a constructor with one field takes it positionally", **safe** fix deleting `label: ` (T-21; the same meaning) |
| 1 | two or more sub-patterns, or a `..` | E0200 "`V` has one field", no fix (`Some(x, ..)` parses as a field list; which field `x` meant is a guess) |
| ≥ 2 | `f` (a bare name) | The field named `f`, bound to a variable `f` |
| ≥ 2 | `f: p` | The field named `f`, matched by `p` |
| ≥ 2 | any other pattern (`_`, a literal, `V(…)`) | E0200 "write `field: pattern`", no fix |
| ≥ 2 | a name that is not a field | E0200 "`V` has no field `x`" |
| ≥ 2 | a field named twice | E0200 at the second |
| ≥ 2 | fields out of declaration order | E0200 "write the fields in declaration order: `total`, `expires`" (PM-7) |
| ≥ 2 | a field left out, no `..` | E0200 naming the missing fields |
| ≥ 2 | `..` that skips nothing | E0200, safe fix deleting `, ..` (PM-8) |

One E0200 per constructor pattern: the first problem found, at the offending sub-pattern (at the
list for a missing field). Every sub-pattern is still typed: against its field when it names one,
else `Unknown`, so its bindings do not cascade. 008a's positional reading of `Priced(t, e)` is
replaced: `let Priced(expires, total) = q` is the order E0200, and its recovery binds each name
to its own field. A sub-pattern such as `_` where a field pattern is needed is E0200, not the
parser's E0050: the parser does not know the field count (P-9).

**Refutability.** `refutable(p) -> Tri`, decided from the pattern and its constructor's
declaration, not the value's type, so `let Some(x) = json.get(…)` (an `Unknown` value) is still
E0109. It walks the pattern with a work list (patterns nest only inside bracket regions, but no
recursion all the same) and returns the outermost refutable node:

- `_`, a name, `()`: irrefutable.
- A tuple pattern: the worst of its elements.
- A constructor pattern: refutable when its owner type has two or more constructors (`Some`,
  `Ok`, `Less`, a variant of a two-variant sum); else the worst of its sub-patterns. A record,
  a newtype and a one-variant sum (`Cancelled`) have one (PM-3). A constructor that does not
  resolve (a dependency's, or E0199) is `Unknown`, and so is a pattern holding one with nothing
  refutable elsewhere.
- A literal, a range and `x is T`: refutable.

**E0109** at a `let` whose pattern is refutable (`Yes`), spanning the pattern: "this `let` pattern
can fail to match; use `match`, or `guard let` …". Only `let` (PM-6). A pattern that got any E0200
while it was bound is not checked: no E0109 or E0111 after a shape or arity error inside it. Its
names are still bound with their types.

**The `guard let` fix** (review), only when all of these hold: the pattern is the prelude's
`Some(p)` with `p` irrefutable; the `let` has no `: Type` annotation (`guard let` has none, and
dropping it changes inference). The edit puts `guard ` before `let` and appends ` else {`,
`todo`, `}` after the value, the body one indent step (two spaces) deeper than the `let`'s line,
as the formatter prints a guard (F-26). `todo` type-checks anywhere and is refused by
`agl build --release` (E0340), so the hole is marked, never a silent default. An `Ok(p)`
pattern gets **no fix** (PM-2): its `else` must name the error, a named but unused error is E0161
whose fix is the safe `_` (P-25), so `agl fix` would end at `else _`, dropping the error with no
review (INV-11). Any other refutable `let` gets E0109 with no fix.

**E0111** at a `guard`'s inner pattern `p` when `refutable(p)` is `Yes`. The parser checks the
head (P-26). An arity E0200 on the head (`Some(a, b)`) comes first, and then no E0111.

## Errors and recovery

| Code | 008b checks |
| --- | --- |
| E0109 | A refutable `let` pattern; review fix to `guard let … else { todo }` for an unannotated `let Some(p)` with irrefutable `p` |
| E0111 | A refutable `p` in `guard let Some(p)` or `Ok(p)` |
| E0200 | Each row of the sub-pattern table |

Cascades it must not emit, each pinned: no E0109/E0111 after an E0200 inside the pattern; no
E0200 at the uses of a refutable pattern's names; no second E0200 in one constructor pattern; no
E0109 when a constructor does not resolve (E0199 only).

## Spec gaps

| ID | Question | Choice |
| --- | --- | --- |
| PM-2 | **Spec gap; ruled by the user (2026-12-03).** DOC-SPEC 7 promises `guard let` as E0109's fix, but its `else` block, and the error name `Ok` needs, are unstated | **Ruled:** in a function returning `Result`, E0109's fix for `let Ok(p) = expr` is `let p = expr?`; elsewhere no fix is offered. Before the ruling: Review fix with `else { todo }` for an unannotated `let Some(p)`. No fix for `Ok(p)`: whatever name the fix writes is unused, and E0161's safe fix would turn it into `else _` (P-25, INV-11) |
| PM-3 | **Spec gap; ruled by the user (2026-12-03).** Is a one-variant sum's pattern (`Cancelled`) irrefutable, and a newtype's (`let UserId(n) = id`)? DOC-SPEC 7's list is "a name, `_`, a tuple pattern or a record pattern" | **Ruled:** a one-variant sum's pattern, a newtype pattern (`let UserId(n) = id`) and `let () = …` are irrefutable and accepted. Before the ruling: Irrefutable: the rule is "match every value of the type", and the list reads as examples. A newtype pattern is a second way to read `.value` (INV-8); accepted, for the user to rule |
| PM-6 | **Spec gap; ruled by the user (2026-12-03).** A refutable pattern in a `for` header or a lambda's tuple parameter: no code covers them | **Ruled:** a refutable pattern in a `for` header or a lambda's tuple parameter is E0109. Before the ruling: Not reported. Candidate: E0109 for both |
| PM-7 | Field order in a field-pattern list | Declaration order, as in calls (DOC-SPEC 4: "in declaration order"; INV-8: one spelling) |
| PM-8 | A trailing `..` that skips nothing, `Priced(total, expires, ..)` | E0200 with a safe fix that deletes it (INV-8) |
| PM-9 | **Spec gap; ruled by the user (2026-12-03).** `total: total` against `total` (INV-8: two spellings) | **Ruled:** both `total: total` and `total` stay valid; `agl fmt` rewrites `total: total` to `total`. Before the ruling: Accepted in 008b; a rule belongs to the formatter or a ruling |

| PM-10 | What stops E0109 and E0111 | Any diagnostic raised while the pattern is bound (shape or arity E0200, an E0201 in a literal pattern), not only E0200: its root cause comes first |

PM-1, PM-4, PM-4b and PM-5 of the first draft move to 008c with members.

## Deferred

| # | Finding | Why deferred |
| --- | --- | --- |
| 1 | `Priced(t, e) => 1` with `t` unused: the scope walk's E0161 offers the safe fix `t: _` (N-18), which gives `Priced(t: _, e)`, still E0200 "no field `t`" (spec r1 MINOR) | The E0200 is already there and is the root cause; the fix removes its own E0161. Dropping N-18's fix where the label is not a field needs the field reading in the scope walk, or the type pass editing the walk's fixes |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0021-patterns` | accepts | `let (a, b) = …`; `let Money(cents, currency) = m`; `let Money(cents: c, ..) = m`; `let Priced(total, expires) = …` binding each name to its field; `let UserId(n) = id`; a one-variant sum pattern; `let () = f()`; `guard let Some((a, b))`; `guard let Ok(Money(cents, ..)) … else e`; `Some(x)`, `Ok(())`; a nested record in a tuple; field patterns in a `match` arm (`Priced(total: t, ..)`, `Priced(total, expires: e)`); PM-6's `for Some(x) in xs` (not reported); PM-9's `Priced(total: total, expires)` |
| `check/1060-refutable-let` | rejects | E0109: `let Some(x) = o` (review fix to `guard let … else { todo }`, indented), `let Ok(x) = r` (no fix), `let Some(x): Option<Int8> = …` (no fix), `let Less = c`, `let 1 = n`, `let 1..=9 = n`, `let "a" = s`, `let e is E = x`, `let (Some(a), b) = t` (no fix), `let Some(Some(a)) = …` (no fix), on an `Unknown` value; names still bound (no E0200 at uses); no E0109 after a shape E0200 |
| `check/1061-guard-inner-pattern` | rejects | E0111: `guard let Some(Ok(x))`, `guard let Ok(1)`, `guard let Some((Some(a), b))`; no E0111 after an arity E0200 on the head |
| `check/1062-ctor-sub-patterns` | rejects | E0200: `Some(value: v)` (safe fix), `OutOfStock(sku: s)` (safe fix), `Some(a, b)`, `Some(x, ..)`, bare `Some` in a `match`, `None(x)`, `Priced(t)` (no field `t`), `Priced(_, e)`, `Priced(total)` (missing `expires`), `Priced(expires, total)` (order), `Priced(total, total: t, ..)` (twice), `Priced(total, expires, ..)` (safe fix); one E0200 per pattern; bindings not cascaded |

Re-blessed: `check/0017` and `check/1019`, whose multi-field patterns 008a read positionally, if
any binding changes type; `check/1045` (N-18's `x: _` fix stays right under the field reading).
Existing accepting cases (`check/0*`, `conformance/examples`, spec examples) must stay clean.

## Carried to 008c

Design review r1 of this note's first draft covered members too. Its findings, for 008c's note:

- A method's deprecated clause naming a free function is E0171 ("parameter 1 is `m`, not
  `self`"), so every method-call E0170 gets the safe rename (N-29). `new` is reserved: pick
  other replacement names in cases.
- Look prelude and std receivers up in the impl index: `impl Walk for List<Int>` with
  `fn iter(self)` makes `xs.iter()` valid, not E0040. A blanket `impl<T: Show> Fmt for T` opens
  every member set (else a false E0199 on `m.fmt()`).
- E0028/E0040 fire only on an `Unknown` that came from std or the prelude: a dependency type's
  own `fn iter(self)` is fine, and `let v = m.nope` then `v.unwrap()` is E0199 alone. This needs
  an origin tag on `Unknown`.
- One rule for the visibility of `impl I for T` methods across modules (a private interface,
  a `pub` type, a call from another module).
- A field of a private type reached through a `pub fn` is read three times: pick one root
  (one per type per file, or slice 009's signature error).
- Field against method of the same name (`type R = { len: Int }` with `fn len(self)`): record
  the precedence with a case.
- Refinements exist only over `Int`, `Float` and `String` (DOC-SPEC 12).
- `x.expect("m")` and `x.take(3)` are the parser's E0050 today (`parser/exprs.rs`,
  `postfix_rest`): report E0028/E0040 there and keep the keyword as the member.
- Impl constants (`pub let zero: Money` in `impl Money`) are missing from `items.rs`'s method
  table (`impl_decl` records only `FnDecl`); add them before reporting an unknown `T.member`.
- E0400 on a `mut self` call: hand the scope walk's `check_place` reason to the type pass in
  `Resolved`. A temporary receiver (`make().bump()`) is a gap for the user.

## Review

- spec-reviewer (design, uncommitted draft r1): fix-then-ship — 1 BLOCKER, 9 MAJOR. Taken: the
  `Ok` fix would end at `else _` through E0161's safe fix (BLOCKER: no `Ok` fix now); DOC-SPEC 2
  reads sub-patterns of two or more fields as field patterns (table rewritten); `Some(..)` is
  not grammar; no fix on an annotated `let`; gaps PM-3 (newtype), PM-8, PM-9 recorded; `while
  let` is E0110, flow checks; more E0109 pins; split by patterns and members. The members
  findings (no-fix E0170 branch unreachable, interface and blanket impls on prelude types,
  `Unknown` origin for E0028/E0040, PM-5's two rules, case 164's three E0197s, field-vs-method
  order, refinements only over built-ins) go to 008c's note.
- spec-reviewer (review, b5e55f4): fix-then-ship — 1 MAJOR fixed: `let Nope(x) = q` (E0199, no
  E0109) pinned in `check/1060`. MINORs fixed: a two-problem pattern pinned (one E0200), the
  wider binding gate recorded (PM-10, `let 300 = n` pinned), E0109 points to `guard let` only
  for `Some`/`Ok`, E0109's explain text, `()` added to PM-3. Deferred #1.
- rust-reviewer (review, b5e55f4): fix-then-ship — 1 MAJOR fixed: a safe fix whose span holds a
  comment (the label fix, the `..` fix) is dropped, pinned in `check/1062`. MINORs fixed: prelude
  constructor counts come from `PRELUDE_CTORS`; a `..,` takes its trailing comma; messages put
  a multi-line pattern on one line; unreachable arms removed; the binding gate commented.
