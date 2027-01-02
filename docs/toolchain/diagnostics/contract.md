<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `contract` diagnostics

The `contract` area covers `requires`, `ensures` and interval proofs. It has 9 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `contract-impl-requires-forbidden` { #contract-impl-requires-forbidden }

`requires` on a method an `impl` line relies on

A caller through an interface sees only what the interface declares. A method that an `impl Interface for Type` relies on and that has a `requires` clause would tighten the contract in a way such a caller cannot see. The error is at the clause, or at the `impl` line when the method is another package's.

**Example.** `fn Row.get(self, i: Int) -> Int requires i >= 0` beside `impl Table for Row`, whose interface declares `get`.

**Fix.** check the condition in the function's body, or remove the `impl`.

**Look it up.** `agl explain contract-impl-requires-forbidden`

## `contract-clause-not-pure` { #contract-clause-not-pure }

contract clause is not pure

A `requires` or `ensures` clause states what holds before or after a call, so it must be pure: it names no capability, task or resource that it receives from outside, that is a parameter, `self` or `result`. It may read plain values and handles, call functions on them, and name `old(x)` and `result` when these are plain. A clause that did I/O, or read a resource it was given, would act on the world each time it is checked. A resource the clause makes itself from plain values is not judged, nor is a name the clause binds to one. The function itself may take a capability or a resource; only its clauses may not name one. A function literal in a clause is judged by the capture rules instead.

**Example.** `fn after(io: Io, start: Instant) -> Bool requires io.clock.now() > start`, or `fn make(n: Int) -> Feed ensures result.id_of() == n` with `resource type Feed`.

**Fix.** compute the value the clause needs into a plain parameter and state the contract over that, or check the condition in the body.

**Look it up.** `agl explain contract-clause-not-pure`

## `contract-refinement-not-proved` { #contract-refinement-not-proved }

value not proved to lie in its refinement

A value accepted at a refined type must be proved to lie in its range, without a solver: the checker computes an interval for every integer expression (literals; parameters, fields and call results take their type's range; a `let` name takes its initializer's; `+ - * / %`, `-`, `min`, `max`, `abs` and `clamp` compute theirs) and narrows a name by the comparisons and patterns that guard it. A `Float`, `len` or `matching` refinement is proved for literals only.

**Example.** `fn to_pct(x: Int) -> Pct { x }` with `type Pct = Int in 0..=100`, or `let p: Pct = n + 1` with `n: Pct`.

**Fix.** check the value with `Pct.of(x)`, which returns an `Option<Pct>`; clamp it into the range with `x.clamp(low: 0, high: 100)`; guard it, as in `if x >= 0 && x <= 100 { x } else { 0 }`; or, where only the caller's care makes it true, state it with `assert x >= 0 && x <= 100, "…"`, which narrows the rest of its block and traps when it is false.

**Look it up.** `agl explain contract-refinement-not-proved`

## `contract-requires-violated` { #contract-requires-violated }

a call makes a `requires` clause certainly false

At each call to a function of the package, the checker evaluates the callee's `requires` clauses under the interval rules, with each argument at its interval: a literal is one value, a parameter or call result has its type's range, and a comparison that guards a name, or that an `assert` before the call states, narrows it. A clause that no value the arguments can hold makes true is an error. A clause the rules cannot decide, or that its arithmetic makes trap, is checked at run time; so is every clause called through a function value.

**Example.** `positive(0)` where `fn positive(n: Int) -> Int requires n > 0`, or `positive(n)` in the `else` of `if n > 0`.

**Fix.** guard the call, as in `if n > 0 { positive(n) } else { … }`, or pass a value the clause allows.

**Look it up.** `agl explain contract-requires-violated`

## `contract-invariant-violated` { #contract-invariant-violated }

a record's `ensures` clause is certainly false where the value is made or changed

A record type may state a fact about its fields, `type Span = { low: Int, high: Int } ensures low <= high`. It is checked wherever a value of the type is made or changed: a constructor call, a record update, an assignment to a field at any depth, and a call that took the value, or part of it, as `mut`. At each of these the checker evaluates the clause under the interval rules: a field just written has its value's interval, and any other field has its type's range. A clause that no value the fields can hold makes true is an error. A clause that is proved is not run; any other is checked at run time, and a false one is a `Contract` trap.

**Example.** `Span(low: 5, high: 1)`, or `s.count = -1` where the type of `s` ends in `ensures count >= 0`.

**Fix.** pass values the clause allows, or guard the site, as in `if a <= 10 { Span(low: a, high: 10) } else { … }`. When two fields change together, write both at once, `s = Span(low: a, high: b)`, since each assignment is checked on its own.

**Look it up.** `agl explain contract-invariant-violated`

## `contract-matching-pattern-invalid` { #contract-matching-pattern-invalid }

`matching` pattern outside the subset

A `matching` pattern must match the whole text. So that matching takes linear time, a pattern allows only literal characters, classes such as `[a-z]` and `[^0-9]`, `.`, groups `( )`, `|`, and the quantifiers `*`, `+`, `?`, `{m}` and `{m,n}` with `m < n`, each repetition with one spelling (`?`, not `{0,1}`). A pattern holds at most 10000 atoms (a literal character, a class or `.`), each repetition counting as many copies of its operand as its upper bound. Backreferences, lookaround, shorthand classes such as `\d`, anchors and lazy or possessive quantifiers are outside it. Outside a class, each of `\ . [ ] ( ) | * + ? { } ^ $` is written with a `\` before it; inside one, each of `\ ] [ - ^`. The pattern is the decoded string, so the escape `\.` is written `"\\."` in source. The message names the first construct outside the subset.

**Example.** `type Code = String matching "\\d{3}"`, or `type Word = String matching "^[a-z]+$"`.

**Fix.** write the construct within the subset: `[0-9]{3}` for `\d{3}`, and `[a-z]+` without the anchors.

**Look it up.** `agl explain contract-matching-pattern-invalid`

## `contract-divisor-zero` { #contract-divisor-zero }

integer divisor may be zero

Integer `/` and `%` have no trap for a zero divisor: the divisor's interval must exclude zero. A parameter, field or call result has its type's range, so a `Positive` divisor is proved and an `Int` one is not. A comparison that guards a name narrows it, and a guard `b != 0`, an `assert` of it, or an exit on `b == 0`, proves a divisor nonzero when it is a `let`, a `var` or a parameter not taken `mut`, until an assignment or a `mut` pass changes it.

**Example.** `fn ratio(a: Int, b: Natural) -> Int { a / b }`.

**Fix.** take the divisor as `Positive`, or guard it, as in `if b != 0 { a / b } else { 0 }`.

**Look it up.** `agl explain contract-divisor-zero`

## `contract-allocation-forbidden` { #contract-allocation-forbidden }

`@noalloc` function allocates

A function or method marked `@noalloc` does not allocate, in its body or its `requires` and `ensures` clauses. These allocate: a list literal, the empty one included; an f-string with a placeholder; a closure that captures a binding; a value of a recursive sum type, as built (`Some(c)` allocates when `c`'s type holds an `Option` of itself); a call of a function or method not marked `@noalloc`, and a call through a function value, an interface or a bound; an operator that runs an `impl` method not marked; a `for` over a `Seq`; and a record made or changed where its `ensures` is not proved, when that clause does one of these. A call of a marked function allocates nothing here: its own body is checked. The library marks the reads that never allocate (`len`, `is_empty` and `get` on the collections and text, `abs`, `min`, `max` and `pow` on `Int` and `Float`, and `Option` and `Result` queries such as `is_some` and `or`); any other library call allocates. `todo` and an `assert`'s message are built only on the way to a trap, and are not checked.

**Example.** `@noalloc fn total(xs: List<Int>) -> Int { xs.reverse().len() }`, or `@noalloc fn show(n: Int) -> String { f"{n}" }`.

**Fix.** compute the value without allocating, as with a `for` over the list, or remove `@noalloc`.

**Look it up.** `agl explain contract-allocation-forbidden`

## `contract-trap-forbidden` { #contract-trap-forbidden }

`@notrap` function can trap

A function or method marked `@notrap` cannot raise an `Assertion`, `Contract`, `Todo` or `Overflow` trap, in itself or in anything it calls. These are errors in it: an `assert`; a `todo`; a `+`, `-`, `*`, `/` or negation on integers whose result is not proved to fit its type; a `requires` clause of its own, or an `ensures` clause not proved; a record made or changed where its `ensures` is not proved; a call of a function or method not marked `@notrap`, and a call through a function value, an interface, a bound or a union; an operator or an f-string placeholder that runs an `impl` method not marked; a `for` over a `Seq`; and any use that may run code the compiler does not check, of a dependency that is not loaded or a library type it does not model. No library function is marked yet, so every library call is an error. A call of a marked function is accepted: its own body is checked. `OutOfMemory` and `StackOverflow` are outside the promise, so allocation and recursion are accepted.

**Example.** `@notrap fn next(n: Int) -> Int { n + 1 }`.

**Fix.** give the parameters refined types, or guard the value, as in `if n < 1000 { n + 1 } else { n }`; mark the function called; or remove `@notrap`.

**Look it up.** `agl explain contract-trap-forbidden`
