# Diagnostics

Every diagnostic is identified by a name of three or four words: its area, its
subject and its problem, such as `match-arms-not-exhaustive`. Names are stable
once released ([the specification, section
14](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76)). The compiler prints
no numeric codes. Readers of older output can map a code such as `E0240` to
its name or names in
[diagnostic-names.md](https://github.com/koblas/aglet/blob/main/docs/diagnostic-names.md).

## Reading a diagnostic

`agl check` on a file with two mistakes:

<!-- agl: new -->
<!-- agl: file demo.agl -->
```rust title="AGL, rejected"
module app

fn grow(n: Int) -> Int {
  var total = n
  total += 1
  let max = 1e9
  total
}
```

<!-- agl: exit 1 -->
```text title="agl check demo.agl"
demo.agl:5:9-5:11: error[foreign-compound-assignment] there is no `+=`; write `x = x + y`
  docs: agl explain foreign-compound-assignment
demo.agl:6:13-6:16: error[lex-number-invalid] a Float literal needs digits on both sides of the dot
  fix (safe): write `1.0e9`
    6:13-6:16 -> "1.0e9"
  docs: agl explain lex-number-invalid
```

| Part | Example | Holds |
| --- | --- | --- |
| Place | `demo.agl:6:13-6:16` | The file, then the start and the end of the span as `line:col`. The end is exclusive |
| Severity | `error` | `error` or `note`. There are no warnings and no way to silence a diagnostic |
| Name | `[lex-number-invalid]` | The diagnostic's name, the argument of `agl explain` |
| Message | `a Float literal needs…` | What is wrong, and often the form to write. Its wording may change between versions; the name does not |
| `related` lines | `related 3:15-3:20: …` | Other places the message refers to, when there are any |
| `fix` lines | ``fix (safe): write `1.0e9` `` | A repair, marked `safe` or `review`, and under it each edit: the span and the text that replaces it |
| `docs` line | `docs: agl explain lex-number-invalid` | The command that prints the rule |

- Lines and columns start at 1. Columns count Unicode scalar values.
- A `safe` fix removes its diagnostic and cannot change the meaning of code
  that already compiled. A `review` fix changes behaviour or guesses intent.
  [`agl fix`](fix.md) applies the first kind, and the second with `--review`.
- Output is ordered by file, then position, and is the same on every run.
- With `--json` each diagnostic is one object with the same fields:
  [JSON output](json.md#diagnostic).

## Looking up a name

[`agl explain`](explain.md) prints the rule, an example and the fix. It is the
authority for the names aglet emits, and the area pages below are generated
from the same text.

<!-- agl: exit 0 -->
```text title="agl explain lex-number-invalid"
lex-number-invalid: malformed number literal

Int literals have no octal form, and the only radix prefixes are `0x` and `0b`. A prefix is followed by digits of its radix, and a binary literal has only `0` and `1`. Float literals need digits on both sides of the dot, so an exponent follows a fraction.

Example: `0x`, `0b12`, or `1e9`.

Fix: write digits of the radix after the prefix. `1e9` is written `1.0e9`; the safe fix does so.

(Provisional name assigned by the bootstrap compiler; see docs/decisions.md.)
```

A name that aglet has not defined yet gets `agl: no diagnostic <name> is
defined yet` and exit status 2.

## Areas

The first word of a name is its area. Each area has a page that lists its
diagnostics with the text `agl explain` prints.

| Area | Covers |
| --- | --- |
| [`lex`](diagnostics/lex.md) | Tokens: strings, numbers, identifiers, whitespace, encoding |
| [`format`](diagnostics/format.md) | A file that `agl fmt` would change |
| [`syntax`](diagnostics/syntax.md) | The grammar: delimiters, ranges, loop labels, declarations |
| [`match`](diagnostics/match.md) | Patterns, exhaustiveness and `guard let` |
| [`name`](diagnostics/name.md) | Modules, items, visibility, shadowing, unused bindings, deprecation |
| [`import`](diagnostics/import.md) | Imports, aliases and cycles |
| [`type`](diagnostics/type.md) | Types, bounds, `impl`s, refinements and constants |
| [`call`](diagnostics/call.md) | Calls, arguments, `?`, unused values and union methods |
| [`closure`](diagnostics/closure.md) | What a closure may capture |
| [`capability`](diagnostics/capability.md) | Where a capability or task may be stored |
| [`resource`](diagnostics/resource.md) | Linearity: resources finished, given away or lent |
| [`task`](diagnostics/task.md) | Channels and `Locked` contents |
| [`select`](diagnostics/select.md) | `select` arms and guards |
| [`contract`](diagnostics/contract.md) | `requires`, `ensures` and interval proofs |
| [`test`](diagnostics/test.md) | Test files, `test_` functions and simulation |
| [`package`](diagnostics/package.md) | `agl.toml`, `agl.lock` and `api.agli` |
| [`foreign`](diagnostics/foreign.md) | Foreign idioms ([catalog](../language/omissions.md#foreign-idioms)) and foreign code |

## Lexical names

The specification assigns these:

| Name | Meaning |
| --- | --- |
| `lex-number-suffix-invalid` | A letter directly after a number, such as `800ms`. Durations are library values: `time.ms(800)` |
| `lex-escape-invalid` | Unknown escape in a string or a character |
| `lex-string-not-closed` | Line break in a one-line string; reported at the opening quote |
| `lex-char-not-closed` | A `'` with no closing `'` after one character; reported at the opening quote |
| `lex-single-quote-forbidden` | Single quotes around no character or several |
| `lex-placeholder-missing` | An `f` literal with no placeholder; the safe fix removes the `f` |
| `lex-placeholder-invalid` | A placeholder that is not a simple expression |
| `lex-closing-delimiter-misplaced` | A block's closing `"""` on a line of its own; it follows the last content character. Safe fix: join it onto the last line |

In the pattern area, `match-guard-pattern-invalid` (a `guard let` whose
pattern is not `Some(p)` or `Ok(p)`) is built; the other pattern names need the
checker.

`foreign-string-plus` (`"a" + b`), `foreign-if-let` (`if let`) and
`foreign-interpolation-syntax` (foreign interpolation such as `${x}`, `\(x)` or
`format!(...)`) are foreign idioms.

## Names and imports

`agl check` on a package (a directory with `agl.toml`) also checks modules,
imports, items, visibility, deprecation and local names:

| Name | Meaning |
| --- | --- |
| `name-module-line-mismatch` | A file's `module` line is not the package name plus its directory under `src/`. Safe fix when the directory is a module name |
| `name-module-directory-invalid` | A directory under `src/` is not a module name |
| `name-variant-duplicate` | A variant name used twice in one module |
| `import-module-duplicate` | Two imports in one file import the same module. Give one an alias |
| `import-qualifier-duplicate` | An import binds a qualifier that another import of the file, or an item of the module, already binds. Give the import an alias |
| `import-cycle-forbidden` | An import cycle between the package's modules |
| `name-qualifier-invalid` | A dotted qualifier at a use, as `ledger.accounts.post(e)`. Safe fix to the file's qualifier for that module |
| `package-handle-duplicate` | A dependency handle in `agl.toml` that is repeated |
| `package-handle-invalid` | A dependency handle in `agl.toml` that is `std`, the package's own name, or not a lower-case name |
| `import-alias-redundant` | An alias where the plain import would not clash. The safe fix removes it and renames its uses |
| `import-alias-ambiguous` | One alias for two modules, in one package |
| `import-alias-duplicate` | One module under two aliases, in one package. The safe fix writes the first alias; an alias that already names another module has no fix |
| `name-shadowing-forbidden` | A name is rebound in the block that already binds it, or bound twice in one pattern or parameter list, or a type parameter reuses a name it must not |
| `import-item-forbidden` | An import names an item, not a module |
| `name-binding-unused` | An unused binding. The fix writes `_` |
| `name-change-unused` | A change to a `var` that no path reads afterwards, such as a change to a copy of a loop's item. No fix: the message names the place that was copied, and `agl explain` lists the repairs |
| `import-name-unused` | An unused import. The safe fix removes it |
| `name-plain-placeholder-forbidden` | `{name}` in a plain literal where `name` is a binding: a missing `f` |
| `name-function-deprecated` | A use of a `@deprecated` function or method outside test files. For a function whose body is one expression, the fix puts the body in place of the call, importing what the file lacks: safe when nothing is evaluated twice, dropped or reordered and nothing takes its type from context, review otherwise. A body with `?` or a nested `return` gets no fix |
| `name-type-deprecated` | A use of a `@deprecated` type outside its own declaration, its own `impl` and test files. No fix |
| `name-attribute-unknown` | An `@name` that is not `deprecated`, `noalloc`, `budget`, `notrap` or `trusted_pure` |
| `syntax-attribute-forbidden` | An attribute where it cannot sit: on the wrong declaration, a statement, a field or variant, a repeat, or with no declaration after it |
| `call-attribute-arguments-mismatch` | An attribute's arguments do not fit it, or a bench has no `@budget` |
| `syntax-attribute-spelling-stale` | An old spelling (`noalloc`, `deprecated use f`, `budget(...)` after a bench's name). The safe fix writes the attribute |
| `name-self-misplaced` | A `self` parameter outside a method's receiver: in a free function, or after another parameter |
| `type-main-signature-invalid` | A root-module `pub fn main` not of the shape `pub fn main(io: Io, args: List<String>) -> Result<(), E>`, at the first part that differs |
| `name-item-duplicate` | An item declared twice in one module |
| `name-prelude-redefinition-forbidden` | An item named after a prelude name |
| `name-member-private` | A member of another module that is not `pub` |
| `name-constructor-private` | The constructor of a `pub opaque` type, used in another module |
| `import-module-unknown` | Import of a module that does not exist. For an unknown first segment, the message lists the handles `agl.toml` declares |
| `name-value-unknown` | Unknown lower-case name |
| `name-type-unknown` | Unknown type, variant or interface name |
| `name-member-unknown` | A member `m.x` that module `m` does not have |

A name from another module is written through that module: `quotes.Priced`,
not `Priced`. When one import of the file has the name, `name-value-unknown`
and `name-type-unknown` carry a safe fix that adds the module to every use.

An unknown name that comes from another language gets its foreign-idiom name
instead: `throw` (`foreign-try-catch`), `null` (`foreign-null-value`), `range`
(`foreign-c-for-loop`), `this` (`foreign-class-inheritance`), `await`
(`foreign-async-await`), `print` (`foreign-print-call`), `yield`
(`foreign-yield-statement`).

## Foreign code and packages

| Name | Meaning |
| --- | --- |
| `package-manifest-invalid` | `agl.toml` is not TOML, has a table or value of the wrong shape, or has a top-level table the spec does not define. The message names the closest known table |
| `package-name-missing` | `agl.toml` has no `[package] name` |

## Provisional names

Where the specification has not assigned a name for a rule aglet enforces,
aglet assigns one and marks it provisional; `agl explain` says so. Each one is
recorded, with the conformance case that pins it, in [Implementation
decisions](https://github.com/koblas/aglet/blob/main/docs/decisions.md) as a
candidate for the specification's open items.

The ones today:

| Name | Meaning |
| --- | --- |
| `lex-source-oversized` | Source too large |
| `lex-literal-prefix-invalid` | Unknown literal prefix, such as `r"..."` or `b"..."` |
| `lex-block-not-closed` | A `"""` block is not closed |
| `lex-opening-delimiter-misplaced` | Text after a block's opening `"""` |
| `lex-block-not-multiline` | A block on one line |
| `lex-encoding-invalid` | Source is not UTF-8 |
| `lex-character-invalid` | Characters that begin no token |
| `lex-bom-forbidden` | A byte order mark |
| `lex-number-invalid` | Malformed number |
| `foreign-block-comment` | Block comment |

## One diagnostic per root cause

A front end that reports a cascade teaches a model to fix the wrong line.
aglet reports one diagnostic per root cause: a file with carriage returns on
every line gets one `lex-whitespace-forbidden`, whose single safe fix removes all of them.
