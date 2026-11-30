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
both sides of the dot (`1.0e9`), durations (`800ms`, `15min`) and one-line
text with interpolation (`"total: {n}"`). A newline ends a statement unless
the line plainly continues: it ends in an operator or an opening bracket, or
the next line starts with `.`, `|` or `else`.

## Types

DOC-SPEC 4. Every value has one static type. There is no `null`, no `any` and
no cast, and no implicit numeric conversion. `Int` has arbitrary precision,
so arithmetic cannot overflow.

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

```rust
test discounted {
  expect discounted(Money.usd(200), 25) == Money.usd(150)
}
```

`expect` reports its operand values and lets the test continue. `forall` runs
its body with generated values that respect refinements, and shrinks a
failure to a seed that replays it.

## Beyond this page

The specification also covers modules and packages (DOC-SPEC 3), interfaces
and generics (6), statements and expressions (7), errors and traps (9),
values, memory and resources (10), structured concurrency (11) and the
standard library (13). What 0.1 leaves out on purpose is listed in
[Deliberate omissions](omissions.md).
