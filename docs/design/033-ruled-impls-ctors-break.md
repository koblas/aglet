# 033: Refinement impls of base interfaces, multi-field constructors as values, stray `break`

**Implements:** DOC-SPEC 6 (the Coherence bullet), 4 (the constructor bullet), 7 (the control-flow
table, `break`/`continue` row; rule 3) and 13 (Sequences, the pull order), all at rev 313.
**Picks up:** #129 (DS-R), #131 (CL-4), #132 (CL-5), #128 (SE-1, records only). **Status:** built
(spec rev 313)

## Scope

Four approved rulings:

1. **E0231, refinement impl.** `impl I for R`, where `R` is a refinement whose base implements
   `I` (built in, by an `impl`, or through its own base), is a second implementation.
2. **E0199, constructor value.** A constructor with two or more fields, used anywhere but as a
   callee, is not a value.
3. **E0061 (new, syntax).** `break` or `continue` outside a loop, or in a lambda or function
   nested inside one.
4. **SE-1.** Records only: the spec's pull order matches design 032 and `test/0012-seq-laziness`.

Not in scope: dispatch (#127). A note goes on #127 that a refinement never carries its own impl of
an interface its base implements, so dispatch need not track refinements for those interfaces.

## Design

**E0231 (`types/impls.rs`, `check_file`).** For an `impl` that is neither misplaced nor already a
duplicate (so one root cause stays one diagnostic), and whose interface is not `Data` (E0230
already): if `env.refinement_base(&e.target)` is `Some(base)` and
the base implements the interface (`implements` is `Tri::Yes` for an interface with no arguments;
for a generic one, `implemented_as` finds it with **any** arguments on the base or its own bases,
since a type implements an interface once whatever its arguments, IM-1), report E0231 at the
interface path in the header:

> `Pct` is a refinement of `Int`, which already implements `Ord`: a refinement is its base with a
> constraint, and an interface is implemented once. For behaviour of its own, declare a newtype:
> `type Pct = new Int`

`Unknown` stays silent (std and foreign bases, unresolved types).

The flag is computed once, in `Env::index_impls`, as `ImplEntry::over_base` (the refinement
impls never apply to their base's key, so computing it with every flag still false is exact).
A flagged entry drops out of every lookup (`method_here`, `param_method`, `impl_for`, `by_impl`,
`blocked_by`, `implemented_as`, the union member search, and the E0220 clash check), so the
refinement is judged by its base everywhere: `p < q`, `p.cmp(q)`, `f"{p}"` and `sum(p, b: q)`
through `T: Add` all use `Int`'s, and add nothing to the one E0231. The impl's own members are
not judged against the interface (E0230): the impl must go, so that is one root cause. A second identical
flagged impl gets the same refinement E0231, not the duplicate one. An earlier impl that covers
the refinement by itself (a blanket `impl<T> I for T`) gives the duplicate E0231 instead, since a
newtype would not escape it. `implements` already walks a
refinement chain, so a refinement of a refinement is judged by the nearest base that implements.
Interfaces the base lacks (a user interface not implemented for `Int`) stay accepted. Prelude
refinements (`Natural`) cannot get an impl in a user module without being misplaced, so their
E0231 is the existing one.

**E0199 (`types/infer.rs`, `ctor_value`).** When the constructor has two or more fields and node
`n` is not a callee, report E0199 at `n` and type the node `Unknown`, so a later call of the bound
name (`make(1, 2)`) and its uses add nothing. The message carries the fix as text:

> the constructor `Size` has two or more fields, so it is not a value: its fields are labeled, and
> a function value's arguments are not. Write a lambda: `fn(width, height) { Size(width: width,
> height: height) }`

The path is the node's own source text (`Rect`, `geo.Size`). `ctor_value` is reached from the
bare-name path and the member path (imported modules); both get the check. `Shape.Rect` is
MB-14's E0199 alone, and a type path's base (`Size.square`) is not a constructor use.
For a constructor with no type parameters the diagnostic also carries a **review** fix that
replaces the node with the typed lambda, `fn(width: Int, height: Int) -> Size { Size(width:
width, height: height) }`: typed, so `let make = …` infers; review, not safe, because a
parameter named after a field may shadow a name in scope (E0160). A generic constructor gets the
lambda in the message only (its type arguments are not known at the use). The `lower` path for it
becomes an internal error.

**E0061 (parser).** `Parser` gains `loops: u32`. `for_stmt` and `while_stmt` (both forms) add one
around their body block only, so a jump in the header is outside the loop. `lambda` saves it,
sets it to 0, and restores it. Items need no reset: blocks cannot hold item declarations, and
every increment is undone on the same path, so the count is 0 at each item. `if`, `match` arms, `guard … else` blocks and plain
blocks are not boundaries. The parser reads each token once, so no jump is reported twice. `jump` reports E0061 at the keyword when
`loops == 0`. The report pushes the diagnostic without holding later ones back (the tree is
complete, so nothing cascades), and is skipped while diagnostics are already held. The checker and
`lower` keep `Expr::Break`; the interpreter's "not built yet" path for it becomes an internal error.
Registered as `E0061 stray-jump`, not provisional (the spec's table names it), with explain text.

## Errors and recovery

- E0231 (refinement): one per `impl`, after the misplaced check; the duplicate and E0230 checks
  skip it, and so does the E0220 clash check.
- E0199 (constructor): one per use; the node is `Unknown`, so the `let`'s later uses are silent.
- E0061: one per jump. It is a syntax code, so N-1 applies: the names and types passes skip the
  package until it is fixed (CL-8, pinned by `check/1174`).

## Spec gaps (decisions)

1. **DS-R → ruled (#129).** As above.
2. **CL-4 → ruled (#131).** As above; the fix is CL-6.
3. **CL-5 → ruled (#132).** As above.
4. **SE-1 → ruled (#128).** Matches 032 and `test/0012`; no code change.
5. **CL-6 Constructor-value fix.** A review edit for a non-generic constructor, typed parameters
   named by the field labels; the message alone for a generic one.
6. **DS-R had no decision row** letting it through: the checker simply never compared a
   refinement's impls with its base's. SL-11 and IP-4 ("a refinement judged by its base") stay
   true, and now hold for every interface the base implements.
7. **CL-7 A jump in a loop header** (`while (if c { break } else { true }) { … }`): outside that
   loop, since the header runs before the body is entered. Pinned in `parse/1088`.
8. **CL-8 E0061 and N-1.** The gate applies; see above.
9. **CL-9 E0199's §14 label** omitted this use: ruled (#135), the label lists it at rev 314.

## Conformance plan

Added after design review: `check/1172` gained a generic interface implemented by the base with
other arguments, a base impl in another module, a base impl after the refinement's, a middle
refinement's legal impl repeated by the inner one, and `impl Walk for Natural`; `check/0068`
gained `impl Label for Natural`; `parse/1088` gained a jump in a `for` header and a `while let`
value; `parse/0046` a header jump acting on an outer loop; `check/1174-stray-jump-stops-names`
pins CL-8; `test/0012-seq-laziness` gained `skip_while_stops_testing_at_the_first_false` (SE-1).

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0046-jumps-in-loops` | accepts | `break`, `continue` directly in `for`, `while`, `while let`; inside `if`/`match`/`guard … else` in a loop; nested loops; a loop inside a lambda inside a loop |
| `parse/1088-stray-jump` | rejects | `break` in a function body, `continue` in a function body, `break` in a lambda inside a loop, `continue` in a lambda inside a `while`, a jump in a loop header (CL-7): one E0061 each |
| `check/0068-refinement-own-impls` | accepts | a user interface on `Pct`; `Ord`, `Add`, `Show` on a newtype; a user interface on a refinement of a refinement |
| `check/1172-refinement-base-impl` | rejects | `impl Ord`, `impl Add`, `impl Show for Pct`; a user interface implemented for `Int` then for `Pct`; a refinement of `Pct`: one E0231 each; uses `p < q`, `p.cmp(q)`, `f"{p}"`, `sum(p, b: q)` through `T: Add` add nothing |
| `check/0069-one-field-ctor-value` | accepts | a one-field record and variant constructor, and `Some`, as values; a two-field constructor called with labels |
| `check/1173-ctor-value-fields` | rejects | `let make = Size` and a call of `make` (one E0199); a two-field variant passed to `map`; a variant through an imported module, a record through an imported module: one E0199 each; the review fix on the non-generic ones, message only on a generic one |
| `test/1003-not-built-yet` | rejects | loses `constructor_of_two_fields_as_a_value` and `break_inside_a_closure` |

No existing case flips: no case has an `impl` on a refinement, and every `break`/`continue` in
the suite is inside a loop body.

## Review

- spec-reviewer (design, uncommitted): fix-then-ship — 4 MAJOR fixed (any-argument coherence, `Natural` pinned, N-1 gate recorded and pinned, `skip_while` pull order pinned), MINORs fixed (CL-7 cases, `Shape.Rect` pinned, CL-6 limits and per-use granularity recorded, §14 label ruling #135, E0231 shapes); a parenthesised constructor callee `(Size)(…)` still gets E0199 beside E0010 (left: E0010 removes the parentheses)
- spec-reviewer (review, 431fd25): fix-then-ship — 0 MAJOR; 6 MINOR fixed (a blanket impl's duplicate E0231 now wins over the refinement one, newtype advice uses the type's own name, loop-reset text, SE-1 row names `skip_while`, `xs.map(Rect)` pinned, CL-8 cites F-16's fmt case)
- rust-reviewer (review, 431fd25): ship — MINORs fixed (graph uses live impls, `over_base` holds the base, no lambda edit for an unresolved field type, a dropped impl's members not judged, clash and refinement-chain cases added)
- CL-9 ruled (#135, rev 314) after review: registry explain text only
