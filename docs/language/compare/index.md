# Compared with Go and Rust

Go and Rust are both good at what they were built for. Go was built for people
who want a small language they can read quickly. Rust was built for people who
want memory safety without a garbage collector and will pay for it in
annotations. AGL is built for a different situation: a model writes the code
and a person reviews it. That changes what matters most.

- **What a function can do is visible in its signature.** That covers which
  errors it returns, whether it touches the world, and whether it changes its
  arguments. A reviewer can judge a change from the signatures it touches,
  without reading every body.
- **Sets are closed and checked.** Error sets and sum types are closed, and
  `match` must cover them. When a variant is added, the compiler lists every
  place that has to change.
- **One way to write each thing.** Model output doesn't drift between three
  equivalent styles, and diffs stay small.
- **Concurrency has an owner.** Every task belongs to a group that waits for
  it. Every blocking call can be cancelled. Tests run on a simulated clock and
  scheduler, so they give the same result every time.

AGL gives things up for this, and each page says what. It has fewer shortcuts
than either language: no `unwrap`, no match guards, no or-patterns, and no closures
that change captured state. Its signatures are longer than Go's. Its compiler
is also young: aglet checks AGL and runs it in an interpreter, and the Rust
backend is not built yet ([Status](../../status.md)).

The AGL on these pages shows the language as the
[specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76) defines it,
and as aglet builds it today. Every AGL program here passes `agl check` as a
package: the block titled AGL is `src/main.agl`, and the block titled
`src/main_test.agl` is the test file beside it. Each test file shown passes
under `agl test`. The Errors program and the bounded pool have a `main` and
were run with `agl run`. The deadline example and the Data program are
functions with no `main`, and the deadline example has no test on its page. A
test also parses every AGL block.

## The comparisons

| Page | Go | Rust | AGL |
| --- | --- | --- | --- |
| [Errors](errors.md) | `error` values, `errors.As` | `Result`, one error enum per crate, `From` | `Result` with a closed union of error types |
| [Concurrency](concurrency.md) | goroutines, channels, `select` | scoped threads, channels | task groups, `task.each`, `io.within` |
| [Data and matching](data.md) | interfaces and type switches | `enum` and `match` | sum types and exhaustive `match` |

Each page puts the same program in all three languages, with the trade-offs
beside the code. Most examples come from
[Go by Example](https://gobyexample.com/) and
[Rust by Example](https://doc.rust-lang.org/rust-by-example/). Fifty full
ports, each linked to its original, are in
[`conformance/examples`](https://github.com/koblas/aglet/tree/main/conformance/examples).
