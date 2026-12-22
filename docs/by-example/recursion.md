# Recursion

A function may call itself. A type may also refer to itself, and a
recursive function is the usual way to read such a type.

```rust title="AGL"
module app

// A function may call itself. Each call works on a smaller number, and
// the `if` stops the calls at 0.
fn factorial(n: Natural) -> Int {
  if n == 0 {
    1
  } else {
    n * factorial(n - 1)
  }
}

// Two recursive calls in one body.
fn fibonacci(n: Natural) -> Int {
  if n < 2 {
    return n
  }
  return fibonacci(n - 1) + fibonacci(n - 2)
}

// A type may refer to itself, and a function over it follows its shape:
// one `match` arm for each variant, one call for each smaller tree.
type Tree =
  | Leaf
  | Node(left: Tree, value: Int, right: Tree)

fn total(tree: Tree) -> Int {
  match tree {
    Leaf => 0,
    Node(left, value, right) => total(left) + value + total(right),
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"factorial(7) = {factorial(7)}")?
  io.console.print(f"fibonacci(7) = {fibonacci(7)}")?

  let small = Node(left: Leaf, value: 1, right: Leaf)
  let tree = Node(left: small, value: 2, right: small)
  io.console.print(f"total = {total(tree)}")?
  return Ok(())
}
```

```text title="agl run"
factorial(7) = 5040
fibonacci(7) = 13
total = 4
```

## Notes

- `n` is a `Natural`, a number that is 0 or more. After the test
  `n == 0` fails, the checker knows `n - 1` is still a `Natural`, so the
  recursive call is accepted with no conversion.
- Recursion has a depth limit. Under `agl run`, a chain of more than
  50000 calls stops the program with the trap `StackOverflow` and exit
  status 101. A long count is written as a `for` loop.
- A closure cannot call itself, because its name is not in scope inside
  its own body. Recursion uses a function declared with `fn`.
- In Go, `func fact(n int) int` is written the same way, and a recursive
  closure is declared with `var fib func(int) int` before it is assigned.
  A Go recursive data type needs a pointer, as in `left *Tree`; an AGL
  sum type names itself directly.

More: [Errors and traps](../language/errors.md) lists the `StackOverflow`
trap.

Next: [Mut parameters](mut-parameters.md)
