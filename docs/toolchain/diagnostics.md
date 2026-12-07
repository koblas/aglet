# Diagnostics

Every diagnostic has a code of the form `Ennnn` and a rule name, such as
`E0022 foreign-compound-assignment`. Codes are stable once assigned
(DOC-SPEC 14).

## Looking up a code

`agl explain` prints the rule, an example and the fix. It is the authority for
the codes aglet emits; this page does not repeat them.

```text
$ agl explain E0019
E0019 malformed-number: malformed number literal

Int literals have no leading zeros and no octal. The only radix prefixes are `0x` and `0b`. `_` separates digits but cannot lead, trail or double. Float literals need digits on both sides of the dot.

Example: `1e9` is written `1.0e9`; `0755` is written `755`.

(Provisional code assigned by the bootstrap compiler; see docs/decisions.md.)
```

A code that aglet has not defined yet gets `agl: no diagnostic <code> is
defined yet` and exit status 2.

## Code ranges

| Range | Area |
| --- | --- |
| E0001–E0019 | Lexical and format |
| E0020–E0049 | Foreign idioms ([catalog](../language/omissions.md#foreign-idioms)) |
| E0050–E0099 | Syntax |
| E0100–E0149 | Patterns |
| E0150–E0199 | Names and imports |
| E0200–E0299 | Types |
| E0300–E0399 | Calls and results |
| E0400–E0499 | Mutation, closures, capabilities |
| E0500–E0599 | Resources |
| E0600–E0699 | Concurrency |
| E0700–E0799 | Contracts and refinements |
| E0800–E0899 | Tests and oracle |
| E0900–E0999 | Foreign code and packages |

## Lexical codes

The specification assigns these:

| Code | Meaning |
| --- | --- |
| E0003 | A letter directly after a number, such as `800ms`. Durations are library values: `time.ms(800)` |
| E0004 | Unknown escape in a string |
| E0005 | Line break in a one-line string; reported at the opening quote |
| E0006 | An `f` literal with no placeholder; the safe fix removes the `f` |
| E0007 | A placeholder that is not a simple expression |
| E0008 | A block's closing `"""` on a line of its own; it follows the last content character. Safe fix: join it onto the last line |

In the pattern range, E0111 (a `guard let` whose pattern is not `Some(p)` or
`Ok(p)`) is built; the other pattern codes need the checker.

E0038 (`"a" + b`), E0039 (`if let`) and E0042 (foreign interpolation such as
`${x}`, `\(x)` or `format!(...)`) are in the foreign-idiom range.

## Names and imports

`agl check` on a package (a directory with `agl.toml`) also checks modules,
imports, items, visibility, deprecation and local names:

| Code | Meaning |
| --- | --- |
| E0150 | A file's `module` line is not the package name plus its directory under `src/`. Safe fix when the directory is a module name |
| E0152 | A variant name used twice in one module |
| E0153 | Two imports in one file bind the same qualifier, or import the same module. Give one an alias |
| E0154 | An import cycle between the package's modules |
| E0155 | A dotted qualifier at a use, as `ledger.accounts.post(e)`. Safe fix to the file's qualifier for that module |
| E0157 | A dependency handle in `agl.toml` that is `std`, the package's own name, repeated, or not a lower-case name |
| E0158 | An alias where the plain import would not clash. The safe fix removes it and renames its uses |
| E0159 | One module under two aliases, or one alias for two modules, in one package. For a second alias the safe fix writes the first one; an alias that already names another module has no fix |
| E0160 | A binding reuses a visible name: a local, parameter, module item or imported module; or an import names an item, not a module |
| E0161 | An unused binding. The fix writes `_` |
| E0162 | An unused import. The safe fix removes it |
| E0163 | `{name}` in a plain literal where `name` is a binding: a missing `f` |
| E0170 | A use of a deprecated function. The safe fix renames it to the replacement its `deprecated use` clause names, importing that module when the file does not yet |
| E0171 | A `deprecated use` replacement that does not exist, is not visible where the deprecated function is, has another signature, or is itself deprecated |
| E0194 | A `self` parameter outside a method's receiver: in a free function, or after another parameter |
| E0195 | A root-module `pub fn main` not of the shape `pub fn main(io: Io, args: List<String>) -> Result<(), E>`, at the first part that differs |
| E0196 | An item declared twice in one module, or named after a prelude name |
| E0197 | A member of another module that is not `pub`, or the constructor of a `pub opaque` type |
| E0198 | Import of a module that does not exist. For an unknown first segment, the message lists the handles `agl.toml` declares |
| E0199 | Unknown name, or a member `m.x` that module `m` does not have |

A name from another module is written through that module: `quotes.Priced`,
not `Priced`. When one import of the file has the name, E0199 carries a safe
fix that adds the module to every use.

An unknown name that comes from another language gets its foreign-idiom code
instead of E0199: `throw` (E0020), `null` (E0021), `range` (E0023), `this`
(E0025), `await` (E0027), `print` (E0029), `yield` (E0041).

## Foreign code and packages

| Code | Meaning |
| --- | --- |
| E0940 | `agl.toml` has the wrong shape: not TOML, a table or value of the wrong shape, or a top-level table the spec does not define. The message names the closest known table |

## Provisional codes

Where the specification has not assigned a code for a rule aglet enforces,
aglet assigns one inside the right range and marks it provisional; `agl
explain` says so. Each one is recorded, with the conformance case that pins
it, in [Implementation decisions](https://github.com/koblas/aglet/blob/main/docs/decisions.md)
as a candidate for the specification's open items.

The ones today:

| Code | Meaning |
| --- | --- |
| E0009 | Source too large |
| E0014 | Unknown literal prefix, such as `r"..."` or `b"..."` |
| E0015 | A `"""` block is not closed |
| E0016 | Text after a block's opening `"""`, or a block on one line |
| E0017 | Source is not UTF-8 |
| E0018 | Unexpected characters, a byte order mark, or single quotes |
| E0019 | Malformed number |
| E0049 | Block comment |

## One diagnostic per root cause

A front end that reports a cascade teaches a model to fix the wrong line.
aglet reports one diagnostic per root cause: a file with carriage returns on
every line gets one `E0001`, whose single safe fix removes all of them.
