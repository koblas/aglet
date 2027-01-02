---
hide:
  - toc
---

# Errors

All three languages treat a failure the caller should handle as a value, not
an exception. They differ in what a signature tells you. In Go, a signature
says only that something might fail. In Rust, it says what failed, but every
crate usually folds its failures into one wide enum. In AGL, it lists the
exact set of error types, as a closed union. `?` widens a narrower set into a
wider one with no conversion code, and the compiler rejects a dropped error.

The program below parses a number, rejects two bad values, and handles each
kind of failure differently. It is adapted from Go by Example's
[Custom Errors](https://gobyexample.com/custom-errors) and Rust by Example's
[Introducing `?`](https://doc.rust-lang.org/rust-by-example/error/result/enter_question_mark.html).

## Go

<div class="compare-row" markdown>

```go title="Go"
type ArgError struct {
    Arg     int
    Message string
}

func (e *ArgError) Error() string {
    return fmt.Sprintf("%d: %s", e.Arg, e.Message)
}

var ErrTooBig = errors.New("over 1000")

func f(arg int) (int, error) {
    if arg == 42 {
        return -1, &ArgError{arg, "can't work with it"}
    }
    if arg > 1000 {
        return -1, ErrTooBig
    }
    return arg + 3, nil
}

func load(text string) (int, error) {
    n, err := strconv.Atoi(text)
    if err != nil {
        return 0, err
    }
    return f(n)
}

func main() {
    n, err := load("42")
    var ae *ArgError
    switch {
    case errors.As(err, &ae):
        fmt.Println(ae.Arg, ae.Message)
    case errors.Is(err, ErrTooBig):
        fmt.Println(err)
    case err != nil:
        fmt.Println("not a number:", err)
    default:
        fmt.Println(n)
    }
}
```

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- Errors are ordinary values. Nothing is hidden.
- Little ceremony. A new error is a struct with an `Error` method.

<p class="compare-label">Costs</p>

- `error` is an interface, so the signature does not say *which* errors
  `load` returns. You learn that by reading `f` and `strconv`.
- `errors.As` and `errors.Is` are run-time searches. Nothing checks that
  `main` handles every kind, or that a kind it tests for can happen at all.
- A caller can ignore `err` or write `_`, and the program still compiles.
- Every return carries a placeholder value (`-1`, `0`) next to the error.

</div>
</div>

## Rust

<div class="compare-row" markdown>

```rust title="Rust"
use std::num::ParseIntError;

#[derive(Debug)]
enum LoadError {
    Parse(ParseIntError),
    Arg { arg: i32, message: String },
    TooBig { limit: i32 },
}

impl From<ParseIntError> for LoadError {
    fn from(e: ParseIntError) -> Self {
        LoadError::Parse(e)
    }
}

fn f(arg: i32) -> Result<i32, LoadError> {
    if arg == 42 {
        let message = "can't work with it".to_string();
        return Err(LoadError::Arg { arg, message });
    }
    if arg > 1000 {
        return Err(LoadError::TooBig { limit: 1000 });
    }
    Ok(arg + 3)
}

fn load(text: &str) -> Result<i32, LoadError> {
    let n: i32 = text.parse()?;
    f(n)
}

fn main() {
    match load("42") {
        Ok(n) => println!("{n}"),
        Err(LoadError::Arg { arg, message }) => {
            println!("{arg}: {message}")
        }
        Err(LoadError::TooBig { limit }) => {
            println!("over {limit}")
        }
        Err(LoadError::Parse(e)) => {
            println!("not a number: {e}")
        }
    }
}
```

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- The error type is in the signature, and `match` must cover every variant.
- `?` keeps the happy path straight.

<p class="compare-label">Costs</p>

- `f` cannot fail to parse, yet its signature says it can. A precise type
  for `f` would need a second enum and another `From` impl, so most code
  shares one wide enum, as here.
- Mixing errors from two libraries needs a wrapper variant and a `From` impl
  for each. `thiserror` writes them for you. The other common shortcut,
  `Box<dyn Error>` or `anyhow`, gives up the closed set.
- `unwrap()` and `expect()` compile anywhere and panic at run time.
- An unused `Result` is a warning by default (`unused_must_use`). Many
  projects deny it in CI, but the language does not.

</div>
</div>

## AGL

<div class="compare-row compare-row--agl" markdown>

<div markdown>

```rust title="AGL"
module app

type ParseError = { input: String }

type ArgError = { arg: Int, message: String }

type TooBig = { limit: Int }

fn f(arg: Int) -> Result<Int, ArgError | TooBig> {
  if arg == 42 {
    Err(ArgError(arg: arg, message: "can't work with it"))
  } else if arg > 1000 {
    Err(TooBig(1000))
  } else {
    Ok(arg + 3)
  }
}

fn load(text: String) -> Result<Int, ParseError | ArgError | TooBig> {
  let n = Int.parse(text).ok_or(ParseError(text))?
  return f(n)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let out = io.console
  return match load("42") {
    Ok(n) => out.print(f"{n}"),
    Err(e is ArgError) => out.print(f"{e.arg}: {e.message}"),
    Err(e is TooBig) => out.print(f"over {e.limit}"),
    Err(e is ParseError) => out.print(f"not a number: {e.input}"),
  }
}
```

```rust title="src/main_test.agl"
module app

fn test_loads(t: Test) {
  t.equal(load("7"), want: Ok(10))
  t.equal(load("x"), want: Err(ParseError("x")))
}
```

<!-- agl: run check -->
<!-- agl: run test -->

</div>

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- Each signature lists the exact error set. `f` says `ArgError | TooBig` and
  nothing more.
- The error types stay independent. A union joins them, so there is no
  wrapper enum and no `From` impl.
- `f(n)` returns the narrower set, and it widens into `load`'s set for free.
  A `Result` with a subset of the errors is a subtype.
- `e is ArgError` picks out one member with its own type, and `match` must
  cover them all (`match-arms-not-exhaustive`).
- Ignoring a `Result` is a compile error, whether as a bare statement (`call-value-unused`)
  or as `let _ =` (`call-discard-forbidden`). There is no `unwrap` (`foreign-unwrap-call`),
  so the only ways in are `match` and `?`. A `_` that turns an error into a success is
  `match-error-ignored`: the arm names what it drops.
- The test is in `src/main_test.agl`, a second file of the same module, so it calls the
  private `load` with no `pub`.

<p class="compare-label">Costs</p>

- Signatures get long. A module that fails in many ways wraps its errors in
  one type to keep them short.
- Unrelated errors don't convert implicitly. A `?` whose error is outside the
  function's set is `call-propagate-error-mismatch`, and changing one error
  into another needs an explicit `map_err`.
- An error value carries no stack trace.
- `main`'s error type must implement `Show`. `Cancelled` does. A record such
  as `ParseError` needs a hand-written `impl Show` before `main` can return it
  (`type-bound-not-satisfied`).
- A test cannot sit in the file it checks: `Test` is named only in a
  `_test.agl` file (`test-type-forbidden`).

</div>
</div>
