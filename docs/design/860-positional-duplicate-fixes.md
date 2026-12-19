# 860: fixes for two positional parameters of one type

**Implements:** DOC-SPEC 3 "Parameters" (fixes only; W-6 itself unchanged). **Pitfalls:** none
specific. **Status:** built

## Scope

`call-positional-type-duplicate` gets a review fix that moves the clashing parameters after `;`,
and `call-arguments-mismatch` on a call that passes a labelled parameter positionally gets a safe
fix that adds the label. Together `agl fix --review` takes `fn span(start: Int, end: Int)` and its
calls `span(1, 2)` to a package that checks clean (#860). The rule, its message and its span are
unchanged. `call-bool-label-missing` gets no fix here.

## Design

Rule text: "Parameters before `;` are positional. Parameters after `;` are labeled at every call,
in declaration order." There are no default arguments (DOC-SPEC 1). So the parameter an argument
binds is fixed by its position, which is what makes both fixes safe to compute.

**Declaration fix** (`crates/agl-check/src/types/sig.rs`, `check`). Let `P` be the positional
parameters in order (the receiver is not one) and `D` the ones that get the diagnostic: a later
parameter whose type equals an earlier positional one's. Let `M` = `D` plus the positional `Bool`
parameters (they must be labelled too). The fix exists only when `M` is a non-empty suffix of `P`:
then moving `M` after `;` keeps every remaining positional parameter at its position and puts `M`
first among the labelled ones, in its own order. Edits: the `,` before the first of `M` becomes
`;`; an existing `;` becomes `,`, except that a `;` written straight after a `,` (`b: Int,; c:
String`, which parses) is deleted instead, so the result is `a: Int; b: Int, c: String` and not
`,,`. Applicability **review**: it changes the function's call form,
and its callers then need the call fix. Every diagnostic of the declaration carries the same fix
(`apply_fixes` drops an identical edit already applied). Title: ``label `end` after `;` `` (names
joined with `, ` when several). On a `pub` item the title adds ``; callers in other packages
must write `end:` ``: `agl fix` rewrites only this package, so a dependent's calls break. The fix
is still offered there: it is review, and G1 code mostly calls its own `pub` functions.

The foreign case keeps C argument order: DOC-SPEC 8 rule 2 maps parameters in order, labelled
ones included, and the moved parameters stay where they were.

`M` not a suffix, e.g. `fn f(a: Int, b: Int, name: String)`: no fix. Moving `b` would shift
`name` to position 1, and each call site's arguments would bind to other parameters.

No declaration fix on an interface's `fn` signature (members of `impl I for T` get no W-6
diagnostic at all, `sig.rs` skips them):
conformance compares the `;` split and the labelled names (`type-impl-signature-mismatch`,
IM-4), and positional names are free, so fixing one side, or both sides with different names
(`mix(self, a: Int, b: Int)` against `mix(self, x: Int, y: Int)`), breaks conformance. A free
`fn`, a `foreign fn` and a member of an inherent `impl` get it.

Layout: on a broken declaration (one parameter per line) the edits leave `a: Int;` then
`b: Int,`, the F-18 form, so `agl fmt` keeps the result.

**Call fix** (`crates/agl-check/src/types/infer.rs`, beside `ctor_label_edits`). On
`call-arguments-mismatch` for a callee that is not a constructor and has at least one labelled
parameter: the fix exists when the call has exactly as many arguments as the callee has
parameters, no argument at a positional parameter's position is labelled, each argument at a
labelled position is either positional or labelled with that parameter's name, and at least one is
positional. The fix is **safe** unless a positional argument, at any position, is a bare name
equal to a different parameter's name (`g(1, c, b)` against `g(a: Int; b: Int, c: Int)`;
`two(b, 1)` against `two(a: Int; b: Int)`): that reads as a swap (VL-2), so the fix is then
**review**, not withheld. Withholding would strand a call that compiled before the declaration
fix: `fib(n - 1, b, a + b)` against `fib(n: Int; a: Int, b: Int)` has `b` at `a`'s position, and
by position is what it meant. Edits: insert `name: ` before each positional argument at a labelled position, before any
`mut`/`take` marker. Title `label the arguments`. A missing or wrong marker is not added: when any argument's marker
differs from its parameter's mode (`bump(1, x)` against `bump(n: Int; by: mut Int)`), the fix
is **review**, since applying it brings up `call-mode-marker-mismatch` and a safe fix must not
add a diagnostic. With the fix, recovery
checks each argument against its parameter's type, as the constructor fix does (no cascade).
Calls through a function value have no names and get no fix. Method calls (`x.mix(1, 2)`) are
covered: the receiver is not among the arguments.

## Errors and recovery

A tail expression whose own diagnostics are its root cause suppresses `call-return-missing`
(`infer.rs`, the tail check). Any diagnostic that carries a **safe** fix is not such a cause (a label fix, a constructor's, an unused binding's `_`); one with only a review fix still is: the
fix clears it and the body still needs `return`. So `let s = "x"` then `first(g(), s)` reports
both, and applying the safe fix adds nothing (`check/1519`'s `dropped`).

With the call fix, recovery checks each argument against its parameter's type, so `span(1,
"x")` reports `call-arguments-mismatch` and `type-value-mismatch`: two root causes, as VL-1's
`Bag` case.

No new code. `call-positional-type-duplicate` and `call-arguments-mismatch` gain `fixes`. The
fixed call is checked as the labelled call, so a bad argument type reports once, after the fix.

## Spec gaps

| Gap | Choice |
| --- | --- |
| A failed call with a safe fix in a tail | Not a root cause of the tail; `call-return-missing` is reported with it |
| A call fix whose argument lacks its marker | Review |
| Which parameter the declaration fix labels | The later ones (the diagnostic's subjects), only when they and any positional `Bool` form the tail of the positional list |
| Whether the declaration fix is safe | Review: it breaks every call until the call fix runs |
| Whether the call label fix is safe | Safe: labels go in declaration order and there are no defaults, so position decides the label; review when an argument's bare name is another parameter's (a swap, VL-2) |
| `pub` items, whose callers may be in other packages | The fix is offered; its title says dependents must add the label |
| Interface signatures and their impl members | No declaration fix: the two sides must agree on the split and the labelled names |

Recorded as decisions in a new section, ids `PD-1` to `PD-8`. `agl fix` repeats passes until
nothing changes (`crates/agl/src/main.rs`), so one `agl fix --review` run applies the declaration
fix and then the call fixes it exposes. Expected files that gain `fixes`: `check/1051-positional-same-type`.

## Conformance plan

| Case | Kind | Pins |
| --- | --- | --- |
| check/0339-positional-distinct-types | accepts | different types, a `;` declaration and its labelled calls (plain and method), no diagnostic |
| check/1640-positional-duplicate-fix | rejects | fix on `span(start: Int, end: Int)`, three of one type, a tail `Bool` (`a: Int, flag: Bool, b: Int` too), existing labelled params, `b: Int,; c: String`, a generic, a `foreign fn`, an inherent `impl` member, a `pub fn` (title); no fix on `f(a: Int, b: Int, name: String)`, `f(flag: Bool, a: Int, b: Int)`, an interface signature |
| check/1641-positional-label-fix | rejects | safe fix on `span(1, 2)`, a `mut` marker, a method call, a generic call, mixed `window(0, 10, step: 2)`, own name `span(0, end)`; review fix on a swap `window(0, step, to)` and `two(b, 1)`; `span(1, "x")` checked against `end`; review fix when a `mut` marker is missing; no fix on wrong count, a wrong label, `span(start: 1, 2)` |
| fix/0024-positional-duplicate-to-labels | accepts | `agl fix --review` on the issue's example with call sites in two files and the `fib` recursion, exit 0, checks clean |
| fix/0025-positional-duplicate-labelled-tail | accepts | `agl fix --review` with existing labelled params, a broken-layout declaration and an inherent method, exit 0 |
| fix/1010-positional-duplicate-not-tail | rejects | `agl fix --review` leaves `f(a: Int, b: Int, name: String)`, exit 1 |
| fix/1011-positional-label-swap | rejects | `agl fix` (no `--review`) leaves a swapped call, exit 1 |
| fix/0024 also | | `b: Int,; c: String` reaches `b: Int, c: String` |

## Review
- spec-reviewer (design, f23cfc6a): fix-then-ship — 3 MAJOR (`,;` edit, swap rule, `pub` callers) and 3 MINOR settled in the note
- spec-reviewer (review, 685d183e): ship — 2 MINOR (PD-7 wording, tail coverage) fixed in edad5b3f
- rust-reviewer (review, 685d183e): fix-then-ship — 1 MAJOR (tail-filter cases) and 3 MINOR (duplicate test computed twice, k² titles, unreachable guards) fixed in edad5b3f

## Seen, not filed

- `let f = span; f(1, 2)` is accepted: a function value drops labels (spec lane).
- `Mix.mix(m, 1, 2)` reports `call-method-receiver-missing` and `call-arguments-mismatch` (now with a `b:` fix); likely pre-existing.
- `pick<Int, String>(1, 2)` reports `call-type-argument-mismatch` and `call-arguments-mismatch`.
