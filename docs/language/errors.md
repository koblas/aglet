# Errors and traps

A failure the caller should handle is a value: a function that can fail returns
`Result<T, E>`, and `E` lists every error type it can return. A bug is a trap,
which ends the task and cannot be caught by the code that raised it. There are
no exceptions.

## The problem

In Java, Python and JavaScript, any call may throw, and the signature of the
callee does not have to say so. In Go, a signature says `error`, an interface:
which errors come back is learned by reading the callee, and a result assigned
to `_` drops the failure without a word. In Rust, a signature names one error
type, and a function that can fail in two ways usually declares an enum to hold
both, with a `From` conversion for each.

In AGL the error set is written in the signature as a closed union, `A | B`.
`?` passes an error up and the compiler checks that the caller's set includes
it. A `Result` cannot be dropped, and an error that is dropped has to be
named. The cost is in the signatures: a function
high in a program lists every kind of failure below it, or wraps them in a type
of its own.

## The form

```rust title="AGL"
module app

pub type NotANumber = { text: String }

pub type TooLarge = { limit: Int }

pub fn NotANumber.show(self) -> String { f"'{self.text}' is not a number" }

impl Show for NotANumber

pub fn TooLarge.show(self) -> String { f"over the limit of {self.limit}" }

impl Show for TooLarge

fn quantity(text: String) -> Result<Int, NotANumber> {
  Int.parse(text).ok_or(NotANumber(text))
}

fn capped(text: String) -> Result<Int, NotANumber | TooLarge> {
  let n = quantity(text)?
  if n > 100 {
    return Err(TooLarge(100))
  }
  return Ok(n)
}

fn describe(text: String) -> String {
  match capped(text) {
    Ok(n) => f"{n} is fine",
    Err(e is NotANumber) => f"asked for '{e.text}'",
    Err(e is TooLarge) => f"more than {e.limit}",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), NotANumber | TooLarge | Cancelled> {
  for text in ["12", "250", "lots"] {
    io.console.print(describe(text))?
  }
  let n = capped("lots")?
  io.console.print(f"{n}")?
  return Ok(())
}
```

```text title="agl run"
12 is fine
more than 100
asked for 'lots'
error: 'lots' is not a number
  return trace:
    src/main.agl:16:3   ok_or
    src/main.agl:20:25  ?
    src/main.agl:39:25  ?
```

`describe` handles both failures, so its result is a plain `String`. `main`
passes the last failure up with `?`, and the program exits with status 1 after
printing the error and its return trace.

## Error values

An error type is an ordinary type: a record, a sum type or a `String`. There
is no error interface and no base error type. A type is an error only because
it stands in the `E` of a `Result<T, E>`.

| Form | Meaning |
| --- | --- |
| `Result<Int, NotANumber>` | Succeeds with an `Int` or fails with a `NotANumber` |
| `Result<Int, NotANumber \| TooLarge>` | Fails with one of two types. The union is closed: nothing else can come back |
| `Ok(n)`, `Err(TooLarge(100))` | The two constructors |
| `Option<Int>` | Absence that needs no reason: `Some(n)` or `None` |
| `option.ok_or(error)` | Turns an `Option` into a `Result` |
| `option.or(fallback)` | The value inside, or the fallback |
| `Cancelled` | The prelude error that every blocking library operation lists |

Text in an error is for people, and code does not branch on it. A value a
caller may need goes in a field with a type, as `limit` does above.

## Passing an error up with `?`

`expr?` on a `Result<T, E>` gives the `T`, or returns the `Err` from the
enclosing function. The function's error set must include every member of `E`.
It may include more: in `capped`, `quantity(text)?` passes a `NotANumber` up
into `NotANumber | TooLarge` with no conversion. Error sets widen this way and
never convert. A function that wants a different type on the way up says so
with `map_err`, as in `count(sku).map_err(fn(e) { Upstream(e) })?`.

On an `Option<T>`, `?` gives the `T` or returns `None`. The two do not mix: a
function that returns a `Result` turns an `Option` into one with `ok_or` first.
Inside a closure, `?` returns from the closure.

A caller handles one member of a set with an `is` pattern, as `describe` does.
[Match and patterns](match.md) covers the pattern forms.

## Dropping an error

An error that stops here has to be named. A `_` may stand for an error only
where the error is replaced or is still there: every way out of its arm gives
another `Err` or is a trap, or the `Result` is read again. Otherwise the arm
writes which errors may be dropped, as `Err(fs.NotFound(_))`, and the rest go
up.

```rust title="AGL"
module app

import std.fs

pub type BadConfig = { path: String }

pub fn BadConfig.show(self) -> String { f"{self.path} cannot be read" }

impl Show for BadConfig

// A missing file means the default: any other failure goes up.
fn motto(files: FsRead) -> Result<String, fs.Error | Cancelled> {
  match files.read_string("motto.txt") {
    Ok(text) => Ok(text.trim()),
    Err(fs.NotFound(_)) => Ok("slow and steady"),
    Err(e) => Err(e),
  }
}

// One error replaces another: the `_` may stand for any of them.
fn config(files: FsRead) -> Result<String, BadConfig> {
  match files.read_string("app.conf") {
    Ok(text) => Ok(text),
    Err(_) => Err(BadConfig("app.conf")),
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), fs.Error | BadConfig | Cancelled> {
  io.console.print(motto(io.fs.read_only())?)?
  io.console.print(config(io.fs.read_only())?)?
  return Ok(())
}
```

<!-- agl: exit 1 -->
```text title="agl run"
slow and steady
error: app.conf cannot be read
  return trace:
    src/main.agl:22:9   read_string
    src/main.agl:24:15  Err(…)
    src/main.agl:30:45  ?
```

`motto` names the one failure it forgives. `config` gives an error of its own
for any other, so its `_` is accepted. The cost is a longer `match`, and a `match` that
names every error is rejected again when the callee gains one.

| Form | Accepted |
| --- | --- |
| `Err(fs.NotFound(_)) => fallback` | Yes: the error is named |
| `Err(e) => f"failed: {e}"` | Yes: the error is used |
| `Err(_) => Err(BadConfig(path))` | Yes: the function still fails |
| `Err(_) => fallback` | No: [`match-error-ignored`](../toolchain/diagnostics/match.md#match-error-ignored). The same holds for a wider `_`, for a `..` that skips a `Result` another arm opens, and for `guard let Ok(v) = r else _` |
| `Err(_) => (state, Err(BadConfig(path)))` | Yes: the new error is in the value |
| `_ => return r`, in a `match r` | Yes: `r` still holds the error |
| `(Err(e), _) => Err(e)` | Yes: one error of the pattern is named |
| `Err(_) => fallback` in a function over any `E` | No: return the error, or pass it on |
| `Err(e) => fallback`, or `let _ = e` | No: `name-binding-unused`, `call-discard-forbidden` |
| `r.ok()` | In a test file only: [`call-result-ok-forbidden`](../toolchain/diagnostics/call.md#call-result-ok-forbidden) |
| `r.or(fallback)` | No: only an `Option` has `or` |
| `let _ = r.is_ok()` | No: `call-discard-forbidden`. `if r.is_ok() { … }` uses the answer and is accepted |

A test file may drop any error but a whole `Result`. An error with no name to
write, such as a `String`, is dropped with `_`.

## Leaving early with `guard let`

`guard let` binds the inside of a `Some` or an `Ok`, or leaves. The names it
binds are in scope for the rest of the block, so the main path of a function
stays unindented. With `Ok`, the `else` names the error.

The program below also shows wrapping. `QuoteError` holds the lower
`StockError` in a field, named `cause` by convention. A caller reaches it with
a nested pattern when it knows the path, or with `find_cause` when it does not.

```rust title="AGL"
module app

pub type StockError =
  | Unknown(sku: String)
  | RateLimited(wait_ms: Int)

pub type QuoteError =
  | Empty
  | Upstream(cause: StockError)

fn count(sku: String) -> Result<Int, StockError> {
  if sku == "busy" {
    return Err(RateLimited(250))
  }
  guard let Some(n) = Int.parse(sku) else {
    return Err(Unknown(sku))
  }
  return Ok(n)
}

fn quote(sku: String) -> Result<Int, QuoteError> {
  if sku.is_empty() {
    return Err(Empty)
  }
  guard let Ok(n) = count(sku) else problem {
    return Err(Upstream(problem))
  }
  return Ok(n * 3)
}

fn explain(outcome: Result<Int, QuoteError>) -> String {
  match outcome {
    Ok(n) => f"{n}",
    Err(Upstream(RateLimited(wait_ms))) => f"retry in {wait_ms} ms",
    Err(Upstream(Unknown(sku))) => f"no such sku: {sku}",
    Err(Empty) => "nothing asked",
  }
}

fn retry_delay(outcome: Result<Int, QuoteError>) -> Option<Int> {
  match outcome {
    Ok(_) => None,
    Err(failure) => match failure.find_cause<StockError>() {
      Some(RateLimited(wait_ms)) => Some(wait_ms),
      Some(_) => None,
      None => None,
    },
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for sku in ["7", "busy", "pear", ""] {
    let delay = retry_delay(quote(sku)).or(0)
    io.console.print(f"{explain(quote(sku))}; delay {delay}")?
  }
  return Ok(())
}
```

```text title="agl run"
21; delay 0
retry in 250 ms; delay 250
no such sku: pear; delay 0
nothing asked; delay 0
```

The rules of `guard let`:

- The pattern is `Some(p)` or `Ok(p)`, where `p` cannot fail to match. A value
  with more cases uses `match`.
- The `else` block leaves: it ends in `return`, `break`, `continue`, a trap,
  or a `for { }` that no `break` leaves.
- With `Ok(p)`, the `else` names the error, as in `else problem { … }`.
  `else _ { … }` is for a block that leaves with another error.
- With `Some(p)`, the `else` takes no name.

The rules of `find_cause`:

- `e.find_cause<T>()` returns `Option<T>`: the first value of type `T` inside
  `e`. It looks at `e` itself, then at the fields of the variant or record it
  holds, in declaration order and depth first. It passes through `Option`
  fields and does not enter collections.
- The search is resolved from the declared types. When no `T` can occur inside
  the type of `e`, the call is `call-cause-type-unreachable`: a layer that
  stops carrying a cause breaks its callers at compile time, not at run time.

When every member of a union implements an interface, a method of that
interface is called on the union value directly, with no `match`. A member
that lacks the interface makes the call `call-union-method-missing`.
[Interfaces and generics](interfaces.md) covers interfaces.

## Return traces

Every `Err` carries a return trace: the source position where the error began
and each position it was passed up through. No code is written to get one. The
first program on this page prints one, origin first.

| Position | Recorded by |
| --- | --- |
| Where the error began | An `Err(…)` expression, `ok_or`, or a library operation that fails |
| Each step up | A `?` that returns the error |
| A rewrap | An `Err(…)` inside an arm that matched an `Err`, the `else` of a `guard let Ok(…)`, or `map_err` |

A program cannot read a trace. It takes no part in `==` or `Show`, and no
expression returns it: it is for reports only. `agl` prints it when `main`
returns an `Err`, after the error's `Show` text. A trace holds its first 16
positions and a count of the ones dropped.

## Traps

A trap is a bug found at run time. This list of kinds is complete.

| Kind | Raised when |
| --- | --- |
| `Assertion` | An `assert` condition is false |
| `Contract` | A `requires` or `ensures` clause of a function, or the `ensures` of a record type, is false at run time |
| `Todo` | A `todo` is reached |
| `OutOfMemory` | An allocation fails or a configured heap limit is passed |
| `StackOverflow` | Call depth passes the configured limit |
| `Overflow` | An integer operation gives a result outside the range of its type |

Nothing else traps. A divisor that might be zero does not compile, a lookup
returns an `Option`, and there is no null and no cast.

```rust title="AGL"
module app

pub fn share(total: Int; people: Int) -> Int {
  assert people > 0, "nobody to share with"
  return total / people.max(1)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{share(10, people: 0)}")?
  return Ok(())
}
```

```text title="agl run"
src/main.agl:4:3: trap Assertion: nobody to share with
  src/main.agl:4:3
  src/main.agl:9:23
  src/main.agl:8:1
```

The report gives the kind, the message and the call stack, innermost first.
The program exits with status 101.

Code cannot catch its own trap: there is no `try`, `catch` or `recover`. A
trap ends its task and stops at the first isolation boundary. `main` is one.
`io.isolate` is another: it runs a closure as its own task and returns
`Result<T, Trap>`.

```rust title="AGL"
module app

fn half(n: Int) -> Int {
  assert n % 2 == 0, "n is even"
  return n / 2
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let outcome = io.isolate(fn(inner) { half(7) })
  match outcome {
    Ok(n) => io.console.print(f"{n}")?,
    Err(trap) => io.console.print(f"trapped: {trap.message}")?,
  }
  return Ok(())
}
```

```text title="agl run"
trapped: n is even
```

`trap.raise()` continues a caught trap once the caller has cleaned up. Its type
is `Never`. The trap goes on to the next boundary with its own kind, message,
location and trace, so the report names where it began and not the `raise`:

```rust title="AGL"
module app

fn half(n: Int) -> Int {
  assert n % 2 == 0, "n is even"
  return n / 2
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  match io.isolate(fn(inner) { half(7) }) {
    Ok(n) => io.console.print(f"{n}")?,
    Err(trap) => {
      io.console.print("closing the report")?
      trap.raise()
    },
  }
  return Ok(())
}
```

```text title="agl run"
closing the report
src/main.agl:4:3: trap Assertion: n is even
  src/main.agl:4:3
  src/main.agl:9:32
  src/main.agl:9:9
  src/main.agl:8:1
```

The choice between the two is who is at fault. Input that does not parse, a
file that is missing and a peer that hangs up are errors: the caller can do
something. An index the code computed wrongly and a state the code said was
impossible are traps: no caller can repair them. [Concurrency](concurrency.md)
covers what a trap does to a task group.

### `todo`

`todo` is an expression that stands for code not written yet. Its type is
`Never`, so it is accepted wherever a value is expected: as a `match` arm or as
the last statement of a body. Reaching one is a `Todo` trap.

```rust title="AGL"
module app

fn fee(plan: String) -> Int {
  match plan {
    "free" => 0,
    "team" => 1200,
    _ => todo,
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for plan in ["team", "solo"] {
    io.console.print(f"{plan}: {fee(plan)}")?
  }
  return Ok(())
}
```

<!-- agl: exit 101 -->
```text title="agl run"
team: 1200
src/main.agl:7:10: trap Todo: reached `todo`
  src/main.agl:7:10
  src/main.agl:13:33
  src/main.agl:11:1
```

`agl fix` writes `todo` in each arm it adds to a `match` that leaves a value
out, so the program checks again and the unwritten case is marked in the
source. `todo` is a word, not a call: Rust's `todo!()` is
[`syntax-token-unexpected`](../toolchain/diagnostics/syntax.md#syntax-token-unexpected).
`agl build --release` rejects every `todo` left in the package, its tests and
doc-comment examples included:
[`call-release-todo-forbidden`](../toolchain/diagnostics/call.md#call-release-todo-forbidden).
A plain `agl build` does not compile one that `main` can reach yet, and stops
with status 2.

## What the compiler rejects

### `?` on an error the function does not list

```rust title="AGL, rejected"
module app

pub type NotANumber = { text: String }

pub type TooLarge = { limit: Int }

fn quantity(text: String) -> Result<Int, NotANumber> {
  Int.parse(text).ok_or(NotANumber(text))
}

pub fn capped(text: String) -> Result<Int, TooLarge> {
  let n = quantity(text)?
  if n > 100 {
    return Err(TooLarge(100))
  }
  return Ok(n)
}
```

```text title="agl check"
src/main.agl:12:11-12:26: error[call-propagate-error-mismatch] `?` can return `NotANumber`, which this function's error set `TooLarge` does not include
  docs: agl explain call-propagate-error-mismatch
```

Widen the result to `Result<Int, NotANumber | TooLarge>`, or handle
`NotANumber` here with `match`.

### A `Result` that is dropped

```rust title="AGL, rejected"
module app

fn save(note: String) -> Result<Int, String> {
  if note.is_empty() {
    return Err("nothing to save")
  }
  return Ok(note.len())
}

pub fn autosave(note: String) {
  save(note)
}
```

```text title="agl check"
src/main.agl:11:3-11:13: error[call-value-unused] this `Result<Int, String>` is never used; handle it with `?` or `match`, or return it
  docs: agl explain call-value-unused
```

Handle the result with `match`, or give `autosave` a `Result` and write
`save(note)?`. Writing `let _ = save(note)` does not get past the rule: it is
`call-discard-forbidden`.

### An error dropped by `_`

```rust title="AGL, rejected"
module app

import std.fs

pub fn motto(files: FsRead) -> String {
  match files.read_string("motto.txt") {
    Ok(text) => text.trim(),
    Err(fs.Denied(path)) => f"{path} is out of reach",
    Err(_) => "slow and steady",
  }
}
```

```text title="agl check"
src/main.agl:9:9-9:10: error[match-error-ignored] this `_` drops a `Cancelled | fs.Error` without naming it: name what may be dropped, as in `Err(Cancelled)`, `Err(fs.NotFound(_))`, `Err(fs.Exists(_))`; or leave with another error
  docs: agl explain match-error-ignored
```

Write `Err(fs.NotFound(_)) => "slow and steady"`, and give `motto` a `Result`
so that the other errors go up with `Err(e) => Err(e)`.

### An error that is never returned

```rust title="AGL, rejected"
module app

pub type Oversized = { limit: Int }

pub fn area(width: Int; height: Int) -> Result<Int, Oversized> {
  Ok(width * height)
}
```

```text title="agl check"
src/main.agl:5:41-5:63: error[type-error-never-returned] this function never returns an error: make its result `Int`, not a `Result`
  docs: agl explain type-error-never-returned
```

Return the `Int` itself. A function that does fail in one way and lists two
takes the unused type out of its set.

### `?` on an `Option` in a function that returns a `Result`

```rust title="AGL, rejected"
module app

pub fn first_word(words: List<String>) -> Result<String, String> {
  let word = words.first()?
  return Ok(word)
}
```

```text title="agl check"
src/main.agl:4:14-4:28: error[call-propagate-result-mismatch] `?` on an `Option` needs a function that returns an `Option`; this one returns `Result<String, String>`
  docs: agl explain call-propagate-result-mismatch
```

Give the absence a reason: `words.first().ok_or("no words")?`.

### A `guard let` whose `else` falls through

```rust title="AGL, rejected"
module app

pub fn doubled(text: String, log: mut List<String>) -> Int {
  guard let Some(n) = Int.parse(text) else {
    log.push(f"not a number: {text}")
  }
  return n * 2
}
```

```text title="agl check"
src/main.agl:4:39-4:43: error[match-guard-not-diverging] this `else` block can fall through: it must leave with `return`, `break` or `continue`, or trap with `todo` or `assert false`
  docs: agl explain match-guard-not-diverging
```

End the block with `return 0`, or with whatever the function gives for text
that is not a number.

## Coming from another language

| | AGL | Go | Rust |
| --- | --- | --- | --- |
| Signature | `Result<Int, NotANumber \| TooLarge>` | `(int, error)` | `Result<i64, MyError>` |
| Pass it up | `quantity(text)?` | `if err != nil { return 0, err }` | `quantity(text)?`, with a `From` impl when the types differ |
| Handle one kind | `Err(e is TooLarge) =>` | `errors.As(err, &target)` | `Err(MyError::TooLarge(e)) =>` |
| Find a wrapped cause | `e.find_cause<StockError>()` | `errors.As` | `source()` and `downcast_ref` |
| Drop a result | `call-value-unused` | Compiles | A warning, `unused_must_use` |
| Ignore any error | `match-error-ignored` | `v, _ := load()` | `load().unwrap_or(v)` |
| A bug | A trap, stopped at `io.isolate` | `panic`, stopped by `recover` | `panic!`, stopped by `catch_unwind` |

[Errors compared](compare/errors.md) puts one program in all three languages
and states what each gains and gives up. `try`, `catch` and `throw` are
`foreign-try-catch`, `.unwrap()` and `.expect("…")` are `foreign-unwrap-call`,
and `null` and `nil` are `foreign-null-value`.

## Look it up

- `agl explain` prints each rule with an example and its fix:
  [`call-propagate-error-mismatch`](../toolchain/diagnostics/call.md#call-propagate-error-mismatch), [`call-propagate-result-mismatch`](../toolchain/diagnostics/call.md#call-propagate-result-mismatch),
  [`call-propagate-operand-invalid`](../toolchain/diagnostics/call.md#call-propagate-operand-invalid), [`call-propagate-context-invalid`](../toolchain/diagnostics/call.md#call-propagate-context-invalid),
  [`call-value-unused`](../toolchain/diagnostics/call.md#call-value-unused), [`call-discard-forbidden`](../toolchain/diagnostics/call.md#call-discard-forbidden), [`call-cause-type-unreachable`](../toolchain/diagnostics/call.md#call-cause-type-unreachable),
  [`call-union-method-missing`](../toolchain/diagnostics/call.md#call-union-method-missing), [`call-union-signature-mismatch`](../toolchain/diagnostics/call.md#call-union-signature-mismatch),
  [`call-result-ok-forbidden`](../toolchain/diagnostics/call.md#call-result-ok-forbidden), [`match-error-ignored`](../toolchain/diagnostics/match.md#match-error-ignored),
  [`type-error-never-returned`](../toolchain/diagnostics/type.md#type-error-never-returned),
  [`match-guard-pattern-invalid`](../toolchain/diagnostics/match.md#match-guard-pattern-invalid), [`match-guard-pattern-refutable`](../toolchain/diagnostics/match.md#match-guard-pattern-refutable),
  [`match-guard-not-diverging`](../toolchain/diagnostics/match.md#match-guard-not-diverging), [`type-union-misplaced`](../toolchain/diagnostics/type.md#type-union-misplaced),
  [`type-union-member-invalid`](../toolchain/diagnostics/type.md#type-union-member-invalid), [`type-union-member-duplicate`](../toolchain/diagnostics/type.md#type-union-member-duplicate) and
  [`type-union-member-ambiguous`](../toolchain/diagnostics/type.md#type-union-member-ambiguous).
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 9, defines error values, `find_cause`, return traces and traps.
  Section 7 defines `?` and `guard let`.
- [Contracts and refinements](contracts.md) covers `requires`, `ensures` and `assert`.
  [Numbers](numbers.md) covers overflow and the checked and wrapping forms that
  avoid it.
- Tour lesson: [Option and Result](../tour/06-option-result.md).
