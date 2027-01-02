# `agl query`

`agl query` answers a question about the package in the current directory from
the checked code, not from its text: a comment, a string or a shadowed name
does not mislead it. It covers the package, the prelude, the standard library
and the public interface of each dependency. It writes nothing. Ten
questions are built.

A writer who knows what it has and what it wants, and not what AGL calls the
function, asks `agl query find` or `agl query members`. A method name guessed
from Go or Rust costs a round of `agl check` for each wrong guess; a query
costs one call.

## Synopsis

```text
agl query [--json] <QUESTION> [ARGUMENT]
```

| Question | Answers |
| --- | --- |
| [`agl query members <type>`](#agl-query-members) | Every member of a type: fields, methods, associated functions and the interfaces it implements |
| [`agl query find "<shape>"`](#agl-query-find) | The functions and methods whose signature fits a shape, or failing those the closest ones |
| [`agl query def <name>`](#agl-query-def) | Where a name is declared, with its signature and doc comment |
| [`agl query refs <name>`](#agl-query-refs) | Every use of a function, method or constant |
| [`agl query callers <fn>`](#agl-query-callers) | Every call of a function or method |
| [`agl query impls <name>`](#agl-query-impls) | The types that implement an interface, or the interfaces a type implements |
| [`agl query contracts [fn]`](#agl-query-contracts) | Each contract clause, and whether it is proved, tried on every input, sampled or unchecked |
| [`agl query copies`](#agl-query-copies) | Each write found to copy a whole collection when a loop reaches it |
| [`agl query overflow <fn>`](#agl-query-overflow) | Each integer operation of a function that keeps its overflow check |
| [`agl query interval <place>`](#agl-query-interval) | What the checker knows about an integer expression, and why |

## The package

Every example on this page asks about this package, named `app`.
`src/pricing/price.agl`:

<!-- agl: new -->
<!-- agl: file src/pricing/price.agl -->
```rust title="AGL" linenums="1"
module app.pricing

pub type Percent = Int in 0..=100

pub type Line = { price: Int, count: Int }

pub fn Line.show(self) -> String { f"{self.count} at {self.price}" }

impl Show for Line

/// The price of the whole line, in cents.
pub fn Line.total(self) -> Int {
  self.price * self.count
}

/// Takes `pct` percent off a price.
pub fn discounted(price: Int, pct: Percent) -> Int {
  price * (100 - pct) / 100
}
```

`src/main.agl`:

<!-- agl: file src/main.agl -->
```rust title="AGL" linenums="1"
module app

import app.pricing

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let line = pricing.Line(price: 250, count: 4)
  let due = pricing.discounted(line.total(), 10)
  return io.console.print(f"{line}: {due} due")
}
```

<!-- agl: run check -->
<!-- agl: save shop -->

## Naming an item

`members`, `def`, `refs`, `callers`, `impls` and `overflow` take a name. A
name is the item's own name (`discounted`, `total`), or enough of its
qualified name to tell it apart (`pricing.Line`, `Line.total`). A name that
fits two items of the kind the question takes is a usage error that lists
them, and a name of the wrong kind says what the question takes:

<!-- agl: exit 2 -->
```text title="agl query members discounted"
agl: `discounted` is a function; `members` takes a type
```

## `agl query members`

Lists a type's fields, its methods and associated functions, and one `impl`
line for each interface it implements, derived ones included. For a
refinement it goes on to list the members of each type down its chain.

<!-- agl: exit 0 -->
```text title="agl query members Line"
Line
  price: Int
  count: Int
  fn show(self) -> String
  fn total(self) -> Int
  impl Show
  impl Data
  impl Json
```

It works for the prelude and the standard library too:
`agl query members String` lists every method of `String`.

## `agl query find`

Lists the functions and methods whose signature fits a shape. A shape is a
list of parameter types, `->` and a result type, in one argument: quoted in a
shell when it has spaces, as in `agl query find "Line -> Int"`, or written
without them, as here.

<!-- agl: exit 0 -->
```text title="agl query find Line->Int"
Line
  fn total(self) -> Int
```

Each answer is printed under its owner: a type for a method, a module for a
function. The rules of the match:

1. The order of the parameters and their labels do not matter. A receiver
   counts as a parameter.
2. A single capital letter in the shape stands for any type, and a generic
   function matches the types that fit it.
3. A refinement matches its base type: `Int` finds a `Natural` or a `Percent`
   parameter.
4. A capability is a type like any other: `Fs, String -> ...` finds what may
   read a file. A result of `...` matches any result.
5. When nothing fits, the closest signatures are listed, each with a note on
   how it differs.

Rule 3, with a `Percent` found by `Int`, and the function found in its module:

<!-- agl: exit 0 -->
```text title="agl query find Int,Int->Int --in app.pricing"
app.pricing
  pub fn discounted(price: Int, pct: Percent) -> Int
```

Rule 5:

<!-- agl: exit 0 -->
```text title="agl query find Int,Percent->String --in app.pricing"
No exact match. Closest:
  app.pricing
    pub fn discounted(price: Int, pct: Percent) -> Int // returns Int, not String
```

`--in <MODULE>` narrows the search to one module: `prelude`, `std.<name>`, a
module path of the package such as `app.pricing`, or a dependency's handle.
A shape with nothing close prints `No match.` and exits with status 1:

<!-- agl: exit 1 -->
```text title="agl query find Percent->Line --in app.pricing"
No match.
```

A shape with no `->`, or an unknown module, is a usage error:

<!-- agl: exit 2 -->
```text title="agl query find Line"
agl: shape `Line` has no `->`; write `[types] -> result`
```

## `agl query def`

Prints where a name is declared as `path:line:col`, then its signature, then
its doc comment. It takes any item: a function, method, type, interface,
field or constant.

<!-- agl: exit 0 -->
```text title="agl query def discounted"
src/pricing/price.agl:17:8
pub fn discounted(price: Int, pct: Percent) -> Int
/// Takes `pct` percent off a price.
```

An item of the prelude or the standard library has no place in the package;
its module is printed instead.

## `agl query refs`

Lists every use of a function, method or constant, one place per line, sorted
by file and position. A use is found by what the name refers to, not by its
spelling.

<!-- agl: exit 0 -->
```text title="agl query refs discounted"
src/main.agl:7:21
```

## `agl query callers`

Lists every call of a function or method, each with the function that holds
the call. A use that is not a call, such as passing the function as a value,
is in `refs` and not in `callers`.

<!-- agl: exit 0 -->
```text title="agl query callers total"
src/main.agl:7:37 in main
```

A function that nothing calls prints nothing and exits with status 0.

## `agl query impls`

For a type, lists the interfaces it implements, each with the place of the
`impl`. For an interface, lists the types that implement it.

<!-- agl: exit 0 -->
```text title="agl query impls Line"
Show  src/pricing/price.agl:9:1
Data  src/pricing/price.agl:5:1
Json  src/pricing/price.agl:5:1
```

`Show` is the `impl` line, line 9. `Data` and `Json` are derived from the
record on line 5.

## `agl query contracts`

Lists each `requires` and `ensures` clause of the functions under `src/`, and how
it is backed. With a function, lists the clauses of that one. With this file added
to the package as `src/stock.agl`:

<!-- agl: file src/stock.agl -->
```rust title="AGL" linenums="1"
module app

pub type Shelf = Int in 0..=99

pub fn floor(count: Int) -> Int
  ensures result >= 0
{
  if count < 0 {
    0
  } else {
    count
  }
}

pub fn aisle(shelf: Shelf) -> Int
  ensures result * 10 <= shelf
{
  shelf / 10
}

pub fn taken(count: Int; by: Int) -> Int
  requires by >= 0
  ensures result + by == count
{
  count - by
}

pub fn logged(log: Log; count: Int) -> Int
  ensures result == count
{
  log.info("counted")
  return count
}

pub fn after_two(count: Int) -> Int {
  taken(count, by: 2)
}
```

<!-- agl: exit 0 -->
```text title="agl query contracts"
src/stock.agl:6:3 app.floor: ensures result >= 0: proved
src/stock.agl:16:3 app.aisle: ensures result * 10 <= shelf: every input
src/stock.agl:22:3 app.taken: requires by >= 0: 1 call proved, 0 checked
src/stock.agl:23:3 app.taken: ensures result + by == count: sampled
src/stock.agl:29:3 app.logged: ensures result == count: unchecked
```

| Status | Meaning |
| --- | --- |
| `proved` | The interval rules show the clause true wherever the function returns. It is not checked at run time |
| `every input` | The contract test calls the function with every argument set that `requires` accepts |
| `sampled` | The contract test tries generated argument sets, so a wrong result can go unseen |
| `unchecked` | There is no contract test: the function takes a capability, a function or a value that cannot be generated, or has type parameters. The clause is checked when a call reaches it in a test or a debug build |

A `requires` clause has no status. Its line counts the direct calls under `src/`
that prove it, and those that check it as the program runs.

The status follows from the code and the types. It does not say that the test
passes, which [`agl test`](test.md) answers. An edit to a body can change it, and
[`agl oracle-diff`](oracle-diff.md) lists a clause whose status went down.

<!-- agl: restore shop -->

## `agl query copies`

Lists each write to a collection that has a second owner every time a loop
reaches the write. A write changes a collection in place when it has one owner,
and copies all of it first when something else holds it too. In a loop that
turns a pass into as much work as the collection has items.

With this file added to the package as `src/history.agl`:

<!-- agl: file src/history.agl -->
```rust title="AGL" linenums="1"
module app

/// The prices seen so far, after each one.
pub fn seen_after_each(prices: List<Int>) -> List<List<Int>> {
  var seen: List<Int> = []
  var history: List<List<Int>> = []
  for price in prices {
    seen.push(price)
    history.push(seen)
  }
  return history
}
```

<!-- agl: exit 0 -->
```text title="agl query copies"
src/history.agl:8:5 push copies `seen` each time the loop at 7:3 reaches it
  also held by: `history`, bound at 6:7
```

The first pass copies nothing. From the second on, `history` holds the list
that `push` is about to change. How to read the list:

1. A line is not an error. This program keeps every version of `seen`, so it
   needs each copy. One that needs only the last version stores it after the
   loop.
2. "When the key is present" after an owner means that the write follows
   `m.get(k).or(d)`: a missing key gives `d`, which `m` does not hold.
3. A write that finds nothing to change copies nothing, and is listed all the
   same: `remove` of an absent key, or `insert` of an item that the set has.
4. A copy made once, such as that of a list shared before the loop starts, is
   not listed.
5. A `get`, a change and a put that `agl check` reports as
   [`format-element-copy-redundant`](diagnostics/format.md#format-element-copy-redundant)
   are not listed again.
6. The query covers the files under `src/`, without tests and the examples in
   doc comments. It follows neither calls nor the body of a function literal,
   so an empty list is not a proof that no loop copies.
7. It describes the program that `agl build` makes. `agl run` can hold a value
   for longer, and copy at more lines.

<!-- agl: restore shop -->

## `agl query overflow`

Lists each integer operation of a function that keeps its overflow check at
run time: the place and the operator. An operation whose result the checker
proves to fit keeps no check and is not listed.

<!-- agl: exit 0 -->
```text title="agl query overflow discounted"
src/pricing/price.agl:18:9 *
```

Of the three operations on line 18, only the multiplication is listed. `price`
is any `Int`, so `price * …` can overflow. `100 - pct` is from 0 to 100, and a
division by 100 cannot overflow. [Numbers](../language/numbers.md) describes
the checks.

## `agl query interval`

Prints what the checker knows about the integer expression at a place, and
why. The place is `path:line:col`, as a diagnostic prints it; the innermost
integer expression that covers the column is the one answered.

<!-- agl: exit 0 -->
```text title="agl query interval src/pricing/price.agl:18:16"
src/pricing/price.agl:18:12-18:21 `100 - pct`
  known:    0 to 100
  because:  `100 - pct` is computed from its operands
            `pct` is a parameter of type `Percent`
```

Column 16 is the `-`, so the answer is for `100 - pct`. Column 9, the `*`,
gives the whole product:

<!-- agl: exit 0 -->
```text title="agl query interval src/pricing/price.agl:18:9"
src/pricing/price.agl:18:3-18:22 `price * (100 - pct)`
  known:    any Int
  because:  `price * (100 - pct)` is computed from its operands
            `price` is a parameter of type `Int`
            `pct` is a parameter of type `Percent`
```

[Contracts and refinements](../language/contracts.md) describes how intervals
prove a refinement.

## A package that does not check

`members`, `find`, `def`, `refs`, `callers` and `impls` need the package's
files to parse and its declarations to resolve; they answer when a body has a
type error. `copies`, `overflow` and `interval` read the checked bodies, so
they print the package's diagnostics and exit with status 1. With the call on line 7 of
`src/main.agl` given a third argument:

<!-- agl: replace src/main.agl:7 `, 10)` with `, 10, 3)` -->
<!-- agl: exit 0 -->
```text title="agl query def total"
src/pricing/price.agl:12:13
fn total(self) -> Int
/// The price of the whole line, in cents.
```

<!-- agl: exit 1 -->
```text title="agl query overflow discounted"
src/main.agl:7:31-7:52: error[call-arguments-mismatch] this call does not match `discounted(Int, pricing.Percent)`
  docs: agl explain call-arguments-mismatch
```

## Arguments and flags

| Argument or flag | Of | Does |
| --- | --- | --- |
| `NAME` | `members`, `def`, `refs`, `callers`, `impls` | The item asked about |
| `FUNC` | `overflow` | The function: its qualified name, or the end of one after a `.` |
| `PLACE` | `interval` | `path:line:col`, with the path as diagnostics print it |
| `SHAPE` | `find` | `[types] -> result`, as one argument |
| `--in <MODULE>` | `find` | Searches one module only |
| `--json` | Every question | Prints one object per answer: [JSON output](json.md#query-answers) |

## Exit status

| Status | When |
| --- | --- |
| 0 | The question was answered, with any number of lines, none included |
| 1 | The package has diagnostics that stop the question, or `find` has no match and nothing close |
| 2 | The current directory is not a package; the name is unknown, ambiguous or of the wrong kind; the shape, place or module is not valid; the question is not one of the ten |

## With `--json`

Each answer is one object per line, in the same order as the text, and the
header lines of the text form are left out.

<!-- agl: restore shop -->
<!-- agl: exit 0 -->
```text title="agl --json query members Line"
{"col":19,"kind":"field","line":5,"module":"app.pricing","name":"price","owner":"Line","path":"src/pricing/price.agl","signature":"price: Int"}
{"col":31,"kind":"field","line":5,"module":"app.pricing","name":"count","owner":"Line","path":"src/pricing/price.agl","signature":"count: Int"}
{"col":13,"kind":"method","line":7,"module":"app.pricing","name":"show","owner":"Line","path":"src/pricing/price.agl","signature":"fn show(self) -> String"}
{"col":13,"kind":"method","line":12,"module":"app.pricing","name":"total","owner":"Line","path":"src/pricing/price.agl","signature":"fn total(self) -> Int"}
{"col":1,"kind":"impl","line":9,"module":"app.pricing","name":"Show","owner":"Line","path":"src/pricing/price.agl","signature":"impl Show"}
{"col":1,"kind":"impl","line":5,"module":"app.pricing","name":"Data","owner":"Line","path":"src/pricing/price.agl","signature":"impl Data"}
{"col":1,"kind":"impl","line":5,"module":"app.pricing","name":"Json","owner":"Line","path":"src/pricing/price.agl","signature":"impl Json"}
```

An item object has `kind`, `name`, `owner`, `module` and `signature`, and its
place as `path`, `line` and `col`, which are `null` for an item of the prelude
or the standard library. `def` adds `doc`, and `find` adds `note` to a close
answer. `refs` and `callers` print places:

<!-- agl: exit 0 -->
```text title="agl --json query callers total"
{"col":37,"from":"main","line":7,"path":"src/main.agl"}
```

`contracts` prints a place, the `function`, the `clause` and its `kind`, and then
the `status` of an `ensures` clause or the calls of a `requires` clause, `proved`
and `checked`. `overflow` prints a place and its `op`. `copies` prints a place, its `op`, the
`place` written, the `loop` and what it is `held_by`. `interval` prints one object with the
`span`, the `expr`, what is `known` and `because`, in the shape a diagnostic
uses for an interval:

<!-- agl: exit 0 -->
```text title="agl --json query interval src/pricing/price.agl:18:16"
{"because":[{"message":"`100 - pct` is computed from its operands","span":{"end":{"col":21,"line":18},"file":"src/pricing/price.agl","start":{"col":12,"line":18}}},{"message":"`pct` is a parameter of type `Percent`","span":{"end":{"col":43,"line":17},"file":"src/pricing/price.agl","start":{"col":31,"line":17}}}],"expr":"100 - pct","known":[{"expr":"100 - pct","range":"0..=100"}],"span":{"end":{"col":21,"line":18},"file":"src/pricing/price.agl","start":{"col":12,"line":18}}}
```

Every shape is listed under [JSON output](json.md#query-answers).

## Not built yet

- `agl query refs` of a type, an interface or a field:

<!-- agl: exit 2 -->
```text title="agl query refs Line"
agl: refs of a type is not supported yet (#640)
```

- `agl query copies` of one function, which lists every place in it where a
  buffer can be copied:

<!-- agl: exit 2 -->
```text title="agl query copies total"
agl: `agl query copies total` is not supported yet (#669); `agl query copies` lists the copies made in a loop
```

- The other questions of the specification are not in the binary:
  `type-at`, `callees`, `reaches`, `errors`, `tests`, `untested`, `wildcards`,
  `todos`, `package` and `foreign`. Each is an unrecognised subcommand, with
  status 2:

<!-- agl: exit 2 -->
```text title="agl query wildcards"
error: unrecognized subcommand 'wildcards'

Usage: agl query [OPTIONS] <COMMAND>

For more information, try '--help'.
```

- `agl refactor` is not in the binary.

## See also

- [`agl explain`](explain.md) answers what a diagnostic means.
- [`agl guide`](guide.md) prints the core of the language.
- [`agl api`](api.md) writes a module's interface to a file.
- [The specification, section 14](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  "Finding things with `agl query`" and "Queries and refactors".
