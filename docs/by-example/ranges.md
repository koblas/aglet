# Ranges

A range runs between two integer bounds and says whether it includes its
end: `a..<b` stops before `b`, and `a..=b` includes it. A range appears in a
`for` header, a pattern and a refinement.

```rust title="AGL"
module app

// A range in a refinement: a `Month` is an `Int` from 1 to 12.
type Month = Int in 1..=12

// A range in a pattern. The arms cover every `Month`, so there is no `_`.
fn season(month: Month) -> String {
  match month {
    1..<3 => "winter",
    3..<6 => "spring",
    6..<9 => "summer",
    9..<12 => "autumn",
    12 => "winter",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // `..<` stops before its end: 0, 1, 2.
  for index in 0..<3 {
    io.console.print(f"below {index}")?
  }

  // `..=` includes its end: 1, 2, 3.
  for day in 1..=3 {
    io.console.print(f"through {day}")?
  }

  // The body does not run when the start is at or past the end.
  for index in 5..<5 {
    io.console.print(f"never {index}")?
  }

  // The checker knows the loop stays inside 11 to 12, so `month` is a
  // `Month` with no conversion.
  for month in 11..=12 {
    io.console.print(f"month {month} is in {season(month)}")?
  }
  return Ok(())
}
```

```text title="agl run"
below 0
below 1
below 2
through 1
through 2
through 3
month 11 is in autumn
month 12 is in winter
```

A bare `..` between two bounds is rejected: `0..3` leaves 3 out in Rust and
includes it in Kotlin, so AGL has no such form.

```rust title="AGL, rejected"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for index in 0..3 {
    io.console.print(f"{index}")?
  }
  return Ok(())
}
```

```text title="agl check"
src/main.agl:4:17-4:19: error[syntax-range-end-ambiguous] a range between two bounds says whether it includes its end: write `..<` to stop before the end, or `..=` to include it
  fix (safe): write `..<`
    4:17-4:19 -> "..<"
  docs: agl explain syntax-range-end-ambiguous
```

`agl fix` writes `..<`. Where the end belongs in the range, `..=` is written
by hand.

## Notes

- A range is not a value. `let steps = 0..<3` is
  `syntax-range-value-forbidden`. A count that is passed around is a
  `Seq`, as [Sequences](sequences.md) shows.
- Change the last arm of `season` to a range that leaves 12 out and the
  `match` is `match-arms-not-exhaustive`: the off-by-one is found before
  the program runs.
- A range does not count down. `for index in 3..=1` is accepted and its
  body never runs.
- In Go `for i := range 3` counts 0, 1, 2 and `for i := 1; i <= 3; i++`
  includes the end. Go's `range` also walks slices, maps and strings; in
  AGL that is `for item in items`, with no range involved.

More: [Ranges](../language/ranges.md).

Next: [Functions](functions.md)
