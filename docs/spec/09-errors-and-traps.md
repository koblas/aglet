# 9. Errors and traps

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

A failure the caller should handle is a value. A bug is a trap. There are no exceptions.

**Intent.** An error is an ordinary value of an ordinary type. There is no error interface and no base error type; a type is an error only because it stands in the `E` of `Result<T, E>`. The design gives each kind of information one home, so that a caller far up the stack can still retrieve it.

| Information | Where it lives | How a caller gets it |
| --- | --- | --- |
| What failed, with its values | Typed fields on the error | `match`, or `find_cause` |
| What lower failure caused it | A field that holds the lower error, named `cause` by convention | A nested pattern, or `find_cause` |
| Whether it shares a property with other errors, such as being retryable | An interface the error types implement | A method call on the value or the union |
| Where it began and how it travelled | The return trace | Reports only |
| Words for a person | `Show` | Logs and reports |

Text in an error is for people. Code must not branch on it. A value that a caller may need goes in a field with a type.

The set stays closed. Every lookup below is resolved from the declared types at compile time, so a lookup that can never succeed is an error, not a silent miss.

**Error values.**

- An error type is an ordinary type, usually a sum declared by the module that fails.
- A function that can fail returns `Result<T, E>`. `E` is one type or a union, and it is the function's complete error set.
- `?` propagates and widens (section 7). There are no implicit conversions between error types; use `result.map_err(fn(e) { ... })`.
- `Cancelled` is the prelude type `type Cancelled = | Cancelled`. Every library operation that can block lists it. A module may wrap it in its own error type to keep signatures short.
- `Option` is for absence that needs no reason. `opt.ok_or(error)` turns it into a `Result`.
- There is no `unwrap`. Reach inside with `match`, `?` or `map_err`.

To handle one member of an error set and pass the rest on, match on it:

```text
fn count_or_zero(io: Io, deps: Deps, sku: Sku) -> Result<Int, Cancelled> {
  match inventory.count(io, deps.inventory, sku) {
    Ok(n) => Ok(n),
    Err(e is inventory.Error) => {
      io.log.warn(f"count failed: {e}")
      Ok(0)
    },
    Err(e is Cancelled) => Err(e),
  }
}
```

**Dropping an error.** An error may be ignored, and the code then says which one. Three rules see to it. They hold outside test files and documentation examples.

1. `Result` has no `or`, and `Result.ok` may be called only in a test file (call-result-ok-forbidden). `Option` has `or`.
2. A `_` may not drop an error that has a name (match-error-ignored). The rule looks at the `_` of `Err(_)`, at a wider `_` or a `..` that covers the `Err` of a `Result` the `match` opens or matches, and at `else _` in a `guard let`. It applies when a case of a sum, or a record this module can write as a pattern, is still uncovered there, or when the error type is a type parameter. Every way out of the arm must then give an error: an `Err(...)`, a value written with one, a `?`, or a trap. An arm also passes when the matched name is read again, as in `_ => return r`. To ignore an error on purpose, name its case: `Err(fs.NotFound(_)) => None`.
3. A function may not declare an error that it never returns (type-error-never-returned). The body returns the types of its `Err(...)` values, of the errors its `?` passes up, and of the `Result` values it hands on. The rule is silent for a method that an interface asks for, for `main`, for a type parameter, and for a body with `todo`. A sum counts as one error type.

```text
fn banned(files: FsRead, user: String) -> Result<Bool, fs.Error | Cancelled> {
  match files.read_string(f"banned/{user}") {
    Ok(_) => Ok(true),
    Err(fs.NotFound(_)) => Ok(false),      // the one harmless error
    Err(e) => Err(e),
  }
}
```

`let _ =` of an error that a pattern bound, or of `is_ok()` or `is_err()`, is call-discard-forbidden.

**Wrapping and finding a cause.** A module wraps a lower error by holding it in a field of its own error type. A caller reaches it with a nested pattern when it knows the path, or with `find_cause` when it does not.

```text
pub type Error =
  | UnknownSku(sku: Sku)
  | Upstream(cause: inventory.Error)

fn retry_delay(outcome: Result<quotes.Quote, quotes.Error | Cancelled>) -> Option<time.Duration> {
  match outcome {
    Ok(_) => None,
    Err(failure) => match failure.find_cause<inventory.Error>() {
      Some(inventory.RateLimited(wait)) => Some(wait),
      Some(_) => None,
      None => None,
    },
  }
}
```

- `e.find_cause<T>()` returns `Option<T>`: the first value of type `T` inside `e`.
- The search looks at `e` itself, then at the fields of the variant or record it holds, in declaration order and depth first. On a union it searches the member held. It passes through `Option` fields and does not enter collections.
- `T` is a plain data type. `find_cause` is built in and available on every plain data value.
- The checker walks the declared type of `e`. If no value of type `T` can occur inside it, the call is error call-cause-type-unreachable. A layer that stops carrying a cause therefore breaks the callers that looked for it, at compile time.
- The call compiles to a fixed traversal. There is no type test at run time.

**Interface methods on a union.** When every member of a union implements an interface, a method of that interface may be called on the union value, and the union satisfies a bound on that interface. The call is a `match` the compiler writes, not dynamic dispatch. If a member lacks the interface, the call is error call-union-method-missing and names the member. A method runs on a union only when its signature is the same for every member. Two kinds of method fail this. One mentions `Self` beyond the receiver. The other belongs to a generic interface that the members implement with different type arguments, and its signature uses those arguments: with `impl Into<Int> for Coin` and `impl Into<String> for Tag`, `into()` on a `Coin | Tag` returns `Int` for one member and `String` for the other. Calling either kind is error call-union-signature-mismatch, naming the first member whose signature differs. A method whose signature does not depend on the arguments may still be called. A union does not satisfy a bound on an interface with a `Self` method (type-bound-not-satisfied).

```text
pub interface Retryable {
  fn retry_after(self) -> Option<time.Duration>
}

fn delay(outcome: Result<Quote, inventory.Error | pricing.Error>) -> Option<time.Duration> {
  match outcome {
    Ok(_) => None,
    Err(failure) => failure.retry_after(),
  }
}
```

Together these cover what a wrapped error chain and an interface check do in other languages, with the set of possible errors still declared.

**Return traces.** Every `Err` carries a return trace: a list of source positions that shows where the error began and each point it was passed up through. No code is written to get one.

- An `Err(...)` expression starts a trace with its own position. So does `ok_or`, and so does any operation the runtime implements, at the position of the call.
- An `expr?` that returns an `Err` from the enclosing function appends the position of the `?`.
- An `Err(...)` expression inside a match arm whose pattern is `Err(...)` continues the trace of the matched value, then appends its own position. So does one in the `else` block of a `guard let Ok(…)`, which stands for that arm (section 7). `map_err` does the same at its call.
- The trace travels with the value: through bindings, results, messages and `join`.
- A program cannot observe a trace. It takes no part in `==`, `Show`, the `Data` codecs or generated values, and no expression reads it.
- A trace holds its first 16 positions and a count of the ones dropped. Recording never allocates, so it is legal in a `function marked @noalloc` and adds nothing to `allocs`, `bytes` or `copied` figures.
- Release builds keep traces.

The toolchain prints a trace in two places. When `main` returns `Err`, the program writes the error's `Show` text to standard error and then the trace, origin first. When a test fails because `?` returned an error, the report includes the trace; with `--json` it is a `return_trace` array of spans.

```text
error: inventory unavailable
  return trace:
    inventory/client:88:14    Err(Unavailable)
    inventory/client:41:52    ?
    quotes/quote:27:61        ?
    my_service:12:34          ?
```

The same program and seed give the same trace.

**Traps.** This list is complete.

| Kind | Raised when |
| --- | --- |
| `Assertion` | An `assert` condition is false |
| `Contract` | A `requires` or `ensures` clause is false at run time (section 12) |
| `Todo` | A `todo` is reached |
| `OutOfMemory` | An allocation fails, a configured heap limit is passed, or spawn cannot map a stack for a new task (raised in the spawning task) |
| `StackOverflow` | Call depth passes the configured limit. A compiled program traps at the same limit as agl run; running out of native stack before it ends the process (section 15) |
| Overflow | An integer operation gives a result outside the range of its type (section 4) |

Nothing else traps. A divisor that might be zero does not compile, lookups return `Option`, and there is no null and no cast. `Overflow` is the one trap that ordinary arithmetic can raise, and section 4 gives the checked and wrapping forms that avoid it.

A trap behaves as follows:

1. Code cannot catch its own trap. There is no `try`, `catch` or `recover`.
2. The trap ends its task. Resources the task holds are abandoned, newest first (section 10). A `Locked` cell it was updating is unlocked and keeps the value as the body left it (section 11).
3. The task's group is cancelled. When every task in the group has finished, the trap continues in the task that opened the group.
4. It stops at the first isolation boundary.

| Boundary | Effect |
| --- | --- |
| `io.isolate(fn(inner) { ... })` | Runs the body as its own task and returns `Result<T, Trap>` |
| A supervisor in `std.service` | Restarts the child according to its strategy |
| `http.serve`, `net.serve` | Fails that one request or connection and logs the trap |
| `main` | Writes the trap report to standard error and exits with status 101 |

```text
pub type Trap = { kind: TrapKind, message: String, location: String, trace: List<String> }   // trace: the call stack at the trap, innermost first, as path:line:col
pub type TrapKind = | Assertion | Contract | Todo | OutOfMemory | StackOverflow | Overflow

// Trap
fn raise(self) -> Never      // continues this trap, with its kind, message, location and trace unchanged
```

**Raising a trap again.** A boundary that catches a trap may do some work and then let the failure continue: `trap.raise()` traps with the same kind, message, location and trace, as if the boundary had not been there. It is a method and not a keyword, it needs no capability, and its type is `Never`. This is the whole of recovery in the language: `io.isolate` is the only place a trap stops, and `raise` is the only way a caught one goes on.

```text
match io.isolate(fn(inner) { apply(inner, accounts, order) }) {
  Ok(done) => done,
  Err(trap) => {
    io.log.error(f"order {order.id} failed: {trap.message}")
    trap.raise()
  },
}
```

Isolation is sound because tasks share no mutable memory. All a trapped task can leave behind is what it wrote to a `Locked` cell before it trapped and the messages it already sent.
