# Where to go next

The tour covered packages, values, functions, records, sum types, `Option`
and `Result`, loops, capabilities, tests, contracts, tasks and `select`,
each in one program. It left out methods, interfaces and `impl`,
generics, imports, `Map` and `Set`, closures, resources, and deadlines and
shared state between tasks. Each has a page below.

## Read more programs

[AGL by Example](../by-example/index.md) is a list of short, complete
programs with their output, one idea each. It covers the features the tour
left out.

## Read about one feature

Each page states the rule, shows the form with its output, and lists what
the compiler rejects.

- [Strings](../language/strings.md): the four string literals, and how an
  f-string embeds a value.
- [Numbers](../language/numbers.md): `Int` and `Float`, what happens when a
  result does not fit, and how to convert between them.
- [Types](../language/types.md): records, sum types, newtypes and
  refinements, and how `==` compares values.
- [Bindings](../language/bindings.md): `let` and `var`, and why a block
  binds each name once.
- [Functions](../language/functions.md): positional and labelled
  parameters, `mut` parameters and `return`.
- [Control flow](../language/control-flow.md): `if` and `match` as values,
  and the three loops with `break` and `continue`.
- [Ranges](../language/ranges.md): the full rule behind `..<` and `..=`.
- [Match and patterns](../language/match.md): what a pattern can say, and
  how the checker decides that the arms cover every value.
- [Closures and iteration](../language/closures.md): functions as values,
  what a closure captures, and `map`, `filter` and `fold`.
- [Interfaces and generics](../language/interfaces.md): `impl Interface for
  Type`, and type parameters bounded by an interface.
- [Errors and traps](../language/errors.md): which failures are `Result`
  values, which are traps, and what `?` does with each error type.
- [Capabilities](../language/capabilities.md): what `Io` holds, and how a
  signature limits what a function can do.
- [Values and resources](../language/resources.md): how values copy, and
  how a `resource type` owns something such as an open file.
- [Concurrency](../language/concurrency.md): why a call that waits is a
  plain call, then groups, deadlines and cancellation, channels, `select`,
  shared state and the seeded scheduler that tests run on.
- [Contracts and refinements](../language/contracts.md): what the checker
  proves about `requires`, `ensures` and refinement types, and what it
  leaves to run time.
- [Tests](../language/tests.md): what identifies a test, the checks on
  `Test`, and the simulated world tests run against.
- [Modules and packages](../language/modules.md): directories as modules,
  `pub` and `import`.
- [Keywords](../language/keywords.md): every reserved word, with what it
  does and an example.
- [Grammar](../language/grammar.md): the lexical rules and every
  production, with accepted and rejected lines.

## Read about the whole language

- [The language in brief](../language/index.md) is an orientation to the
  whole language, with pointers into the specification.
- [Deliberate omissions](../language/omissions.md) lists what AGL leaves out
  and what to write instead.
- [Compared with Go and Rust](../language/compare/index.md) shows the same
  programs in all three languages and says what AGL gives up.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76) is
  normative. Where this site and it disagree, the specification wins.

## Use the tools

- [Toolchain](../toolchain/index.md) lists every `agl` command, the exit
  statuses and the limits. Each command has a page, such as
  [`agl test`](../toolchain/test.md) and [`agl query`](../toolchain/query.md).
- [Diagnostics](../toolchain/diagnostics.md) explains how diagnostic names
  are built.
- `agl explain <name>` prints the rule, an example and the fix for one
  diagnostic, such as `agl explain call-return-missing`.
- `agl guide` prints the core of the language and lists further topics.
  `agl explain strings` prints the topic `strings`. The toolchain checks every
  example in them.
- `agl query members <type>` lists the fields and methods of a type, so you
  do not guess a method name from another language.

## Not built yet

`agl run` uses the real `Io`, and parts of it are not built yet: the file
system through `io.fs` stops the program with exit status 2. It works in
`agl test`, which runs against a simulated world.
