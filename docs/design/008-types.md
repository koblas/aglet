# 008: Types without generics

**Implements:** DOC-SPEC 4 (types, literals from context, subtyping, unions), 5 (parameters:
E0310, E0311; call modes), 7 (bindings, assignment, control flow, discarding, `?`), 14 (codes
E0200–E0210, E0310–E0331, E0400). **Pitfalls:** IMP-9 (E0310 before instantiation), IMP-10
(unions as sets), IMP-11 (closure results). **Picks up:** N-15 (E0161 fix), CHK-1 (E0201).
**Status:** built

## Split

Slice 008 is too big to review in one sitting, so it is cut in two. **008a, this note, is built
in full.** 008b gets its own note.

| Part | Covers |
| --- | --- |
| 008a Types of expressions | The type model, declared types, expression and pattern typing; E0200, E0201, E0210, E0310, E0311, E0320, E0330, E0331, E0400; the safe E0161 fix on a whole `let`/`var` (N-15); E0038 on typed `String` operands |
| 008b Patterns and members | E0109 with the `guard let` fix, E0111's inner pattern, constructor arity (P-9), unknown fields and methods of a known type, E0028 and E0040 (L-19), E0170 on method calls and interface calls, E0910 (after the user rules on T-17), VIS-1's leftovers (`m.State` as a value, `Positive(3)`), E0171 on this slice's type identity (N-27) |

## Design

**Pass order.** `lib.rs::names` runs: items, imports, deprecations, the scope walk per file, then
**the type pass per file** (`types/`), then `imports::finish`. The type pass runs whenever the
names pass runs (a package that parses, N-1). It is not gated on name errors: what the scope
walk could not resolve is `Unknown` to the type pass, which reports nothing about it.

**Resolutions, not re-resolution.** The scope walk records what it resolved, per file:
`names: HashMap<u32, Res>` for each lower-case `NameExpr` (`Local(binding)`, `Item`, `Import`,
`Contract` for `result`/`old`, or nothing), `binds: HashMap<u32, usize>` from each binding node
(`BindPat`, `VarStmt`, `Param`, `LamParam`, `Binder`, `IsPat`, `GuardElse`) to its binding id,
and each binding's mutability (for E0400). A binding dropped by E0160 has no id; uses of its name
already resolve to the earlier binding. Upper-case names and members resolve through the item
tables with the same helpers the scope walk uses.

**Types** (`types/ty.rs`).

```rust
enum Ty {
    Unknown,                 // unmodelled or unresolved: compatible with everything
    Never, Unit,
    Prim(Prim),              // Int Int8 Int16 Int32 UInt8..UInt64 Float Float32 Bool String Bytes
    Named(Def, Vec<Ty>),     // Option, Result, List, Map, Set, Seq, Ordering, Task, capabilities,
                             // package types, std types named in annotations
    Tuple(Vec<Ty>),
    Fn(Vec<(Mode, Ty)>, Box<Ty>),
    Union(Vec<Ty>),          // flattened, deduplicated, sorted by qualified name (IMP-10)
    Param(u32, u16),         // a type parameter: owning item node, position
    Var(u32),                // an inference variable of one body
}
enum Def { Prelude(&'static str), Pkg { module: usize, name: String }, Std(&'static str, &'static str) }
```

A type from a dependency is `Unknown`. Std *values* (functions, constructors, constants) and the
methods of every prelude and std type are not modelled in 008a, so they are `Unknown`; a std type
written in an annotation (`json.Value`) is nominal. `Natural`, `Positive` and `Byte` are prelude
refinements of `Int`.

**Compatibility**, `fits(actual, expected)`: `Unknown` either side fits; a variable binds. At
the top level only (DOC-SPEC 4 "subtyping exists in three places and nowhere else"): `Never`
fits anything, and a refinement and its base, or two refinements of one base, fit both ways
(T-3). `Result<T, E1>` fits `Result<T, E2>` when T is the same type and every member of E1 fits
a member of E2 (rule 3); a member type fits its union. Every other type argument, and every
function parameter and result, must be the same type: `List<Int>` does not fit `List<Natural>`.
Newtypes never fit their base.

**Inference.** One union-find table of variables per body, each with an origin: an empty list,
`None`, an integer literal, a float literal, a constructor's or generic function's type
parameter. Bidirectional: an expected type is pushed to a child before it is typed, so `Ok(1)`
against `Result<Int32, E>` types the `1` as `Int32`. A literal with no expected type is a
literal variable; binding it to a type checks that the type is an integer (or float) type and
that the value is in range (E0201). At the end of each statement, unbound literal variables
default to `Int` and `Float` (T-4). After a `let`/`var`, a variable left unbound becomes
`Unknown`, so it cannot cause a second diagnostic.

**No recursion over expressions** (P-17: binary chains, postfix chains and `else if` chains open
no region, so their depth is unbounded). The pass is driven by the tree's preorder
`Enter`/`Leave` events with a frame stack: `Enter` computes the child's expected type from its
parent's frame (the callee's signature for an argument, the left operand's type for a right
operand, the annotation for a `let` value); `Leave` synthesises the node's type and hands it to
the parent. Patterns and type syntax are walked with an explicit work list when their owning
statement is left (a `let` binds its pattern after its value).

**Blocks and `Never`.** A block's value is its final expression, or `()`; a block whose last
statement has type `Never` (`return`, `break`, `continue`, `todo`, `assert false, "…"`) is
`Never`. Joining branches and arms skips `Never`: the first arm that is not `Never` sets the
type the others are checked against.

**Closures** (IMP-11). A closure's result is its annotation, else the expected function type's
result, else a fresh variable unified with its body. Its `?` sites are recorded: all `Option`,
or all `Result` (mixing is E0320); for `Result`, the result's error set is the union of the
sites' errors, unified when the closure is left.

**Callees.** A local of function type; a module `fn`, `foreign fn` or constant; a constructor
(record, variant, newtype: one field positional, two or more labeled in declaration order); an
import's member; `T.f` and `m.T.f` (an inherent associated function); `x.m(…)` (an inherent
method of `x`'s package type, else a field of function type). Anything else is `Unknown`. A
generic function or constructor is instantiated with fresh variables; bounds are slice 009's.

**Discard predicate.** `risky(ty) -> Yes | No | Unknown`: `Yes` for `Result`, `Task`, a
`resource type`, a `foreign resource type` and std `fs.File`, `net.Conn`, `net.Listener`;
`Option<T>` is `risky(T)` (DOC-SPEC 10: a resource may sit in an `Option`); a tuple, and a record or newtype, take the worst answer over their parts; `Unknown` for
`Unknown`, unbound variables, type parameters and unmodelled std types; `No` otherwise. E0331, E0330's fix and E0161's fix
all use it (T-8).

## Rules and codes

| Code | 008a checks |
| --- | --- |
| E0200 | A value against its expected type: annotations, arguments, constructor fields, results, `return`, constants, assigned values. `if`/`while`/`assert`/`expect` conditions, `requires`/`ensures` clauses and law bodies are `Bool`. The bounds of `for i in a..b` are `Int` (T-18). `while let`'s value is an `Option` (its pattern is `Some(p)`). Branches and arms of a value `if`/`match` share a type (later ones are checked against the first). An `if` with no `else` used as a non-unit value. Operands of `==`, `!=` share a type; `< <= > >=` only on numbers, `String`, `Bytes`, package types and type parameters (T-23); `+ - *` on numbers, package types and type parameters (T-15), `/ %` only on numbers, unary `-` on numbers and `time.Duration`, `&& \|\| !` only on `Bool` (user types and type parameters are slice 009's, T-15). `for` over something that is not a `List`, `Set`, `Seq` or `Map`. A call whose arguments do not match the parameters in number, label or mode, or a call of a value that is not a function (T-6). A pattern whose shape does not fit the scrutinee's type (a variant of another type, a tuple of another arity) |
| E0201 | An integer literal outside its type's range, with a `-` written directly on it folded in (`-128` is an `Int8`). Hex and binary are not reinterpreted (`0xFF` is not an `Int8`). A `Float32` literal that rounds to infinity. Also in literal and range patterns |
| E0210 | An unannotated `let`/`var` whose value's type still holds an undecided variable: from `[]`, `None`, or a type parameter of a constructor or generic function that neither the arguments nor the expected type decide (`let r = Ok(1)`, `let xs = empty()`) (T-9) |
| E0310 | Two positional parameters of one declared type, compared after resolution and before instantiation (IMP-9); the receiver and `Bool` parameters are exempt; `fn`, interface `fn` signatures and `foreign fn`; not laws, closures, or the functions of an `impl I for T`, whose signature the interface fixes (T-11) |
| E0311 | A positional `Bool` parameter, on the same items |
| E0320 | `?` in a function whose result is neither an `Option` nor a `Result` (whatever the operand), or outside a function, closure or test; `?` on a value that is not an `Option` or a `Result`; on an `Option` where the function returns no `Option`, or on a `Result` where it returns no `Result`; a `Result` whose error members are not all in the function's error set (the message names the missing ones). In a closure, against the closure's result type when it is known. In a `test`, any `Option` or `Result` (DOC-SPEC 12: a test fails when `?` returns an error from it) (T-10) |
| E0330 | An expression statement of a known type other than `()` and `Never`. A block's final expression in a discarding context is a statement: the body of a function with no `->`, of a loop, `test` or `bench`, and the branches of an `if` with no `else`. An `if` or `match` in statement position passes the discard to its branches and arms, so each non-unit branch value is its own E0330 (T-7). Review fix `let _ = …` when `risky` is `No` |
| E0331 | `let _ = e` where `risky(e)` is `Yes` |
| E0400 | An assignment whose place starts at a binding that is not a `var` or a `mut` parameter, or at `self` without `mut self`; a `mut` argument with such a root. In the scope walk. Unresolved roots and captured `var`s (E0420, flow checks) are not reported (T-12) |
| E0161 | The fix on a whole `let`/`var` is safe when `risky` of the value is `No`, review otherwise (N-15) |
| E0038, E0042 | `+` (E0038) or `%` (E0042) with an operand of type `String` on either side, once per chain, at the operator, worded as the parser's; the literal cases stay the parser's, and a parse error stops the type pass, so they never meet (T-13) |

## Errors and recovery

A node whose check fails gets its expected type when it has one, else `Unknown`, so the error is
reported once. Cascades it must not emit, each pinned by a rejecting case: an unknown name in an
expression (E0199 only); a binding dropped by E0160 (the scope walk marks every use of its name
while it is in scope, and the type pass leaves those `Unknown`, so no E0200 at its uses, `113`,
`159`); a member that is E0197 (not typed, `136`); E0201 then no E0200;
a call-shape E0200 then no E0200 per argument; E0210 then nothing at the binding's uses; E0330 on
a statement `if`, not on each branch as well; an `if` with no `else` where a value is expected
gets E0200 alone (its branch is not also E0330); an operator E0200 types its result `Unknown`.

## Spec gaps

| ID | Question | Choice |
| --- | --- | --- |
| T-1 | Slice 008's size | Split into 008a (this note) and 008b |
| T-2 | What is typed before std signatures are modelled | Std values and every prelude or std method are `Unknown`; std type names in annotations are nominal; dependency types are `Unknown` |
| T-3 | A non-literal `Int` where `Natural` is expected | Fits in 008a. Whether its interval fits is E0700 (DOC-SPEC 12). Arithmetic on a refinement has the base type |
| T-4 | When an unconstrained literal gets its type | At the end of its statement: `let x = 1` makes `x` an `Int`, and a later `Int32` use of `x` is E0200. An `Int` literal never becomes a `Float` (E0200) |
| T-5 | E0201 on negative and non-decimal literals, and on floats | `-` on a literal folds; `0xFF` stays 255; a `Float32` or `Float` literal that overflows to infinity is E0201 |
| T-5b | **Spec conflict; ruled by the user (2026-12-02): E0700 for every refinement, E0201 only for a built-in type's fixed range.** `let p: Percent = 101`: DOC-SPEC 1 says a literal outside its type's range is E0201; DOC-SPEC 12 says an expression is accepted at a refined type when its interval fits, else E0700 | E0201 checks the literal against the refinement's base (`Int`) only; the refinement's own range is left to E0700 (DOC-SPEC 12's slice). Pinned in `check/0017` |
| T-6 | The code for a call that does not match its signature | E0200: the call's shape does not match the function type |
| T-7 | E0200 or E0330 for a non-unit final expression where `()` is wanted | E0330 in a discarding context; E0200 where a declared `()` is expected (`let u: () = …`) |
| T-8 | Which values `_` must not discard | `Result`, `Task`, resource types, and an `Option`, tuple, record or newtype holding one (review r1: a tuple holding a `Result` would otherwise be dropped silently) |
| T-9 | E0210's reach | At an unannotated `let`/`var` only, for any variable the value leaves undecided (DOC-SPEC 6: "written out … when neither decides"). Elsewhere an undecided variable becomes `Unknown` |
| T-10 | `?` in a closure and in a test | Checked against the closure's result when known, else inferred as above (IMP-11). A test accepts any `Option` or `Result` |
| T-11 | E0310's "same declared type" | Modes are ignored; a refinement and its base differ; `T` and `T` are the same; `Bool` gets E0311 only. Reported at each later parameter, with the first as related. Not on the functions of `impl I for T`: the interface's signature is the root cause |
| T-12 | E0400's reach | Assignment and `mut` arguments. Constants, `let` and pattern bindings, read parameters, `self` without `mut self`. A captured `var` is E0420's |
| T-13 | `a + b` on two `String` bindings | E0038, the idiom's own code, not E0200 |
| T-14 | An unknown field or method of a known type | Slice 008b; `Unknown` until then |
| T-15 | Operators on user types and type parameters | Accepted with the operand's type; slice 009 checks `Ord`, `Add`, `Sub`, `Mul` |
| T-16 | Generic calls | Instantiated with fresh variables, no bound check (slice 009); a variable left undecided is E0210 at a `let` (T-9) |
| T-18 | "Counts over `Int`" | Both bounds of `for i in a..b` are `Int`; another integer type is E0200 |
| T-19 | Std signatures | Not modelled in 008a, so `files.write(…)` as a statement is not E0330 yet. A later slice models DOC-SPEC 13's listings (open item STD-1) |
| T-20 | `==` on functions and `Seq` | Accepted in 008a; it is E0250 (`Data`), slice 009 |
| T-21 | **Spec conflict; ruled by the user (2026-12-02): the rule text wins.** A one-field constructor called with its label, `Stack(items: [])`. DOC-SPEC 4: "A constructor with one field takes it positionally"; DOC-SPEC 7's guard example writes `Ok(OutOfStock(sku: sku))`, and DOC-SPEC 13 says `string.debug` writes `Type(field: value)` | The rule text wins (W-2): the labeled call is E0200 (call shape). Examples `019` and `020` and cases `002`, `012`, `013`, `014`, `132`, `137` wrote the label and are re-authored. The labeled one-field *pattern* is P-9's, slice 008b |
| T-23 | `<` on built-in types DOC-SPEC 6 does not list | E0200 for tuples, `Option`, `List`, `Map`, `Set`, `Ordering`, `Bool`, `()` and functions: no `Ord` implementation exists for them. Package types and type parameters wait for slice 009 |
| T-22 | A wrong `mut` marker on a place that cannot be `mut` | E0400 only; the call-shape E0200 for the marker is dropped (one root cause) |
| T-17 | **Spec gap; ruled by the user (2026-12-02): the statement is a type, `sql.Statement`.** E0910: `std.sql` has no listing, so nothing says which argument of which function is "the SQL statement" | `std.sql` declares `opaque type Statement`, and its functions take SQL as a `sql.Statement` parameter. A plain literal (one-line or `"""` block) is typed `Statement` from context, as a literal is typed `Int8`. Any other `String` expression where a `Statement` is expected (an `f` literal, a `String` name, `+`) is E0910, with no add-`f` fix (N-19). A name already of type `Statement` passes, so wrappers compose. There is no `Statement.of` and no conversion. Until DOC-SPEC 13 lists `std.sql`, calls into it are `Unknown` (STD-1), so slice 008b adds `sql.Statement` to the checker's provisional std knowledge and E0910 fires where the expected type is known (`let s: sql.Statement = f"..."`) |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0017-expression-types` | accepts | Literals from context (`Int8` -128, `Int` min, `UInt64` max, `Float32`), refinement and base, `Int * Percent`, `let p: Percent = 101` (T-5b), annotated `[]` and `None`, `Option`/`Result` constructors against expected types, `Err(member)` into a union, list literals, value `if`/`match` with a `Never` arm, DOC-SPEC 7's `assert false` arm, closures typed from an expected function type and inferred with `?`, records, variants, newtypes, inherent methods, a generic call, std values as `Unknown`, unions widened by `?`, `-` on a `Duration` |
| `check/0018-parameters-labeled` | accepts | Distinct positional types, receiver exempt, labeled `Bool`, laws and closures exempt, refinement vs base |
| `check/0019-statements-and-discards` | accepts | `()` statements, unknown std calls as statements, `let _ = 5`, `?` in a test, `if` with no `else` |
| `check/0020-mutation` | accepts | Assignment to a `var`, a `mut` parameter's field, `mut self`; `mut` arguments |
| `check/1048-type-mismatch` | rejects | E0200 at each site in the table, call shape, `for` over `Int`, `if` without `else` as a value (once), pattern shape, `Int32 + Int`, invariant `List<Int>` to `List<Natural>`, `while let` on a `Result`, a `requires` that is not `Bool`, a `Float` range; no E0200 per argument after a call-shape E0200 |
| `check/1049-literal-out-of-range` | rejects | E0201: `Int8` 128 and -129, `UInt8` -1, `0xFF` as `Int8`, `Int` 2^63, `Float32` 1.0e39, `Float` 1.0e400, a literal pattern; no E0200 after it |
| `check/1050-cannot-infer` | rejects | E0210: `let x = []`, `var y = None`, `let p = (None, 1)`, `let r = Ok(1)`, a generic call that nothing decides; no diagnostic at their uses |
| `check/1051-positional-same-type` | rejects | E0310: `fn`, interface signature (not again at its `impl`), `foreign fn`, `T, T`, modes ignored |
| `check/1052-unlabeled-bool` | rejects | E0311 on each positional `Bool`, no E0310 for two of them |
| `check/1053-try-mismatch` | rejects | E0320: each case of the table, `?` on an unknown value in an `Int` function, a closure with a known result, a closure mixing `Option` and `Result` |
| `check/1054-unused-value` | rejects | E0330: a call statement, a statement `if` once, a final expression in a unit function and a loop; review fix |
| `check/1055-discarded-result` | rejects | E0331: a `Result`, a resource, a task, an `Option` of a resource |
| `check/1056-immutable-place` | rejects | E0400: `let`, read parameter, `self`, a field of a `let`, a `mut` argument, a constant |
| `check/1057-unused-binding-types` | rejects | E0161: safe fix on `let x = 1`; review on a `Result` and on an `Unknown` value |
| `check/1058-string-plus` | rejects | E0038 on two `String` bindings, E0042 on `String % Int` |
| `check/1059-no-type-cascade` | rejects | E0199 in an expression, and an E0160-dropped binding, give no E0200 |

`check/1018` is re-blessed: its whole-binding fixes become safe where the value is known not to be
risky. Cases `009`, `011`, `112` and `154`'s first draft had repeated positional `Int`s or a
positional `Bool`; `002` called a newtype's `.value` as a method. All re-authored (T-21).

## Deferred

| # | Finding | Why deferred |
| --- | --- | --- |
| 1 | Each binding stores a settled type up to 128 deep; 20k chained `Some(…)` lets take seconds and hundreds of MB in debug (rust r1 MINOR) | Adversarial input; share types with `Rc` when profiling says so (#247) |
| 2 | `-(128)` as `Int8` is E0201, but `agl fmt` removes the parentheses and `-128` is accepted (spec r1 MINOR) | Folding through `ParenExpr` is one line once the formatter's rule is settled; no user code writes it. Done in #48 (decision T-24) |
| 3 | A closure that wrongly returns `Int`, then matched with `Ok`/`Err` arms, gives one E0200 per arm; `f < g` on two different function types gives two (spec r1 MINOR) | Each arm is its own pattern; collapsing needs the pattern pass of 008b. Done in #48 (decision T-25) |
| 4 | A `mut self` method called on a `let` binding is not E0400 yet | Needs method resolution in the scope walk, slice 008b |
| 5 | E0171's signature comparison still uses slice 007's stand-in (N-27) | Slice 008b swaps in `Ty` identity with the member work |

## Review

- spec-reviewer (design, 8f773e5): fix-then-ship — 0 BLOCKER, 11 MAJOR folded into this
  revision: invariant type arguments, member fits union, `Never` skipped in joins and `assert
  false`, E0210 for every undecided variable at a `let` (T-9, T-16 now follow DOC-SPEC 6),
  closure results inferred (IMP-11), `risky` sees inside `Option`, unary `-` on `Duration`,
  contracts/laws/ranges, T-5b raised to the user, cascades (`if` without `else`, interface
  `impl`s, the parser's E0038). MINORs taken: E0320 in a non-`Option`/`Result` function whatever
  the operand, float overflow, E0042, more pins; std signatures recorded as STD-1.
- rust-reviewer (review, 8c1ff58): fix-then-ship — 3 MAJOR fixed: literal variables keep their
  literals beside the table and merge smaller-into-larger with an undo log (a 20,000-literal list
  types in linear-log time, unit tests in `ty.rs` and `lib.rs`); the E0400 marker lookup is a set
  in `Resolved`; one `attempt` helper does every trial unification. MINORs fixed: rollback undoes
  merges, sentinels and placeholder bindings gone, `names_binding`'s doc restored, one
  `literal_default`, `enter`/`leave` kept in step for a node with no kind, table doc. Deferred #1.
- spec-reviewer (review, 8c1ff58): fix-then-ship — 8 MAJOR fixed: `impl` and `interface` bodies
  were never typed (law bodies, methods); string literal patterns; a closure's error set widened
  by `?` sites when its body fixes part of it; `<` on built-ins (T-23); E0038 once per chain at
  the operator, either side, in the parser's words; `risky` sees inside tuples and records
  (T-8); condition pins for `while`, `assert`, `expect`, `ensures`, laws; T-21 raised to the user.
  MINORs fixed: `todo?` and `Never` error members; note wording; E0311 pins for `foreign fn` and
  the `impl I for T` exemption. Deferred #2, #3; the labeled one-field pattern is P-9's (008b).
