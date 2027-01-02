# The language in brief

AGL is designed for code that a model writes and a person reviews. This page
is an orientation, not a definition: the
[language specification](../spec/index.md)
(draft 0.1) is normative. Each section below names the section of the
specification that it summarizes and ends with the pages that cover it in
full. [A tour of AGL](../tour/index.md) teaches the same ground one program
at a time.

!!! note "Working name"
    AGL is a working name. Source files end in `.agl`, the command is `agl`
    and the manifest is `agl.toml`.

## Principles

- **One way to write each construct.** There is one loop form for counting,
  one way to build a record, one spelling of an exponent. The formatter owns
  layout, so two programs that mean the same thing look the same.
- **Effects are visible in signatures.** A function touches the world only
  through a capability it was given. A function with no capability
  parameter is pure, and that is read from its signature.
- **Mistakes come with the fix.** Every diagnostic has a stable name, and
  many carry a fix marked `safe` or `review`. Constructs borrowed from other languages
  get a diagnostic that names the local form.
- **Tests are part of the source.** Tests sit next to the function they
  check, run against a simulated world, and give the same result on every
  run.

## Source text

[The specification, section 1](../spec/01-lexical-structure.md). Source is UTF-8 with LF line endings and no tabs. Identifiers have
two shapes: `lower_snake` for values, functions and modules, and `UpperCamel`
for types and variants. Any other shape is an error. Comments are `//` and
`///` (a doc comment, whose fenced examples run as tests); there are no block
comments.

Literals include integers (`1_000`, `0xFF`), floats with digits on both sides
of the dot (`1.0e9`), characters (`'a'`, `'\n'`) and strings. An integer
literal takes its type from the context, and one that the type cannot hold is
`type-literal-unrepresentable`.
There are no duration literals: a number followed directly by a letter is
`lex-number-suffix-invalid`, and a duration is the library type
`time.Duration`, built with `time.ms(800)` or `time.minutes(15)`.
A newline ends a statement unless
the line plainly continues: it ends in an operator or an opening bracket, or
the next line starts with `.`, `|` or `else`.

The string type is `String`, and there are four string forms:

| Form | Meaning |
| --- | --- |
| `"total: {n}"` | A constant. Braces are ordinary characters; nothing is embedded |
| `f"total: {n}"` | Embeds values. A placeholder is one simple expression on one line, with no string or character literal, brace or comment inside, and no format options |
| `"""` ... `"""` | A multi-line block. The opening delimiter ends its line, and the closing `"""` follows the last character of the content, so the string visibly ends there (a closing delimiter on its own line is `lex-closing-delimiter-misplaced`). The indentation the content lines share is stripped. A `"` just before the closing delimiter is written `\"` |
| `f"""` ... `"""` | A block that embeds values |

`f` is the only prefix and it must touch the quote. There are no raw or byte
strings. The escapes, in every form, are `\n \t \r \\ \" \{ \} \u{HEX}`.
`for c in text.chars()` walks a `String` one `Char` at a time.

In full: [Strings](strings.md) and [Grammar](grammar.md).

## Types

[The specification, section 4](../spec/04-types.md). Every value has one static type. There is no
`null`, no `any` and no cast, and no implicit numeric conversion. `Int` is a
64-bit signed integer and `Float` is a 64-bit float. The sized types are
`Int8`, `Int16`, `Int32`, `UInt8` to `UInt64` and `Float32`. An integer
operation whose result does not fit its type traps. `Char` is one Unicode
scalar value and has no arithmetic.

User types take four forms:

```rust
type Cart = { items: List<LineItem>, owner: UserId }   // record
type Shape = | Circle(radius: Float) | Empty            // sum, read by match
type UserId = new Int                                   // newtype
type Percent = Int in 0..=100                           // refinement
```

Absence is `Option<T>` and failure is `Result<T, E>`, where `E` may be a
closed union of error types such as `inventory.Error | Cancelled`.

In full: [Types](types.md), [Numbers](numbers.md),
[Match and patterns](match.md) and [Errors and traps](errors.md).

## Functions

[The specification, section 5](../spec/05-functions.md). Every signature is fully annotated; types are
inferred only inside a body. Parameters before `;` are positional and those
after it are labelled at
every call. A parameter is read by default, `mut` when the callee may change
it in place, and `take` when the callee consumes it; the marker is written at
the call too, so a reader sees every mutation.

```rust
pub fn transfer(io: Io, ledger: mut Ledger; from: AccountId, to: AccountId, amount: Money)
  -> Result<Receipt, LedgerError | Cancelled>
  requires amount > Money.zero
```

In full: [Functions](functions.md), [Bindings](bindings.md),
[Control flow](control-flow.md), [Ranges](ranges.md) and
[Closures and iteration](closures.md).

## Capabilities and purity

[The specification, section 8](../spec/08-capabilities-and-purity.md). There are no globals and no ambient I/O. `main` receives an `Io`,
which narrows into `Clock`, `Fs`, `Net`, `Console`, `Log` and others.
Capabilities are second-class: they can be passed and bound, but never stored
in a field, a collection or a closure, so authority cannot leak into data.

In full: [Capabilities](capabilities.md) and
[Values and resources](resources.md).

## Concurrency

[The specification, section 11](../spec/11-concurrency.md). There is no `async` and no `await`: a call
that waits is a plain call that takes an `Io` or a capability narrowed from
it, so the signature says whether a function can block. A task is started
inside a group with `g.spawn` and cannot outlive it. Channels are bounded,
`select` makes exactly one of several channel operations, and a timer is a
channel, so a timeout is an arm. Deadlines and cancellation travel with the
`Io`. In a test, tasks run on a seeded scheduler and a virtual clock.

In full: [Concurrency](concurrency.md).

## Contracts, refinements and tests

[The specification, section 12](../spec/12-contracts-refinements-and-tests.md). The checker proves what interval arithmetic can prove, and the
test runner checks the rest; no solver runs in the loop. `requires` and
`ensures` clauses that are not proved statically are checked at run time.

A test is an ordinary private function whose name starts with `test_` and
whose only parameter has type `Test`, conventionally named `t`, in a test file:
`quote_test.agl` beside `quote.agl`, sharing its module's namespace. There is
no test keyword. A `test_` function with another signature, or a call to one,
is `test-signature-invalid` (or `test-call-forbidden` for a call). Every
other function in a test file is a helper, and a helper that nothing calls is
`test-helper-unused`, so a test whose prefix was forgotten does not go unrun
in silence. Test files are left out of builds.

Specification tests live in `spec/*.spec.agl`, and integration tests, which may
use the real `Io` from `t.system()`, in `spec/*.integration.agl`. A file under
`spec/` is a module of its own (`module my_service.spec`): it imports the
modules it tests and sees only their `pub` items.

```rust
fn test_discount_takes_a_quarter_off(t: Test) {
  t.equal(discounted(Money.usd(200), 25), want: Money.usd(150))
}

fn test_discount_never_raises_the_price(t: Test) {
  t.forall<(Money, Percent)>(fn(each, (price, pct)) {
    each.check(that: discounted(price, pct) <= price, reason: "the discount raised the price")
  })
}
```

`t.equal` reports both values and lets the test continue; `t.fail` stops it.
`t.forall` runs its body with generated values that respect refinements, and
shrinks a failure to a seed that replays it. `t.io` is a simulated `Io`.

In full: [Contracts and refinements](contracts.md) and [Tests](tests.md).

## Beyond this page

Each feature has a page of its own, with the form, the rules and what the
compiler rejects.

| Page | Covers |
| --- | --- |
| [Strings](strings.md) | The four string forms, placeholders and escapes |
| [Numbers](numbers.md) | `Int`, `Float`, the sized types, overflow traps and conversions |
| [Types](types.md) | Records, sum types, newtypes, `Option` and structural equality |
| [Bindings](bindings.md) | `let`, `var`, constants, and the rule that every binding is used |
| [Functions](functions.md) | Signatures, labelled parameters, `mut` and `take` |
| [Control flow](control-flow.md) | `if`, `for`, `while`, `for { }`, `break` and `continue` |
| [Ranges](ranges.md) | `a..<b` and `a..=b`, and why `a..b` is an error |
| [Match and patterns](match.md) | Patterns, exhaustive `match`, and why there are no guards or or-patterns |
| [Closures and iteration](closures.md) | `fn(n) { … }`, capture by copy, and `Seq` |
| [Interfaces and generics](interfaces.md) | `interface`, `impl … for`, bounds and laws |
| [Errors and traps](errors.md) | `Result`, `?`, `guard let`, closed unions of error types, and traps |
| [Capabilities](capabilities.md) | `Io` and what narrows from it, and pure functions |
| [Values and resources](resources.md) | Value semantics, `resource type` and linear values |
| [Concurrency](concurrency.md) | A blocking call as a plain call, task groups, deadlines and cancellation, channels and `select` |
| [Contracts and refinements](contracts.md) | Refinement types, `requires`, `ensures`, on a function or a record type, and what the checker proves |
| [Tests](tests.md) | `_test.agl` files, the `Test` value, `t.forall` and the simulated world |
| [Modules and packages](modules.md) | `agl.toml`, `module`, `import` and `pub` |
| [Keywords](keywords.md) | The 39 reserved words, the five contextual words and the three attributes, one section each |
| [Grammar](grammar.md) | The lexical rules and every production, with accepted and rejected lines |

What version 0.1 leaves out on purpose is listed in
[Deliberate omissions](omissions.md), and the same programs in Go, Rust and
AGL are in [Compared with Go and Rust](compare/index.md). The standard
library is in [the specification, section 13](../spec/13-standard-library.md).

What aglet builds today, and each part that is not built yet, is in
[Status](../status.md).
