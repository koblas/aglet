# 12. Contracts, refinements and tests

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

The checker proves what interval arithmetic can prove, and the test runner checks the rest. No solver runs in the loop.

**Refinements.**

| Form | Example | Proved statically for | Otherwise |
| --- | --- | --- | --- |
| Any integer type `in` a range | `type Percent = Int in 0..=100` | Any expression whose interval lies in the range | `Percent.of(x)` returns `Option<Percent>` |
| `Float in` range | `type Ratio = Float in 0.0..=1.0` | Literals | `Ratio.of(x)` |
| `len` range on `String`, `Bytes`, `List` | `type Name = String len 1..=64` | Literals | `Name.of(x)` |
| `matching` on `String` | `type Sku = String matching "[A-Z]-[0-9]{3}"` | Literals | `Sku.of(x)` |

- A refined value is accepted wherever its base type is expected. A refinement's base may itself be a refinement, but the chain of bases must end at a type that is not one. A cycle of refinement bases, a refinement that is its own base included, is error type-refinement-cycle-forbidden, reported once per cycle at the declaration that closes it; no use of a type in the cycle reports contract-refinement-not-proved or contract-divisor-zero. A chain of refinement bases may be at most 128 levels deep; a deeper chain is type-refinement-chain-excessive, as a cycle is. With each level's type arguments put in, a refinement's base type may hold at most 1024 types, counting each occurrence; a larger one is type-refinement-base-oversized.
- Arithmetic on refined values yields the base type, with a computed interval. A refinement does not itself implement `Add`, `Sub` or `Mul`; only its base does, so generic code bounded by them also computes at the base type. Nor does a refinement implement any other interface with a member that returns `Self` or takes `Self` as `mut` (the receiver included) or inside a function type: a call that needs such a bound at a refinement reports an unmet bound (type-bound-not-satisfied). An operand of an operator is always read at the base type, so an `impl` of `Add`, `Sub`, `Mul` or `Ord` on a refinement is error type-impl-duplicate. A refinement's own `impl` of any other interface stands, and its members are checked at the refinement.
- `matching` patterns must match the whole text. They allow literals, classes, groups, `|`, `*`, `+`, `?` and `{m,n}`, and no backreferences or lookaround, so matching takes linear time. A pattern outside this subset is error contract-matching-pattern-invalid at the pattern, and the message names the construct. A repetition has one spelling: {0,1}, {1,1} and {m,m} are outside the subset, and are written ?, the atom itself and {m}. A pattern whose expanded length passes 10 000 atoms is contract-matching-pattern-invalid too, each repetition counting as many copies of its operand as its upper bound.
- A refined `Int` is stored as an `Int`. A range documents a value and lets the checker prove things about it; it does not change the layout. For a fixed layout use a sized type.

**Interval rules.** Every integer expression has an interval, computed over the mathematical integers. Where the interval of a result lies inside the range of its type, the operation needs no overflow check. Where it does not, the check stays and the operation can trap. The rules are written for `Int` and apply to every integer type.

| Expression | Interval |
| --- | --- |
| Literal `n` | `n` to `n` |
| A parameter, field or call result | The range of its type |
| A `let` name | The interval of its initializer |
| A `var` name | The range of its declared type, or less where a guard has narrowed it (see below) |
| The name bound by a for loop over a range | From the lowest value the start can take to the highest value the loop can visit: the end itself under ..=, and one less under ..< |
| `a + b`, `a - b`, `a * b`, `-a` | Interval arithmetic |
| `a / b` | Interval division. The divisor must be proved nonzero (contract-divisor-zero): its interval excludes zero, or it is a name narrowed by a live guard `b != 0`, or by `b == 0` when false |
| `a % b`, with `b` in `1..=m` | `0..=m-1` when `a` is non-negative, otherwise `-(m-1)..=m-1` |
| `a.min(b)`, `a.max(b)`, `a.abs()`, `a.clamp(low: l, high: h)` | The matching bounds |

A comparison between a name and an expression with a known interval narrows the name:

- In `if n < 10 { A } else { B }`, `n` is at most 9 in `A` and at least 10 in `B`.
- `&&` narrows by both sides in the true branch. `||` narrows by both negations in the false branch. `!` swaps the branches.
- A `while` condition narrows the loop body as an `if` condition narrows its true branch. For a `var`, what it taught ends at the next thing in the body that can change the `var`. A change later in the body does not end it, because the condition is checked again before each pass. Nothing is learned after the loop: a `break` leaves while the condition still holds.
- After an `if` whose block has type `Never`, the rest of the enclosing block is narrowed as the false branch.
- Literal and range patterns in `match` narrow the same way.
- A comparison `n != 0`, or `n == 0` when false, and a wildcard or binding arm after an arm whose pattern holds 0, give `n` the fact "not zero". The fact sits beside the interval, which stays one range, so it proves a divisor and no refinement. It ends where any narrowing of `n` ends.
- A `var` is narrowed like any other name, so `if start >= 0 { s.slice(from: start, to: n) }` needs nothing more. What was learned ends at the next thing that can change the `var`: an assignment to it, or a call that takes it as `mut`. This is sound because a value has no second name: nothing else can change it.
- A fact learned before a loop does not hold inside the loop when the body changes the `var`. A function literal never ends a narrowing, because it works on its own copy of a captured variable and may not assign to it (closure-capture-immutable, section 5).
- A counter is best given its type: `var i: Natural = 0`. The result of an operation that keeps its overflow check lies inside the range of its type, so `i = i + 1` is accepted. When a `var` of type `Int` is refused at a refined type and declaring the type would clear it, the diagnostic offers that as the fix.
- An `assert` narrows like a guard. After `assert start >= 0, "..."`, the rest of the block is narrowed as the true branch of `if start >= 0` would be. This is sound because execution does not pass a false assertion, and the check stays at run time. It is the short way to tell the checker a fact it cannot work out: `assert start >= 0, "set by the caller"` and then `s.skip(start)`, in place of `Natural.of(start)` and a `match` on a `None` that cannot occur. The function can then trap, and its `traps` line says so.

The checker tracks no relation between two names. An expression is accepted at a refined type when its interval lies inside the range (contract-refinement-not-proved). The diagnostic offers `R.of(x)` and `x.clamp(...)` as fixes. For a refinement of a refinement, R.of takes the root type and checks every level of the chain, so the fix clears the diagnostic; when a level between R and the root is an opaque refinement of another module, R.of takes that level instead, since only its home module makes its values. A refinement's type path reaches `R.of` and the items of `R`'s own `impl`s, not its base's associated functions: `Natural.parse(s)` is error name-member-unknown, and the message names `Int.parse`.

**What an interval diagnostic shows.** A diagnostic from the interval rules states what the checker knows, not only that it could not prove something. It gives three things:

1. **Known:** the interval the checker computed for the expression.
2. **Needed:** the range the position requires, and the parameter or type that requires it.
3. **Because:** where the known interval came from. This is a declared type, an initializer, a guard, or the event that ended a narrowing, such as an assignment to a `var`.

```text
contract-refinement-not-proved: `count` may be negative
  known:    any Int
  needed:   0 or more, for `count: Natural` in `Seq.skip`
  because:  `count` is a var. The guard on line 12 proved 0 or more,
            and the assignment on line 14 ended it
  fix:      Natural.of(count), or declare `var count: Natural`
```

The JSON form carries the same three as the fields `known`, `needed` and `because`, with intervals written as ranges and each cause given a span. The rule covers a value refused at a refined type, a divisor that may be zero, and a `requires` clause that is certainly false. `agl query interval <place>` answers the same question for any expression without an error to prompt it.

**Type invariants.** A record type may state a fact that its fields always satisfy, with an `ensures` clause after its fields. A refinement constrains one value; an invariant relates several.

```text
pub type Span = { low: Int, high: Int }
  ensures low <= high
```

1. The clause is a pure `Bool` expression over the field names (`contract-clause-not-pure`). Only a record type may have one in 0.1.
2. It is checked wherever a value of the type is made or changed: at a constructor call, at a record update, after an assignment to a field, when a call that took the value as `mut` returns, and when `std.json` decodes one, which fails with a decode error.
3. Where the interval rules show it certainly false, that is error `contract-invariant-violated`. Where they show it certainly true, no check is emitted. Otherwise the check runs, and a false one is a `Contract` trap that names the type, the clause and the field values.
4. A change that needs two fields to move together is written as one record update, so that the invariant is never checked half way.
5. Generated test values satisfy it, as they satisfy refinements. `api.agli` shows the clause. `agl build --release` keeps the check for `pub` types and drops it for the rest. The check when `std.json` decodes a value stays for every type.
6. Code that holds a value may rely on the invariant. The checker itself uses it only where the interval rules can, which is a field compared with a constant, because it tracks no relation between two names.

A function that takes a `Span` needs no `requires low <= high` of its own. The idea follows Rattle’s invariants on types, checked here by intervals and at run time and not by proof.

**Contracts.**

- `requires` speaks about parameters. `ensures` speaks about parameters, `result`, and `old(expr)`, the value `expr` had on entry. old takes exactly one expression (call-arguments-mismatch), and old(result) is error type-value-mismatch, because result has no value on entry. So is a name inside old that is bound within the ensures clause itself, such as a closure parameter or a match binding: type-value-mismatch at that name, since it too has no value on entry. A parameter or package item named old or result keeps its own meaning inside ensures: the program's name wins.
- Both are pure `Bool` expressions (contract-clause-not-pure).
- At each call, the checker evaluates `requires` under the interval rules. Certainly false is error contract-requires-violated. Certainly true removes the run-time check. A clause counts as certainly true only when, in addition, no operation in it can trap at any allowed value: no possible overflow and no divisor that may be zero. Otherwise its check stays. Anything else is checked at run time.
- `agl test`, `agl run` and `agl build` check every remaining clause. `agl build --release` keeps `requires` on `pub` functions and drops the rest.
- A false clause is a `Contract` trap that names the clause and the argument values.
- For each pure function that has an `ensures` clause and parameters whose types implement `Data`, the test runner calls the function with 100 generated argument sets, or with every argument set when there are few (see Generated integers below), keeps those that satisfy `requires` and checks `ensures`. If over 90% of generated sets are discarded it reports test-inputs-unsatisfiable and suggests a refinement type.

**What makes a contract exact.** A contract is worth what it rules out. `ensures result >= 0` holds for most wrong answers. State what fixes the result, or compare it with a plain version of the same function, which a clause may call because it is pure:

```text
pub fn pages(items: Items, size: PageSize) -> Int
  ensures result * size >= items         // every item has a page
  ensures (result - 1) * size < items    // no page is empty
{ (items + size - 1) / size }

pub fn total(xs: List<Amount>) -> Int
  ensures result == plain_total(xs)      // the fast form agrees with the plain one
```

**How a contract is backed.** Each `ensures` clause of a function has one of four statuses, strongest first:

| Status | Meaning |
| --- | --- |
| `proved` | The interval rules show the clause certainly true wherever the function returns, judged as a `requires` clause is at a call. No run-time check is emitted |
| `every input` | The contract test calls the function with every argument set that satisfies `requires` |
| `sampled` | The contract test tries generated argument sets, so a wrong result can go unseen |
| `unchecked` | No contract test can run: the function is not pure, or a parameter’s type does not implement `Data`. The clause is checked only when a call reaches it in a test or debug build |

1. `agl query contracts [fn]` lists each clause with its status, and for a `requires` clause the number of calls where it is proved and the number where it is checked at run time.
2. The status follows from the code and the types. It does not depend on a test run, and it does not say that the test passes, which is `agl test`’s answer.
3. `every input` is not given to a function that can walk a `Map` or a `Set`, whose order may change the result. It is `sampled`. A generic function has no contract test in 0.1, so its clauses are `unchecked` unless they are proved.
4. The status is not written to `api.agli`, because an edit to a body can change it and an interface file must not change when only a body does.

**Tests.**

| Form | Lives | Runs with |
| --- | --- | --- |
| `fn test_name(t: Test)` in `*_test.agl` | A sibling file in the module's directory. It sees the module's private items | Simulated `Io` |
| Example in a `///` comment | On the item it documents | Simulated `Io` |
| Contract and law tests | Generated; no source | Pure |
| Specification tests | The same form, in `spec/*.spec.agl`. A file under `spec/` is a module of its own, named by its directory like any other (`my_service.spec`), and imports the modules it tests, so it sees only their `pub` items. These are a protected path | Simulated `Io` |
| Integration tests: the same form, in `spec/*.integration.agl` | `spec/` | The real `Io` from `t.system()`. Runs only under `agl test --integration` |
| `@budget(...) above bench "..." { }` | A file under spec/, so that budgets are human-owned. A bench in any other file is error test-bench-misplaced | `agl bench` |

```text
// Test
t.io                                               // the simulated Io for this test
fn equal<T: Data>(self, got: T; want: T)           // reports both values
fn not_equal<T: Data>(self, got: T; unwanted: T)
fn check(self; that: Bool, reason: String)         // for what equal cannot say
fn fail(self, reason: String) -> Never             // stops this test
fn forall<T: Data>(self, body: fn(Test, T))        // generated values, shrunk on failure
fn simulated(self; seed: Int) -> Io                // a second world with a fixed seed
fn system(self) -> Io                              // integration test files only
```

```text
// src/quotes/quote_test.agl
module my_service.quotes

import std.time

fn test_quote_times_out(t: Test) {
  let deps = Deps.fake(pricing_delay: time.seconds(2))
  t.equal(quote(t.io, deps, "A-100"), want: Ok(Unavailable))
  t.equal(t.io.elapsed(), want: time.ms(800))
}

fn test_discount_never_raises_the_price(t: Test) {
  t.forall<(Money, Percent)>(fn(each, (price, pct)) {
    each.check(that: discounted(price, pct) <= price, reason: "the discount raised the price")
  })
}
```

A fenced example in a `///` comment is compiled as the body of a test function, with `t: Test` in scope. It passes and fails the way a test does.

- A test is a private function whose name starts with test\_ and whose only parameter has type `Test`, declared in a test file. The parameter is named `t` by convention; any name is accepted. The function's name is the test's name. It returns nothing, or a `Result<(), E>` so that `?` can be used. There is no test keyword: the file, the test\_ prefix and the signature identify a test. A test\_ function with any other signature is error test-signature-invalid. Any use of a test\_ function is error test-call-forbidden: only the runner calls a test. Every other function in a test file is a helper, whatever its signature, and a helper that nothing calls is error test-helper-unused. The diagnostic suggests the prefix, so a test with a forgotten prefix cannot go unrun in silence. A test fails if a check on `t` failed, if it trapped, or if it returned `Err`. A failed check is reported and the test continues; `t.fail` stops it.
- `t.forall<T>(body)` runs `body` 100 times, or once for every value when there are few, with generated values of type `T`, and passes each run its own `Test`. Use a tuple type for several values. Generators are derived from the types and respect refinements. They exist for every type that implements `Data`. A failure is shrunk and printed with its seed; `agl test --seed n` replays it.
- Every interface law runs against every implementation, with generated values. This covers each `impl` the package declares, and a generic `impl` at each instance the package uses; built-in implementations are not tested. A law's parameter types must be `Data` (type-data-not-satisfied): reported at the law when no implementation can make one `Data`, and at an `impl` whose type, put for `Self` and the interface's type arguments, makes one not `Data`.
- Test files share their module's namespace, so they see its private items, and the test files of one module see each other's items, except that an item declared in an integration test file may be used only from another one, and an `impl` there must be for a type declared there (test-integration-item-forbidden). They are left out of builds, and no other file may refer to an item declared in one (test-item-use-forbidden). For the same reason an `impl` in a test file is error test-shipped-impl-forbidden unless its type or its interface is declared in a test file: a test must not change which `impl` the shipped code sees. `Test` is a capability: it is second-class, exists only in test files (test-type-forbidden), and a helper that checks anything takes `t` as a parameter.
- Generators, simulated `Rand`, `rand.Seeded` and the simulated scheduler all use SplitMix64, and draw from it the same way, so results match across implementations. A float is the top 53 bits of one output times 2⁻⁵³. An int in a span of n values rejects outputs at or above the largest multiple of n not above 2⁶⁴ and takes the next accepted output modulo n, added to the low end. Every draw takes whole 64-bit outputs, and `bytes(n)` drops the rest of its last output. `Seeded.from(seed)` starts from the seed's 64-bit two's complement, and `Seeded.from_entropy(r)` from `r.bytes(8)` read little-endian. `bool` is `int(0, 1) == 1`. `pick` of an empty list draws nothing. `shuffle` is Fisher–Yates from the end: for i from n − 1 down to 1 it swaps item i with item `int(0, i)`. `split` seeds the child with the parent's next output. `rand.Secure` takes one `Rand` output for each 64-bit word. `token` is URL-safe base64 (RFC 4648 §5) without padding. Two `rand.Seeded` values are equal when their states are, and `string.debug` writes `rand.Seeded.from(state)`. `Rand` and `rand.Secure` are suitable for cryptographic use outside simulation; `rand.Seeded` is not.
- A `time` budget compares the median of repeated runs. `allocs` and `bytes` budgets are exact counts and are deterministic. So is a copied budget, which counts the bytes duplicated by writes to shared values and by task crossings (section 10).
- Every test result reports the allocations and bytes the test used, so a regression shows without a bench.

**Generated integers.** These rules hold for contract tests, law tests and `t.forall`.

1. **Every value when there are few.** When the parameter types hold at most 1000 argument sets between them, the test tries each one once, in a fixed order, and no seed is involved. `Bool`, sums, integer ranges, and tuples, records and options of these can qualify. A string, a character, a float or a collection never does. A requires clause may then refuse most of the sets, and is reported only when it refuses them all.
2. **The ends.** Otherwise the first run gives every integer its smallest value and the second its largest. In later runs one integer in ten is an end of its range, or zero where the range holds it.
3. **Constants from the code.** Half of the rest are taken from the integer constants in the function under test, its clauses and the package functions it names directly, each with the values one below and one above it. For `t.forall` the test function takes the place of the function under test. A threshold in the code is where a mistake is likely and a random value seldom lands.
4. **The whole range.** Half of what remains can be any value of the range. Its distance from zero, or from the end nearest zero, is drawn by first choosing a number of bits, so small and large values are equally likely.
5. **Near zero.** The others lie in a window around that point that grows with the run.
6. **Refused values.** When over 90% of 1000 sets are discarded, 1000 more are drawn without rules 3 and 4, and the test reports test-inputs-unsatisfiable only when over 90% of those are discarded too. A record that breaks its type’s clause is drawn again in the same two steps.
7. **Slow calls.** The sets that use rules 3 and 4 may spend a tenth of the test’s step budget between them. The one that runs out is given up, and the rest are drawn without those rules. So a correct function whose work grows with its argument does not fail for being slow.

An edit to the code can change the constants, and so the values that one seed gives. `agl test --seed n` replays a failure on the code that failed.

**Caching.** A test that touches only simulated `Io` always gives the same result. Its cache key is a hash of the test, the checked form of every function it can reach, and the toolchain version. `agl test` reruns only tests whose key changed.

**Mutation testing.** `agl mutate` changes one operator, constant or branch at a time and reruns the affected tests. Each surviving mutant is reported as a diagnostic at the changed span.
