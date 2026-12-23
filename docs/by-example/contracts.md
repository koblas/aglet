# Contracts

A `requires` clause states what a function needs from its caller. An
`ensures` clause states what it gives back. Both are `Bool` expressions
written between the signature and the body, and a false one is a trap.

```rust title="AGL"
module app

// `requires` states what the caller must make true. `ensures` states
// what the function gives back; `result` is the value returned and
// `old(balance)` is the argument as it was on entry.
fn withdraw(balance: Int; amount: Int) -> Int
  requires amount > 0
  requires amount <= balance
  ensures result == old(balance) - amount
  ensures result >= 0
{
  balance - amount
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // The checker proves both `requires` clauses for these literals, so
  // nothing is checked when this call runs.
  io.console.print(f"{withdraw(100, amount: 30)}")?

  // The checker cannot know this amount. The clauses are checked as the
  // program runs, and a false one is a trap.
  let amount = Int.parse("130").or(0)
  io.console.print(f"{withdraw(100, amount: amount)}")?
  return Ok(())
}
```

<!-- agl: exit 101 -->
```text title="agl run"
70
src/main.agl:23:23: trap Contract: `requires amount <= balance` is false; balance = 100, amount = 130
  src/main.agl:23:23
  src/main.agl:23:23
  src/main.agl:15:1
```

A call that the checker can see is wrong does not get as far as running:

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

## Notes

- At each call a `requires` clause is one of three things: certainly
  false, which is `contract-requires-violated`; certainly true, which
  costs nothing at run time; or unknown, which is checked when the call
  runs.
- An `ensures` clause of a function is never proved. `agl test` checks it: for each
  pure function that has one, it calls the function with 100 generated
  argument sets that satisfy `requires`.
- A clause is pure. It reads plain values, and it cannot use `io`
  (`contract-clause-not-pure`).
- A `Contract` trap names the clause and the argument values. The exit
  status is 101, as for any trap.
- In Go a precondition is an `if` at the top of the body that returns an
  error or panics, and a postcondition is a comment or a test. The
  condition is part of the body, so a caller reads the body or the
  documentation to learn it; in AGL it is part of the signature.

More: [Contracts and refinements](../language/contracts.md).

Next: [Testing](testing.md)
