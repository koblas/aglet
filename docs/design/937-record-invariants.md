# 937: record invariants

**Implements:** DOC-SPEC 2 (`TypeDecl`, `Invariant`), 7 "Record update" (last clause), 12 "Type
invariants" rules 1 to 5 (rev 858, D-83). **Pitfalls:** IMP-13. **Issue:** #937. **Status:** built

## Scope

`type Span = { low: Int, high: Int } ensures low <= high`: parse, format, `api.agli`, check, every
run-time check in `agl run`, `agl test` and `agl build`, JSON decode, generated values, docs.

Not here, each refused or unchanged, never skipped in silence:

- Rule 6's use of an invariant to narrow a field read. It is unsound while a `Locked` cell can keep
  a value whose invariant is false (TI-1). A field read keeps the interval of its type, and the docs say to
  use a refined field where a proof is wanted. Ruling #955.
- `agl build --release`: refused today for every program, so nothing is dropped. Which checks it
  keeps is #956.

## Design

**Syntax.** The clause is a `Clause` node, child of `TypeDecl` after the type's body, the node a
function's clause is. `type_decl` takes it on the same line or after newlines and comments: no item
starts with `ensures`, so this is no ambiguity. It is parsed after any type body, so that a sum, a
newtype, a refinement or an alias gives one report. The formatter puts it on its own line, indented
once, as for a function.

**Checker.** The fields are the clause's bindings, over the module's items; `result` and `old` mean
nothing here. The clause expects `Bool`, and `clause_purity` judges it as it does a function's.

**The check, in lowering.** Both back ends already run a function's `requires`: they report a false
one at the call, with the argument values, and skip one the call proves. So the check is a call of a
synthesized function, one per type instance, made through `mono` in the declaring unit's `Cx`:

```text
app.Span.invariant(low: Int, high: Int) -> ()   contract.requires = [low <= high], body ()
app.Span.holds(low: Int, high: Int) -> Bool     body low <= high; for decode and generators
app.Span.make(low, high) -> Span                the checked constructor; for a constructor as a value
```

`ir::Contract` gains the type's name for the report:
`` `ensures low <= high` of `Span` is false; low = 9, high = 3 ``. A field that holds a resource is no
parameter: the clause cannot name it.

**Sites.** A site has one or more checked records. Each is proved, certainly false or checked:

| Site | Lowered as | Interval of each field |
| --- | --- | --- |
| Constructor call | `{ let r = Construct; invariant(r.low, r.high); r }`, `r` typed as the record; a resource record is moved out of `r` | The argument's |
| Record update | The same around `Expr::Update` | A written field: its value's. Another: its type's |
| Constructor as a value | `Expr::Func(make)` in place of `CtorFunc` | None: always checked |
| Assignment `a.span.low = v` | The store, then a check of each record on the path before the assigned field: `a.span`, then `a` | The assigned field of the innermost record: `v`'s. Another: its type's |
| A call with a `mut` argument or receiver | The call, every write-back done, then a check of each record on each place, the place itself included | Its type's |

The last two share one helper: from a place's nodes it gives the records to check, innermost first,
and argument by argument. The records are those whose type *as
written in the function* is a record with an invariant: a place whose type is a type parameter is
checked by the caller that knows the type (TI-6). The last row covers every call form (direct,
dispatched, function value, std member such as `s.items.push(1)`, deferred), in one place, around
the lowered call. A call of type `Never` has no check. Calls that library code makes (the body
given to `Locked.with`) are no site: each change inside the body is one.

**Proof.** The interval judge of `requires` (`Summary`, `truth`, `decide`) gets the record as one more
callee whose parameters are its fields. `decide` true: no check, recorded per site in `Facts`, read
by lowering, `@notrap` and `agl api` alike. `truth` false: `contract-invariant-violated`, with known,
needed and because, as `contract-requires-violated` has. Its skips hold too (an argument with its own
error, an empty interval). At an outer record of a path every field has its type's interval.

**JSON decode.** `Codec::Record` gains `holds: Option<Holds>`: the predicate and the clause's text.
Both back ends build the fields, call it, and on false fail with a decode error at the record's path:
``low = 9, high = 3 is not a Span: `ensures low <= high` is false`` (values cut as a refinement's
are). A record inside a record is judged first, since its value is made first.

**Generated values** (`forall.rs`, for `t.forall` and contract tests): a record's fields are all
drawn once, then those the clause names (`Holds.reads`) again until the predicate holds, 100 draws at
most, only the first at the edge; then the generation failure a refinement gives. The other fields
are kept, so that records inside records add their draws up rather than multiply them. The size
falls from 99 to 0 over the 100 draws, whatever the run's own size: some clauses hold only for small
values (`start + len <= 100`), others only for large ones. A clause that names the record inside it
does draw that one again, so two limits count the nodes thrown away in one value: past 20,000 the
generator takes the shortest way out, which ends a recursive type; past 1,000,000 no value is
found, and the report names the outermost record. That is about 0.2 s for the one value; a chain of
records whose clauses each fail 4 draws in 5 reaches it from 7 levels on. A shrink candidate must hold
the clause too. A clause that traps on a draw does not hold.

**`@notrap`.** A site not proved is `contract-trap-forbidden` at the constructor's name, the assigned
place or the call: ``this `Span(…)` can trap with `Contract`: its `ensures low <= high` is not
proved, and `f` is marked `@notrap` ``. A proved clause does not run, so its callees do not matter. A
constructor as a value is none: a call of it is a site already.

**`traps` line.** The `TypeDecl` is a node of the reach graph that raises `Contract` and passes on
what its clause reaches. An unproved site is an edge to it. A decode or a generator reaches the
clause's callees but adds no `Contract`.

**Constants.** `types/consts.rs` finds cycles and foreign calls statically, through function bodies and
a function's clauses. The `TypeDecl` becomes a node there too, with an edge from each unproved site,
from a constructor as a value and from a decode of the type, so `ensures high <= limit.high` with
`limit: Span` is `type-constant-cycle-forbidden` and a clause that calls a `foreign fn` is
`type-constant-foreign-forbidden`. A proved site runs nothing and is no edge.

**Growing instances.** `types/inst_cycle.rs` sees a clause of a generic type as it sees a generic
function's body: `type Box<T> = { v: T } ensures ok(Box(Box(v)))` needs instances without end and is
rejected as the same shape through a function is.

**`@noalloc`.** An unproved site runs the clause in the marked function, so a clause that allocates,
or calls what is not `@noalloc`, is `contract-allocation-forbidden` at the site, naming the clause.

**A type from a dependency** is lowered and judged like a package's. Where the dependency is not
loaded (`agl api`), its constructor is of unknown type, as today (NT-11, API-6).

## Errors and recovery

| Input | Diagnostic | After it |
| --- | --- | --- |
| `ensures` after a sum, newtype, refinement or alias | `syntax-token-unexpected` at the clause: only a record type may have one | The clause is not checked |
| A second `ensures`; `requires` after a record | `syntax-token-unexpected`: join the two with `&&`; a fact about fields is written `ensures` | The first is kept |
| `ensures` with no expression | As for a function's clause | No invariant |
| Not `Bool` | `type-value-mismatch` | No site is judged |
| Names a resource or second-class field | `contract-clause-not-pure` | No site is judged |
| An unknown name, `result`, `old(…)` | `name-unknown` | No site is judged |
| A site certainly false | `contract-invariant-violated`, once per record and site | A constant's initializer gives no `type-constant-traps` as well |

## What a trap leaves

The change is made and then judged, as rule 2 says. A false invariant never undoes it:

- `io.isolate`: its body works on copies of what it captures, so no value outside it is changed.
- `Locked.with`: the cell keeps the value as the body left it (DOC-SPEC 11), the one place a value
  whose invariant is false can be seen. That holds for a false check, and for a callee that writes a
  field through `mut` and then traps for another reason before any check runs.
- A constructor, an update and a decode give no value.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| TI-1 | **Contradiction.** Rule 6: code that holds a value may rely on the invariant. DOC-SPEC 11: a `Locked` cell keeps what a trapped body left. Rule 5: a release build drops the check of a private type | Section 11 as written. The checker takes no fact from an invariant, since a dropped divisor check could then divide by zero. Ruling #955 |
| TI-2 | The code for a clause on another type, and for a second clause | `syntax-token-unexpected` |
| TI-3 | May the clause call functions, and build its own type | Yes, as a function's clause. It is part of a constant's cycle. One that builds its own type checks itself again and ends in `StackOverflow`, as recursion does |
| TI-4 | Which clause is judged on a nested change | Each record on the path, innermost first; the first false one traps. A sibling record is not judged |
| TI-5 | "When a call that took the value as `mut` returns" | The value passed and every record it is a field of, once per call, after all write-backs. Two fields of one value cannot go in one call (`call-arguments-overlapping`); two values can, and are judged in argument order |
| TI-6 | A `mut` place whose type is a type parameter | The caller that knows the type checks it. Generic code can only put another whole value there, and that one was checked |
| TI-7 | A clause that itself traps | The trap passes on, from a decode too, as a package `cmp` in a decoded `Map`. Rule 2 does not cover it; asked in #955. A generated value whose clause traps is drawn again: no program can build it |
| TI-8 | An opaque type in `api.agli` | No clause in its entry: it would name hidden fields. The `wire` block prints whole declarations (API-13), the clause included |
| TI-9 | A record with an invariant as a constant | Judged like any constructor; false only when evaluated is `type-constant-traps` |
| TI-10 | A resource record | Allowed, over its plain fields |
| TI-11 | Field names against module items | The field wins, as a parameter does in a function's clause |
| TI-12 | Release builds | None yet; #956 |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0059-invariant`, `parse/1193-invariant-misplaced` | both | the forms; second clause, sum, newtype, refinement, `requires` |
| `fmt/0039-invariant` | accepts | layout, comments, generic, long clause |
| `check/0167-invariant` | accepts | proved sites in `@notrap` and `@noalloc`, generic, resource, private function in a clause, `result` as a field |
| `check/1572-invariant-clause` | rejects | not `Bool`, not pure, unknown name, `old`, `result` |
| `check/1573-invariant-violated` | rejects | each site certainly false, nested, constant (one report) |
| `check/1574-invariant-notrap` | rejects | each unproved site; `@noalloc` with an allocating clause |
| `check/1575-invariant-constant` | rejects | TI-9 |
| `check/1576-invariant-not-a-fact` | rejects | TI-1: a field compared with a constant proves nothing |
| `check/1577-invariant-constant-cycle` | rejects | a cycle and a foreign call through a clause |
| `check/1578-invariant-instances-grow` | rejects | a generic clause whose instances do not close |
| `api/0042-invariant` | accepts | the clause, an opaque type, `traps` of proved, unproved, `mut` and decode |
| `agl-run/0208-invariant-sites` | accepts | every site holds, each caught false one by `isolate` with its report, nesting order, two `mut` places, function value, dispatch, `push` on a field, generic, constructor as a value, resource, defer, TI-6, rule 4 |
| `agl-run/0209-invariant-locked` | accepts | the value a cell keeps |
| `agl-run/0219-invariant-decode` | accepts | decode errors, nested path, in a list, a clause that traps |
| `check/1579-invariant-error-elsewhere` | rejects | a wrong clause in another file: one report |
| `check/1587-invariant-error-beside` | rejects | an error elsewhere in the declaration hides no site |
| `check/1584-invariant-dependency`, `api/0043` | both | a dependency's type under `agl check`, and not loaded under `agl api` |
| `check/1585`, `check/1586`, `api/0044` | rejects, accepts | `@noalloc` sites; a constant's cycle, and `traps`, through a generic decode and a constructor as a value |
| `agl-run/0230-invariant-decode-release` | accepts | a failed decode releases what it made |
| `test/0098`, `test/0099` | accept | a record only a contract test makes; a law instance only a clause uses |
| `agl-run/1142-invariant-dependency` | rejects at the end | a path dependency's type: proved, `mut` and constructor sites |
| `agl-run/1140-invariant-trap` | rejects | an uncaught trap's text and place |
| `agl-run/1141-invariant-recursion` | rejects | TI-3 |
| `test/0097-invariant-generated` | accepts | `t.forall`, contract tests, nested and generic records |
| `test/1076-invariant-shrink` | rejects | the shrunk value holds the clause; a clause no value meets |

Every `agl-run` case is run and built.

## Seen, not filed

- `type A = { n: Int, n: Int }` is accepted, and every use reads the first `n`: filed as #959.
- `self` in a free function passes the checker: filed as #958.

## Review

- spec-reviewer (design, ecd58426): fix-then-ship. 5 MAJOR and 2 MINOR fixed in the note and cases: constants, sizes, TI-1 and TI-7 pinned and asked in #955, dependency and TI-6 cases, the `wire` block, #956
- spec-reviewer (review, 016b6e78): fix-then-ship. 1 MAJOR (decision rows) and 3 MINOR fixed in 8b7474ae and 155317b5
- rust-reviewer (review, 016b6e78): fix-then-ship. 1 BLOCKER (generation exponential in the depth of nested records), 1 MAJOR and 2 MINOR fixed in 155317b5 and 06355c4b; a repeated record field, older than this slice, is #959
- rust-reviewer (review, round 2, 06355c4b): ship
