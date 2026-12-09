# The language in brief

AGL is designed for code that a model writes and a person reviews. This page
is an orientation, not a definition: the
[language specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76)
(DOC-SPEC, draft 0.1) is normative, and each section below names the part of
it that it summarizes.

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
- **Mistakes come with the fix.** Every diagnostic has a stable code and a
  rule name, and most carry a fix. Constructs borrowed from other languages
  get a diagnostic that names the local form.
- **Tests are part of the source.** Tests sit next to the function they
  check, run against a simulated world, and give the same result on every
  run.

## Source text

DOC-SPEC 1. Source is UTF-8 with LF line endings and no tabs. Identifiers have
two shapes: `lower_snake` for values, functions and modules, and `UpperCamel`
for types and variants. Any other shape is an error. Comments are `//` and
`///` (a doc comment, whose fenced examples run as tests); there are no block
comments.

Literals include integers of any size (`1_000`, `0xFF`), floats with digits on
both sides of the dot (`1.0e9`) and strings. There are no duration literals:
a number followed directly by a letter is error `lex-number-suffix-invalid`, and a duration is the
library type `time.Duration`, built with `time.ms(800)` or `time.minutes(15)`.
A newline ends a statement unless
the line plainly continues: it ends in an operator or an opening bracket, or
the next line starts with `.`, `|` or `else`.

The string type is `String`, and there are four string forms:

| Form | Meaning |
| --- | --- |
| `"total: {n}"` | A constant. Braces are ordinary characters; nothing is embedded |
| `f"total: {n}"` | Embeds values. A placeholder is one simple expression on one line, with no string literal, brace or comment inside, and no format options |
| `"""` ... `"""` | A multi-line block. The opening delimiter ends its line, and the closing `"""` follows the last character of the content, so the string visibly ends there (a closing delimiter on its own line is `lex-closing-delimiter-misplaced`). The indentation the content lines share is stripped. A `"` just before the closing delimiter is written `\"` |
| `f"""` ... `"""` | A block that embeds values |

`f` is the only prefix and it must touch the quote. There are no raw or byte
strings. The escapes, in every form, are `\n \t \r \\ \" \{ \} \u{HEX}`.

## Types

DOC-SPEC 4. Every value has one static type. There is no `null`, no `any` and
no cast, and no implicit numeric conversion. `Int` is a 64-bit integer
and overflow traps. The sized types `Int8` to `UInt64` and `Float32` are coming;
aglet does not implement them yet.

User types take four forms:

```rust
type Cart = { items: List<LineItem>, owner: UserId }   // record
type Shape = | Circle(radius: Float) | Empty            // sum, read by match
type UserId = new Int                                   // newtype
type Percent = Int in 0..=100                           // refinement
```

Absence is `Option<T>` and failure is `Result<T, E>`, where `E` may be a
closed union of error types such as `inventory.Error | Cancelled`.

## Functions

DOC-SPEC 5. Every signature is fully annotated; types are inferred only inside
a body. Parameters before `;` are positional and those after it are labeled at
every call. A parameter is read by default, `mut` when the callee may change
it in place, and `take` when the callee consumes it; the marker is written at
the call too, so a reader sees every mutation.

```rust
pub fn transfer(io: Io, ledger: mut Ledger; from: AccountId, to: AccountId, amount: Money)
  -> Result<Receipt, LedgerError | Cancelled>
  requires amount > Money.zero
```

## Capabilities and purity

DOC-SPEC 8. There are no globals and no ambient I/O. `main` receives an `Io`,
which narrows into `Clock`, `Fs`, `Net`, `Console`, `Log` and others.
Capabilities are second-class: they can be passed and bound, but never stored
in a field, a collection or a closure, so authority cannot leak into data.

## Contracts, refinements and tests

DOC-SPEC 12. The checker proves what interval arithmetic can prove, and the
test runner checks the rest; no solver runs in the loop. `requires` and
`ensures` clauses that are not proved statically are checked at run time.

A test is an ordinary private function whose name starts with `test_` and
whose only parameter has type `Test`, conventionally named `t`, in a test file:
`quote_test.agl` beside `quote.agl`, sharing its module's namespace. There is
no test keyword. A `test_` function with another signature, or a call to one,
is `test-signature-invalid` (or `test-call-forbidden` for a call). Every other function in a test file is a helper, and a helper that
nothing calls is `test-helper-unused`, so a test whose prefix was forgotten does not go unrun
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

## Beyond this page

The specification also covers modules and packages (DOC-SPEC 3), interfaces
and generics (6), statements and expressions (7), errors and traps (9),
values, memory and resources (10), structured concurrency (11) and the
standard library (13). What 0.1 leaves out on purpose is listed in
[Deliberate omissions](omissions.md).

One feature at a time, with what the compiler rejects: [Ranges](ranges.md).

aglet parses `guard let` statements and the `@deprecated` attribute, and
checks what their syntax alone shows (`match-guard-pattern-invalid`: a guard binds `Some(p)` or
`Ok(p)`). The rules that need types wait for the checker: an `else` block that
can fall through (`match-guard-not-diverging`), a deprecated call (`name-function-deprecated`), and the sized numeric
types `Int8` to `UInt64` and `Float32` with overflow traps.
