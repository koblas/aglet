# AGL by Example

AGL by Example is a set of short, complete programs, each with the output
`agl` prints for it. One page covers one idea. The comments in each program
carry most of the explanation, in the manner of
[Go by Example](https://gobyexample.com), which this section follows.

Many pages cover what a Go programmer already knows, and say where AGL
differs. Others cover what Go has no form for: sum types, refinement types,
contracts and capabilities.

Each program is the `src/main.agl` of a package.
[Hello, world](../tour/01-hello.md) in the tour sets one up. Every program
and every line of output here comes from running `agl`.

## Basics

- [Hello world](hello-world.md): `module`, `main` and `io`.
- [Values](values.md): strings, integers, floats and booleans.
- [Variables](variables.md): `let` binds once, `var` can be assigned.
- [Constants](constants.md): a `let` at module level.
- [For](for.md): the one loop word, with `while` beside it.
- [If and else](if-else.md): `if` as a statement and as a value.
- [Match](match.md): what Go writes as `switch`, checked for a missing case.
- [Lists](lists.md): what Go writes as a slice.
- [Maps](maps.md): keys to values, in no promised order.
- [Sets](sets.md): values without repeats.
- [Linked structures](linked-structures.md): trees and graphs of nodes that
  name each other by id, queues, priority queues, caches, and sorted maps and
  sets.
- [Ranges](ranges.md): `a..<b` and `a..=b`.

## Functions

- [Functions](functions.md): signatures and `return`.
- [Labelled parameters](labelled-parameters.md): arguments named at the call.
- [Multiple return values](multiple-return-values.md): tuples.
- [Closures](closures.md): `fn(x) { … }` and what it captures.
- [Recursion](recursion.md): a function that calls itself.
- [Mut parameters](mut-parameters.md): what Go does with a pointer.

## Types

- [Records](records.md): what Go writes as a struct.
- [Methods](methods.md): `fn Type.name` and `self`.
- [Interfaces](interfaces.md): a set of methods, declared with an `impl` line.
- [Sum types](sum-types.md): a closed set of variants that carry data.
- [Newtypes](newtypes.md): a distinct type over an existing one.
- [Generics](generics.md): type parameters and bounds.
- [Sequences](sequences.md): lazy values, what Go writes as an iterator.

## Failure

- [Option](option.md): absence as a value, in place of `nil`.
- [Errors](errors.md): `Result` and `?`.
- [Error unions](error-unions.md): a function that fails in several ways.
- [Guard let](guard-let.md): bind a value or leave.
- [Traps](traps.md): `assert` and `todo`, what Go writes as `panic`.
- [Resources and defer](resources-and-defer.md): values that must be
  finished.

## Correctness

- [Refinement types](refinement-types.md): an `Int` the checker keeps in
  range.
- [Contracts](contracts.md): `requires` and `ensures`.
- [Testing](testing.md): `_test.agl` files and `agl test`.
- [Property tests](property-tests.md): `t.forall` over generated values.

## Effects

- [Capabilities](capabilities.md): `Io` and its parts, and pure functions.
- [Tasks](tasks.md): what Go writes as a goroutine.
- [Channels](channels.md): messages between tasks.
- [Closing channels](closing-channels.md): `close`, and a loop over what is
  left.
- [Select](select.md): wait on several channels.
- [Timeouts](timeouts.md): `io.within` and a timer arm.
- [Worker pools](worker-pools.md): `task.each` with a limit.
- [Time](time.md): durations, instants and `sleep`.

## Text and data

- [Strings and scalars](strings-and-scalars.md): what Go calls runes.
- [String functions](string-functions.md): `split`, `trim`, `replace` and
  the rest.
- [String formatting](string-formatting.md): f-strings and `Show`.
- [Number parsing](number-parsing.md): `Int.parse` returns an `Option`.
- [Sorting](sorting.md): `sort` and `Ord`.
- [Sorting by key](sorting-by-key.md): `sort_by`.

## Programs

- [Command-line arguments](command-line-arguments.md): the `args` of `main`.
- [Line filters](line-filters.md): read standard input line by line.
- [Files](files.md): the `Fs` capability.
- [Logging](logging.md): `io.log`.
- [Exit status](exit-status.md): what `main` returns.
- [Modules](modules.md): `module`, `import` and `pub`.
