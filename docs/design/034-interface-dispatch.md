# 034: Interface dispatch in the interpreter

**Implements:** DOC-SPEC (rev 314) 6 (interfaces, impls, bounds, conditional impls, operators,
coherence, "Generics": "compiled once for each set of type arguments", "Compilation"), 7 (`is`
patterns), 9 (unions, "Interface methods on a union", `find_cause`), 13 (built-in `Ord` and
`Show`; the `Ord` users among the collections and `Seq`), 15 ("Interpreter"). Builds on 015
(interface paths), 018 (bounds), 019 (union methods), 028, 031, 032. Assumes 033 (ruling #129:
an impl on a refinement of an interface its base implements is E0231 and takes no part in
lookup). **Pitfalls:** INV-5, INV-6, INV-10. **Issues:** #127, #139. **Status:** implemented

## Scope

| In | Out (owner) |
| --- | --- |
| `x.m()` through a bound, `I.m(a)`, `T.make()`; conditional and blanket impls; impls for tuples, `()` and function types; a bounded generic function and `R.of` as values (`xs.map(shown)`, `xs.map(Pct.of)`); generic inherent methods | `I.make()`, which the checker always rejects (E0199); a refinement's own impl through a bound (E0240 until 033) |
| `+ - *` through `Add`/`Sub`/`Mul`, `< <= > >=` and `cmp` through `Ord`; `Ord` in `sort`, `sort_by`, `Map` and `Set` members, `Seq.min`/`max`/`to_set` | Traps, their kinds and the report (#96) |
| `Show` in `f"{x}"` through a bound, of a package type, of an error union | `Show` of `Option`, `Result`, `Seq` (#121) |
| Methods on an error union, a union passed as a bounded `T`, `is` patterns, `find_cause` | `Cancelled` and other std error types as union members (step 5) |

## Design

**Monomorphization in lowering** (DOC-SPEC 6: "one copy per distinct set of type arguments,
with static dispatch"). Lowering makes one `ir::Func` per *instance*: a function or method
declaration plus a concrete type for each of its type parameters, the enclosing `impl`'s
included. Non-generic functions, constants and tests are the roots, lowered as today; an
instance is created the first time a lowered body references it and lowered from a worklist.
Every type fact a body reads is substituted with the instance's map (`ParamId` → concrete
`Ty`) before use. The interpreter keeps no type information beyond the union tag below, and
chooses nothing at run time: each dispatch site is resolved once per instance, at lowering.

**New checker facts** (`types::Facts`, recorded in the walk, settled after the file like
`lits`; they may name the body's own type parameters):
- `targs: node → Vec<(ParamId, Ty)>`: every variable `record_bound_uses` creates, so a
  generic function, method, associated function, constructor or function value has the
  impl's and its own arguments. (`Callee.targs` keeps only the function's own.)
- `dispatch: node → (iface, member, Self)`: `bound_call`, `union_call`, `I.m(…)` (its
  `self_ty`), `T.make()`/`I.make()`, and a compiler-provided method on a concrete type
  (`1.cmp(2)`).
- `ops: BinExpr → operand type` for `+ - * < <= > >=`.
- `show_tys: placeholder → Ty` (replaces `ShowFact`; the choice moves to lowering), with
  `show_names` for the not-built messages.
- A std member's order is read from its `targs`: `T` for `sort`, `Set` and `Seq` members, `K`
  for `sort_by` and every `Map` member, bound or not (`Map.get` has no bound but searches by
  `K`'s order; DI-2).
- `is_pats: IsPat → member type`; `causes: find_cause callee → (type of e, T)`.

**Choosing an impl** for `(iface, Self)` with `Self` concrete: `env.impl_for` (so 033's E0231
drop applies, and a refinement falls back to its base), plus a scan of the `Other`-keyed impls
for a function type, which `impl_for` does not match. The impl's own parameters are bound by
`fit`, and the method's instance is `(impl method, binds)`. With no impl, a built-in
implementation: `Ord` on every integer, float, `String`, `Bytes`; `Show` on primitives but
`Bytes` and on `()`; `Add`/`Sub`/`Mul` on numbers. These lower to `Binary`, `Show`, or a new
`Expr::Cmp` (built-in `cmp`, giving an `Ordering`). `Self` an error union lowers to a `match`
on the member tag with one arm per member, each arm the member's resolved call (DOC-SPEC 9:
"a `match` the compiler writes"). `Self` that settles to `Unknown`, a variable, or a type
parameter with no instance lowers to an internal-error node: nothing is guessed.

**Operators.** `a + b` on a package type is `Call(add instance, a, b)`; `a < b` is
`Expr::OrdTest { op, ord: Call(cmp instance, a, b) }`, which reads the `Ordering` variant.
`==` stays structural (not overridable).

**`Ord` in natives.** `Expr::Std` gains `ord: Option<OrdBy>`, `OrdBy = Builtin |
Func(FuncId)`. The interpreter holds the witness in a field, saved and restored around the
native call (a user `cmp` may call `Map.get` on another key type). Natives order through
`Interp::order(a, b, loc) -> Eval<Ordering>`, so a trap in a user `cmp` ends the test through
the existing failure path. `sort` and `sort_by` use a hand-written stable merge sort, and
binary search, dedup and set merges are written against the fallible comparator, so a
comparator that is not a total order gives a permutation and never a panic. The `Native`
signature and arities are unchanged.

**Union tag.** `Data` gains `targs: u32`, an id into `Program::type_args` (interned text of
the concrete type arguments of a package generic type; 0 for none or for arguments with an
`Unknown` part). It is set where lowering constructs the value. A union's member is then
`(TypeId, targs)`: members are distinct nominal types (DOC-SPEC 4), and a refinement counts as
its base, so the pair names the member held. `Pat::Is { ty, targs, pat }` tests it. `==`
compares tags when both are non-zero, so `Err(Box<Int>([]))` and `Err(Box<String>([]))` held in
one union differ; ordering, search and printing ignore the tag.

**`find_cause<T>`.** Lowering synthesizes one function per `(static type of e, T)`, memoized
so a recursive type (`Nested(outer: Wrapped)`) gives a recursive function. Its body is a fixed
traversal from the declared type: `T` itself gives `Some(e)`; an error union matches on the
tag; `Option` enters `Some`; a record or variant tries its fields in declaration order, depth
first, skipping fields whose type cannot hold `T`; collections and everything else give
`None`. The "can hold" walk is the one E0350 uses, so the traversal and the diagnostic agree.

The synthesis is capped like instances (below), so a type that does not close
(`Nest<T> = | Leaf(v: T) | More(next: Nest<Option<T>>)`) gives a traversal whose deep arm is a
not-built node, reached only by a value that deep.

**Checker changes.** Union membership tries the members of the same head when the value's type
is not itself a member, so `Err(Box(v: "s", w: 0))` checks against `Box<Int> | Box<String>`;
`Result` widens only at depth 0 (DI-1); a method of an `impl I for` a function type is found by
its target; `1.cmp(2)` on a literal uses the built-in `Ord`; a `mut self` method through a bound
records its receiver as a place.

**Instantiation cycles.** Ruling #139 (DOC-SPEC 6, rev 317): a generic function that calls
itself, directly or through other generic functions, with type arguments that grow on each round
is E0251 at the definition, at the call that closes the cycle. `types/inst_cycle.rs` runs after
the type pass over every unit: one node per type parameter, an edge `P → Q` for each use that
gives `Q` a type holding `P`, growing when that type is more than `P`. The uses are the checker's
facts: `targs` of package items, and `dispatch`, `ops` and `show_tys` at a type that is not a bare
parameter, through the package impl that covers it. A growing edge inside a strongly connected
set is one E0251, at its first growing use in unit and source order.

**Limits.** The lowering limits stay as a backstop: a type argument nested deeper than 64 or
larger than 256 parts, past 2,000 instances, or past 500 instances of one declaration, the
reference lowers to a not-built node (DI-3). A program that checks reaches them only through a
cycle the graph does not see, one that closes through a bound call on a bare parameter (#145),
or through a finite but very large set of instances. Stack depth inside dispatch counts in the
existing call-depth limit.

## Errors and recovery

E0251, instantiation cycle (ruling #139), from the checker. Lowering stays total. Running never panics: a user `cmp`, `add` or
`show` that traps ends its test through the failure path on `main`; #96 owns its report.

## Spec gaps

- **DI-1** The union tag is set at construction. DOC-SPEC 4 allows subtyping in three places
  only, so `Result` widens its error set only where it is itself the compared type; below a type
  argument it does not (E0200), and a value never changes member. Tags take part in `==` when
  both are known. Type arguments are invariant, so the key is the exact text of the arguments:
`Box<Pct>` and `Box<Int>` are two members.
- **DI-2** A `Map` or `Set` member orders by its key's `Ord` even where its line carries no
  bound: DOC-SPEC 4's type table requires `K: Ord`. An item type the checker left open uses
  the built-in order.
- **DI-3** Polymorphic recursion: ruled (#139, DOC-SPEC 6 rev 317), E0251 as above. Open in the
  graph: a cycle that closes only through a bound call on a bare parameter, and a std member's
  `Ord` at a non-parameter type (#145).
- **DI-5** A value that fits two members of one head is E0200 unless a written type decides;
  E0210, literal ranges and refinement arguments are #143.
- **DI-4** `sort` with a `cmp` that is not a total order returns some permutation of its input,
  stable for the pairs the `cmp` orders consistently.
- An interface method cannot have type parameters of its own (`FnSig` takes none, and an impl
  method that differs is E0230), so dispatch never needs a method's own arguments.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0013-dispatch` | accepts | bounds, `I.m` choosing the interface, conditional impls, `Show` through a bound, user operators, `Ord` in `sort`, `Seq.min`/`max`, `Map`/`Set` keys and `to_set`, union methods, `is`, `find_cause` depth first |
| `test/0014-dispatch-instances` | accepts | `Box<Int>`/`Box<String>` and `(Int, Int)`/`(String, String)` through one bound; union members of one head with `is`, `?` widening and `find_cause<Box<Int>>`; a union of a conditional impl's instances; blanket impl, impls for `()` and a function type; `T.zero()`; `xs.map(shown)`, `xs.map(Pct.of)`; `Pct` under `T: Show` and `T: Ord`, as a `Map` key, and its own `Describe`; `sort_by` with a package `Ord` key; `==` on one-head union members (DI-1); a generic inherent method; a generic recursing on a smaller instance |
| `test/1007-dispatch-traps` | rejects | a trapping `cmp` from `sort` and from a `Map` key, overflow in a user `add`, an inconsistent `cmp` (a permutation, DI-4), a `find_cause` type that does not close |
| `test/1003-not-built-yet` | rejects | loses its three #127 tests |
| `check/1175-nested-result-widening` | rejects | `Result` widening at the top accepted, below a type argument E0200 (DI-1) |
| `check/1176-union-member-ambiguous` | rejects | a member decided by its arguments or a written type accepted; one both members fit E0200 (DI-5) |
| `check/1177-instantiation-cycle` | rejects | E0251: direct growth (`Wrap<T>`, `(T, T)`), three growing calls in one cycle reported once, a cycle through two functions at its growing call, a cycle through an impl's `f` placeholder (DI-3) |
| `check/0070-generic-recursion` | accepts | recursion at the same type, parameters that trade places, growth that does not lead back, mutual recursion at one type, `Show` of a nested `Wrap` through a bound |

## Review

- spec-reviewer (design, note draft): fix-then-ship. 5 MAJOR fixed here: nested `Result` widening restricted to the top (DI-1); the tag key made canonical; DI-3 sent to ruling #139 and pinned past the depth limit; `find_cause` synthesis capped; cases added for `sort_by` with a package key, `Seq.min`, `Pct` as a key and a conditional impl's union members. MINOR: DI-2 now cites the type table; the `Set.from` count assertion dropped.
- rust-reviewer (review, 99270e9): fix-then-ship. BLOCKER fixed: a type argument that doubles per call is capped at 4,096 parts. 2 MAJOR fixed: std functions as values carry their order; the instance cap is pinned (and a per-declaration cap of 1,000 added so one runaway generic leaves the rest built). MINOR fixed: one type walker, `cause_fn` borrows, a `trial` helper that fails on literal range errors. MINOR deferred: one source for which std members order, the fn-type impl recorded in the fact, memoized `resolve` (#142).
- spec-reviewer (review, 99270e9): fix-then-ship. 4 MAJOR fixed: tags keep refinement arguments exact (DI-1); `?` and error-set fit use the same-head member match; two fitting members recorded as DI-5 with a rejecting case; literal receivers pinned in 0013. MAJOR 5 (a refinement's own `Ord` beside its base's) depends on #136 / design 033's E0231 and is stated in the PR. MINOR fixed: recursion under the limit and depth-first `find_cause` pinned.
- spec-reviewer (review round 2, a068b41): fix-then-ship. MAJORs 1, 2, 4 closed. Left open and deferred to #143: two fitting members give E0200 where DOC-SPEC 6 names E0210 (with a doubled diagnostic when a literal is out of a refinement's range), and a refinement argument settling to its base member. MAJOR 5 still depends on #136.
- rust-reviewer (review round 2, a068b41): ship. MAJOR (caps bound each factor, not their product) fixed by tighter caps: 256 type parts, 2,000 instances, 500 per declaration. MINOR fixed: `cause_fn` names only on a miss.
