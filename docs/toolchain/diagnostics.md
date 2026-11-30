# Diagnostics

Every diagnostic has a code of the form `Ennnn` and a rule name, such as
`E0022 foreign-compound-assignment`. Codes are stable once assigned
(DOC-SPEC 14).

## Looking up a code

`agl explain` prints the rule, an example and the fix. It is the authority for
the codes aglet emits; this page does not repeat them.

```text
$ agl explain E0005
E0005 malformed-number: malformed number literal

Int literals have no leading zeros and no octal. The only radix prefixes are `0x` and `0b`. `_` separates digits but cannot lead, trail or double. Float literals need digits on both sides of the dot.

Example: `1e9` is written `1.0e9`; `0o17` is written `0xF` or `15`.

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

## Provisional codes

Where the specification has not assigned a code for a rule aglet enforces,
aglet assigns one inside the right range and marks it provisional; `agl
explain` says so. Each one is recorded, with the conformance case that pins
it, in [Implementation decisions](https://github.com/koblas/aglet/blob/main/docs/decisions.md)
as a candidate for the specification's open items.

## One diagnostic per root cause

A front end that reports a cascade teaches a model to fix the wrong line.
aglet reports one diagnostic per root cause: a file with carriage returns on
every line gets one `E0001`, whose single safe fix removes all of them.
