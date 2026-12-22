# Match

`match` compares one value against patterns and takes the first arm that
fits. The arms cover every value the type has, or the program does not
check.

```rust title="AGL"
module app

// A `match` is an expression. Each arm is a pattern, `=>` and a value.
// Literals are patterns, and `_` takes everything else.
fn day_name(day: Int) -> String {
  match day {
    1 => "Monday",
    2 => "Tuesday",
    _ => "a later day",
  }
}

// A range is a pattern. One arm takes one pattern: there is no
// `6, 7 =>`, so a range or a second arm does that work.
fn kind_of_day(day: Int) -> String {
  match day {
    1..=5 => "weekday",
    6..=7 => "weekend",
    _ => "not a day",
  }
}

// A `match` on a `Bool` needs both arms and no `_`.
fn half_of_day(hour: Int) -> String {
  match hour < 12 {
    true => "before noon",
    false => "after noon",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"day 2 is {day_name(2)}")?
  io.console.print(f"day 6 is a {kind_of_day(6)}")?
  io.console.print(f"15:00 is {half_of_day(15)}")?

  // Strings match by their text. `{}` is the arm that does nothing.
  for word in ["yes", "no", "maybe"] {
    match word {
      "yes" => io.console.print("go")?,
      "no" => io.console.print("stop")?,
      _ => {},
    }
  }
  return Ok(())
}
```

```text title="agl run"
day 2 is Tuesday
day 6 is a weekend
15:00 is after noon
go
stop
```

A `match` that leaves a value out is rejected, and the diagnostic names
what is missing.

```rust title="AGL, rejected"
module app

fn kind_of_day(day: Int) -> String {
  match day {
    1..=5 => "weekday",
    6..=7 => "weekend",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(kind_of_day(6))?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:4:3-7:4: error[match-arms-not-exhaustive] match does not cover `-9223372036854775808..=0` or `8..=9223372036854775807`
  fix (safe): add arm _ => todo
    7:1-7:1 -> "    _ => todo,\n"
  docs: agl explain match-arms-not-exhaustive
```

An arm `_ => "not a day"` covers the rest.

## Notes

- No arm falls through to the next, and there is no `break` to write.
- One arm has one pattern. `6 | 7 =>` is not AGL: write a range or two arms.
- An arm has no `if` guard. A condition goes inside the arm.
- `match` also takes apart sum types, tuples and records.
  [Sum types](sum-types.md) shows that use.
- In Go `switch` lists values as `case 6, 7:`, takes `default`, and runs no
  case when none fits and there is no `default`. A `switch` with no value
  is a chain of conditions. AGL writes that chain as `if` and `else if`,
  and `match`, `switch` and `case` are `foreign-switch-case`.

More: [Match and patterns](../language/match.md).

Next: [Lists](lists.md)
