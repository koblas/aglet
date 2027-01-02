# Contracts and refinements

A refinement type holds only the values inside a range, a length or a
pattern, and a `requires` or `ensures` clause states what a function needs and
what it gives back. The checker proves what interval arithmetic can prove and
reports the rest: nothing is assumed. What cannot be decided before the
program runs is checked while it runs, and a false clause is a trap.

## The problem

A percentage held in an `int` can be 250. A divisor held in an `int` can be
zero. In Go and Rust the type says neither, so each function checks its
arguments again, or trusts a comment. Rust's `NonZeroU32` covers one case, and
a newtype with a checking constructor covers the rest at the cost of wrapping
and unwrapping at every use.

AGL writes the range in the type and has the checker carry it through
arithmetic. The cost is that the checker is deliberately simple: it runs no
solver and tracks no relation between two names, so some code that is correct
needs a guard, a `clamp` or a declared type before it is accepted.

## The form

```rust title="AGL"
module app

type Percent = Int in 0..=100

fn discounted(price: Int, pct: Percent) -> Int {
  price - price * pct / 100
}

fn per_item(total: Int, count: Positive) -> Int {
  total / count
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{discounted(250, 20)} {per_item(90, 4)}")?
  match Percent.of(args.len() + 150) {
    Some(pct) => io.console.print(f"{discounted(250, pct)}")?,
    None => io.console.print("not a percent")?,
  }
  return Ok(())
}
```

<!-- agl: save discount -->

```text title="agl run"
200 22
not a percent
```

The literal `20` is proved to be a `Percent`, and `4` a `Positive`, so neither
call checks anything at run time. `args.len() + 150` is at least 150, so it is
not accepted as a `Percent` directly: `Percent.of` checks it and returns an
`Option<Percent>`. The division in `per_item` needs no guard, because a
`Positive` is never zero.

## The refinement forms

| Form | Example | Proved statically for | Otherwise |
| --- | --- | --- | --- |
| An integer type `in` a range | `type Percent = Int in 0..=100` | Any expression whose interval lies in the range | `Percent.of(x)` returns `Option<Percent>` |
| `Float in` a range | `type Ratio = Float in 0.0..=1.0` | Literals | `Ratio.of(x)` |
| `len` and a range, on `String`, `Bytes` or `List` | `type Name = String len 1..=64` | Literals | `Name.of(x)` |
| `matching` and a pattern, on `String` | `type Sku = String matching "[A-Z]-[0-9]{3}"` | Literals | `Sku.of(x)` |

`Natural`, which is `Int in 0..`, and `Positive`, which is `Int in 1..`, are
built in. The range forms are on the [Ranges](ranges.md) page.

```rust title="AGL"
module app

type Ratio = Float in 0.0..=1.0

type Name = String len 1..=64

type Sku = String matching "[A-Z]-[0-9]{3}"

fn label(name: Name, sku: Sku, share: Ratio) -> String { f"{name} {sku} {share}" }

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(label("widget", "A-100", 0.5))?
  for text in ["B-200", "b200"] {
    match Sku.of(text) {
      Some(sku) => io.console.print(label("part", sku, 1.0))?,
      None => io.console.print(f"{text} is not a Sku")?,
    }
  }
  return Ok(())
}
```

```text title="agl run"
widget A-100 0.5
part B-200 1.0
b200 is not a Sku
```

A refined value is accepted wherever its base type is expected. Arithmetic on
refined values gives the base type with a computed interval, so
`price * pct / 100` is an `Int`. A refined `Int` is stored as an `Int`: the
range documents the value and lets the checker prove things about it, and
does not change the layout.

A `matching` pattern must match the whole text. It allows literal characters,
classes, groups, `|`, `*`, `+`, `?`, `{m}` and `{m,n}`, and nothing else, so
matching takes linear time.

## The interval rules

Every integer expression has an interval, computed over the mathematical
integers.

| Expression | Interval |
| --- | --- |
| A literal `n` | `n` to `n` |
| A parameter, a field or a call result | The range of its type |
| A `let` name | The interval of its initialiser |
| A `var` name | The range of its declared type, or less where a guard has narrowed it |
| The name of a `for` loop over a range | From the lowest start to the highest value the loop visits |
| `a + b`, `a - b`, `a * b`, `-a` | Interval arithmetic |
| `a / b` | Interval division; the interval of `b` must exclude zero |
| `a % b`, with `b` in `1..=m` | `0..=m-1` when `a` is not negative, otherwise `-(m-1)..=m-1` |
| `a.min(b)`, `a.max(b)`, `a.abs()`, `a.clamp(low: l, high: h)` | The matching bounds |

A comparison between a name and an expression with a known interval narrows
the name. In `if n < 10 { A } else { B }`, `n` is at most 9 in `A` and at
least 10 in `B`. A `while` condition narrows its body the same way: in
`while i < 10 { A }`, `i` is at most 9 in `A`. Nothing is learned after the
loop. `a && b` narrows by both sides where it is true, `a || b` by both
negations where it is false, and `!` swaps the two. After an `if` whose block
returns, the rest of the enclosing block is narrowed as the false branch.
Literal and range patterns in a `match` narrow in the same way.

An `assert` narrows the rest of its block as the true branch of an `if` would.
It is the short way to state a fact the checker cannot work out:

```rust title="AGL"
module app

fn next(n: Natural) -> Int {
  n + 1
}

fn after(start: Int) -> Int {
  assert start >= 0, "set by the caller"
  return next(start)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{after(4)}")?
  io.console.print(f"{after(-1)}")?
  return Ok(())
}
```

<!-- agl: exit 101 -->
```text title="agl run"
5
src/main.agl:8:3: trap Assertion: set by the caller
  src/main.agl:8:3
  src/main.agl:14:23
  src/main.agl:12:1
```

The assertion still runs, in `agl run` and in a built program, and only the
checks it proves are dropped. It teaches nothing to its own condition or
message, nor to what follows the block it is in. The function can trap, so its
`traps` line in `agl api` says `Assertion`.

A `var` is narrowed like any other name, until the next thing that can change
it: an assignment, or a call that passes it `mut`. In a loop, a change later
in the body does not end what the condition proved, because the condition runs
again before the next pass:

```rust title="AGL"
fn gcd(a: Int; b: Int) -> Int {
  var x = a
  var y = b
  while y != 0 {
    let t = x % y
    x = y
    y = t
  }
  return x
}
```

```rust title="AGL"
module app

pub fn floor_zero(k: Int) -> Natural {
  if k < 0 {
    return 0
  }
  return k
}

pub fn tally(xs: List<Int>) -> Natural {
  var i: Natural = 0
  for _ in xs {
    i = i + 1
  }
  return i
}

pub fn share(part: Int; whole: Int) -> Int {
  if whole <= 0 {
    return 0
  }
  return part * 100 / whole
}
```

`floor_zero` returns `k` as a `Natural` because the guard above it removed
the negative values. `tally` declares its counter at the type it must keep:
the addition keeps its overflow check, so its result lies inside the range of
its type and `i = i + 1` is accepted. `share` divides by an `Int` that the
guard has proved to be 1 or more.

A guard written `whole != 0`, or an early return on `whole == 0`, also proves
a divisor: the checker keeps "not zero" beside the interval of a local, for as
long as the guard holds. An interval is still one range with no gaps, so that
guard proves nothing else: after it, `whole` is not a `Positive`.

What a guard proved about a `var` ends at the next thing that can change it:
an assignment to it, or a call that takes it as `mut`.

## What an interval diagnostic shows

A diagnostic from the interval rules states what the checker knows, not only
that it could not prove something. It gives the known interval, the range the
position needs, and where the known interval came from.

```rust title="AGL, rejected"
module app

pub fn skip_count(requested: Int) -> Natural {
  var count = requested
  if count < 0 {
    return 0
  }
  count = count - 1
  return count
}
```

```text title="agl check"
src/main.agl:9:10-9:15: error[contract-refinement-not-proved] `count` may be negative
  known:    any Int
  needed:   0 or more, for `Natural`
  because:  `count` is a var of type `Int`
            the guard on line 5 proved 0 or more
            the assignment on line 8 ended it
  fix (review): check it with `Natural.of`, which returns an `Option<Natural>`
    9:10-9:15 -> "Natural.of(count)"
  fix (review): clamp it into `Natural`
    9:10-9:15 -> "count.max(0)"
  docs: agl explain contract-refinement-not-proved
```

The `because` lines name the guard and the assignment that ended it. Guard
`count` again after the subtraction, or return `count.max(0)`.

`agl query interval` answers the same question for any expression, with no
error to prompt it. The place is written as diagnostics print it. On the
first program on this page, column 19 of line 6 is `pct`:

<!-- agl: restore discount -->
```text title="agl query interval src/main.agl:6:19"
src/main.agl:6:19-6:22 `pct`
  known:    0 to 100
  because:  `pct` is a parameter of type `Percent`
```

## `requires` and `ensures`

A `requires` clause speaks about the parameters. An `ensures` clause speaks
about the parameters, `result`, and `old(expr)`, the value `expr` had on
entry. Both are pure `Bool` expressions, written between the signature and
the body.

```rust title="AGL"
module app

fn withdraw(balance: Int; amount: Int) -> Int
  requires amount > 0
  requires amount <= balance
  ensures result == old(balance) - amount
{
  balance - amount
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{withdraw(100, amount: 30)}")?
  io.console.print(f"{withdraw(100, amount: 80 + args.len() * 50)}")?
  return Ok(())
}
```

```text title="agl run"
70
20
```

With one more argument the second call asks for 130 from a balance of 100.
The checker cannot know how many arguments the program gets, so the clause is
checked as the program runs, and it is false:

```text title="agl run -- extra"
70
src/main.agl:13:23: trap Contract: `requires amount <= balance` is false; balance = 100, amount = 130
  src/main.agl:13:23
  src/main.agl:13:23
  src/main.agl:11:1
```

A false clause is a `Contract` trap that names the clause and the argument
values. The program exits with status 101.

A clause is pure: it may read plain values and handles, but it names no
capability, task or resource that it receives as a parameter, `self` or
`result`. The function itself may take an `Io`; its clauses may not use it
(see [A clause that is not pure](#a-clause-that-is-not-pure)).

## What is proved and what is checked at run time

At each call, the checker evaluates each `requires` clause under the interval
rules, with every argument at its interval.

| The clause is | Result |
| --- | --- |
| Certainly false | `contract-requires-violated`, from `agl check` |
| Certainly true, and no operation in it can trap | Accepted, with no check at run time |
| Anything else | Checked at each call as the program runs; false is a `Contract` trap |

`agl run`, `agl test` and `agl build` check every remaining clause.
`agl build --release` keeps `requires` on a `pub` function and leaves the other
clauses of functions out ([What a release leaves
out](../toolchain/build.md#what-a-release-leaves-out)).

The interval rules also judge each `ensures` clause of a function wherever it
returns. One that is certainly true is not checked at run time. Comparisons of the
result with constants can be proved this way; a relation between the result and a
parameter cannot. [`agl query contracts`](../toolchain/query.md#agl-query-contracts)
lists each clause as proved, tried on every input, sampled or unchecked, and
[`agl oracle-diff`](../toolchain/oracle-diff.md) lists the clauses that a change
loosened.

`agl test` tests the function in every case: for each pure function that has an `ensures` clause, the test runner generates argument sets that satisfy
`requires`, calls the function and checks the clause. It tries every argument
set when the parameter types hold at most 1,000 between them, and 100 otherwise
([Generated values](tests.md#generated-values) says how they are chosen). The test is
named after the function, and needs no source. For `withdraw` above:

```text title="agl test"
ok    app.withdraw.contract

1 test: 1 passed, 0 failed
```

A clause that is wrong for some argument fails that test, and the failing
arguments are shrunk before they are printed:

```rust title="AGL"
module app

pub type Percent = Int in 0..=100

pub fn discounted(price: Natural, pct: Percent) -> Int
  ensures result < price
{
  price - price * pct / 100
}
```

```text title="agl test"
FAIL  app.discounted.contract
      seed 0: replay with `agl test --seed 0`
      src/main.agl:6:3: trap Contract: `ensures result < price` is false; price = 0, pct = 0, result = 0
      src/main.agl:5:8: contract test: failed for (0, 0) after 0 shrinks

1 test: 0 passed, 1 failed
```

A price of 0 with no discount is not less than 0: the clause wants `<=`.

### A clause that rejects a wrong body

A contract test finds only what the clause rules out. `ensures result >= 0` holds
for most wrong results. An exact clause leaves one result possible. `pages` counts
the pages that hold `items` items, and its two clauses say that every item has a
page and that no page is empty:

```rust title="AGL"
module app

pub type Items = Int in 0..=1_000_000

pub type PageSize = Int in 1..=1000

pub fn pages(items: Items, size: PageSize) -> Int
  ensures result * size >= items
  ensures (result - 1) * size < items
{
  items / size + 1
}
```

```text title="agl test"
FAIL  app.pages.contract
      seed 0: replay with `agl test --seed 0`
      src/main.agl:9:3: trap Contract: `ensures (result - 1) * size < items` is false; items = 0, size = 1, result = 1
      src/main.agl:7:8: contract test: failed for (0, 1) after 0 shrinks

1 test: 0 passed, 1 failed
```

The body adds a page when the last one is already full. With `ensures result >= 0`
alone, the same body passes. Where no short rule fixes the result, the clause
compares it with a plain version of the function, slow but easy to trust:
`ensures result == plain_total(xs)`.

### A `requires` that refuses most sets

When `requires` refuses over 90% of 1,000 generated argument sets, 1,000 more
are drawn nearer zero. When it refuses over 90% of those too, the test fails
with `test-inputs-unsatisfiable` and names the clause most often false. When
every argument set is tried, the test fails only if `requires` refuses all of
them. The parameter types then let in far more values than the function accepts, and
the fix is a refinement type that holds what `requires` checks.

## A record's `ensures`

A record type may end with one `ensures` clause: a pure `Bool` expression over
its fields, which every value of the type satisfies. It states what a refined
field cannot, a relation between two fields.

```rust title="AGL"
module app

import std.json

type Booking = { first: Int, last: Int }
  ensures first <= last

fn moved(b: Booking; to: Int) -> Booking {
  Booking(first: to, last: to + b.last - b.first)
}

fn read(text: String) -> String {
  let found: Result<Booking, json.Error> = json.decode<Booking>(text)
  return match found {
    Ok(b) => f"{b.first} to {b.last}",
    Err(e) => f"{e}",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var stay = moved(Booking(first: 3, last: 5), to: 10)
  io.console.print(f"{stay.first} to {stay.last}")?
  io.console.print(read("{\"first\":9,\"last\":7}"))?
  stay.last = stay.last - args.len() * 5
  io.console.print(f"{stay.first} to {stay.last}")?
  return Ok(())
}
```

```text title="agl run"
10 to 12
Error(message: "first = 9, last = 7 is not a Booking: `ensures first <= last` is false", path: "")
10 to 12
```

With one argument the assignment to `stay.last` makes the clause false:

```text title="agl run -- extra"
10 to 12
Error(message: "first = 9, last = 7 is not a Booking: `ensures first <= last` is false", path: "")
src/main.agl:24:3: trap Contract: `ensures first <= last` of `Booking` is false; first = 10, last = 7
  src/main.agl:24:3
  src/main.agl:24:3
  src/main.agl:20:1
```

The clause holds wherever a value of the type is made or changed. The checker
judges it there as it judges a `requires`: a clause it proves costs nothing at
run time. A clause that names a constant or calls a function of the program is
never proved.

| Where | A false clause |
| --- | --- |
| A constructor call, a [record update](types.md#record-update) included | `contract-invariant-violated` when the checker knows it is false, otherwise a `Contract` trap |
| An assignment to a field, or to a place inside one | The same |
| A call that is given the value, or a field of it, as a `mut` argument or a `mut self` receiver, after it returns | The same |
| `json.decode` | An `Err` that names the clause and the path of the record |
| A value generated for a [test](tests.md) | The value is drawn again, and shrinking keeps to values the clause allows |

`agl build --release` keeps these checks for a `pub` record. For any other record
it keeps the one in `json.decode`, since the text comes from outside the program,
and leaves the rest out.

Five limits follow from what the checker does not do:

- The clause is checked after each assignment, so two fields that move
  together are written in one constructor call or record update, as `moved`
  does. Two assignments pass through a value the clause may not allow.
- The clause adds nothing to the [interval rules](#the-interval-rules). A
  field that is always from 0 to 63 states it in its own type,
  `index: Place` with `type Place = Int in 0..=63`; the clause states only the
  relation.
- A trap does not undo the change. After a trap in a task, a `Locked` cell
  keeps the value that broke the clause.
- A clause that itself traps passes its trap on, out of `json.decode` too: with
  `ensures last - first <= 100`, a text whose numbers overflow the subtraction
  traps `Overflow` instead of giving an `Err`. Refined fields that bound both
  numbers prevent it, since `json.decode` checks them first.
- A clause that few generated values satisfy ends a test with a generation
  failure. Refined fields bring the values nearer.

## What the compiler rejects

### A value not proved to lie in its refinement

```rust title="AGL, rejected"
module app

type Percent = Int in 0..=100

fn discounted(price: Int, pct: Percent) -> Int {
  price - price * pct / 100
}

pub fn sale_price(price: Int; off: Int) -> Int {
  discounted(price, off)
}
```

```text title="agl check"
src/main.agl:10:21-10:24: error[contract-refinement-not-proved] `off` may lie outside 0..=100
  known:    any Int
  needed:   0 to 100, for `pct: Percent` in `discounted`
  because:  `off` is a parameter of type `Int`
  fix (review): check it with `Percent.of`, which returns an `Option<Percent>`
    10:21-10:24 -> "Percent.of(off)"
  fix (review): clamp it into `Percent`
    10:21-10:24 -> "off.clamp(low: 0, high: 100)"
  docs: agl explain contract-refinement-not-proved
```

Both fixes are `review`, because each changes what the program does. Take
`off` as a `Percent` instead when every caller already has one.

### A divisor that may be zero

```rust title="AGL, rejected"
module app

pub fn per_item(total: Int; count: Int) -> Int {
  total / count
}
```

```text title="agl check"
src/main.agl:4:11-4:16: error[contract-divisor-zero] the divisor `count` may be zero; take it as `Positive`, or guard it, as in `if count != 0 { … }`
  known:    any Int
  needed:   `!= 0`, for a divisor
  because:  `count` is a parameter of type `Int`
  docs: agl explain contract-divisor-zero
```

Integer `/` and `%` have no trap for a zero divisor: the program that divides
by zero does not pass `agl check`. Take `count` as a `Positive`, or guard the
division with `if count != 0`.

### A call that makes `requires` false

```rust title="AGL, rejected"
module app

fn withdraw(balance: Int; amount: Int) -> Int
  requires amount > 0
{
  balance - amount
}

pub fn refund(balance: Int) -> Int {
  withdraw(balance, amount: 0)
}
```

```text title="agl check"
src/main.agl:10:3-10:31: error[contract-requires-violated] this call makes `requires amount > 0` of `withdraw` false: `amount` is 0 here; guard the call, or pass a value the clause allows
  known:    0
  needed:   `amount > 0`, for the `requires` of `withdraw`
  because:  `0` is a literal
  docs: agl explain contract-requires-violated
```

Pass a value the clause allows, or guard the call.

### A value that makes a record's `ensures` false

```rust title="AGL, rejected"
module app

pub type Booking = { first: Int, last: Int }
  ensures first <= last

pub fn weekend() -> Booking {
  Booking(first: 7, last: 6)
}
```

```text title="agl check"
src/main.agl:7:3-7:29: error[contract-invariant-violated] this value makes `ensures first <= last` of `Booking` false: `first` is 7 and `last` is 6 here; guard it, or write values the clause allows
  known:    `7` is 7
            `6` is 6
  needed:   `first <= last`, for the `ensures` of `Booking`
  because:  `7` is a literal
            `6` is a literal
  docs: agl explain contract-invariant-violated
```

Write values the clause allows, or test them with `if` first.

### A clause that is not pure

```rust title="AGL, rejected"
module app

import std.time

fn stamp(io: Io; start: time.Instant) -> time.Instant
  requires io.clock.now() > start
{
  io.clock.now()
}
```

```text title="agl check"
src/main.agl:6:12-6:14: error[contract-clause-not-pure] this `requires` clause names `io`, a capability (`Io`): a contract must be pure, so it may read only plain values and handles
  docs: agl explain contract-clause-not-pure
```

The caller reads the clock and passes the time as a parameter, which the
clause then compares.

### A pattern outside the `matching` subset

```rust title="AGL, rejected"
module app

type Sku = String matching "\\d{3}"

pub fn is_sku(text: String) -> Bool {
  Sku.of(text).is_some()
}
```

```text title="agl check"
src/main.agl:3:28-3:36: error[contract-matching-pattern-invalid] `\d` is outside the `matching` subset: there are no shorthand classes; write `[0-9]`
  docs: agl explain contract-matching-pattern-invalid
```

The message names the first construct outside the subset and its
replacement. Anchors, backreferences and lookaround are outside it too.

## Coming from another language

| Language | A number from 0 to 100 | A precondition |
| --- | --- | --- |
| AGL | `type Percent = Int in 0..=100`, proved by intervals or checked by `Percent.of` | `requires amount > 0`, refuted by `agl check` or checked at run time |
| Go | `int`, with a check in each function | An `if` that returns an error or panics |
| Rust | A newtype with a checking constructor; `NonZeroU32` for a divisor | `assert!` or `debug_assert!` in the body |
| Ada | `subtype Percent is Integer range 0 .. 100`, checked at run time | `Pre` and `Post` aspects |
| TypeScript | `number`, or a branded type with a checking function | A check in the body |

Ada's range subtypes and contracts are the nearest relative. Ada checks a
range when a value is assigned and raises an exception; AGL refuses the
assignment at check time unless the interval is proved, and offers `of` for
the rest. A Rust habit that does not carry over: integer division by zero is
not a run-time panic here, it is `contract-divisor-zero`.

## Look it up

- `agl explain contract-refinement-not-proved`, `contract-divisor-zero`,
  `contract-requires-violated`, `contract-invariant-violated`,
  `contract-matching-pattern-invalid`,
  `contract-impl-requires-forbidden` and `test-inputs-unsatisfiable` print
  each rule with an example and its fix.
  [`contract` diagnostics](../toolchain/diagnostics/contract.md) lists the
  area.
- `agl query interval <path:line:col>` prints what the checker knows about an
  expression. `agl query overflow <function>` lists each integer operation
  that keeps its overflow check.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 12, defines the refinement forms, the interval rules and the
  contract clauses.
- [Numbers](numbers.md) covers the integer types and overflow.
  [Tests](tests.md) covers `agl test`, seeds and generated values.
- Tour lesson: [Contracts](../tour/10-contracts.md).
