# Language specification

The specification defines version 0.1 of AGL: its syntax, its rules, the
standard library, the diagnostics and the tools. It is normative. Where a page
of this site and the specification differ, the specification is right about
the language, and `agl` is right about what is built.

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

## Sections

| Section | Covers |
| --- | --- |
| [0. Status and scope](00-status-and-scope.md) | This specification specifies version 0.1 of the language closely enough to implement a parser, checker, interpreter and standard library from it |
| [1. Lexical structure](01-lexical-structure.md) | Source is UTF-8 with LF line endings and no tabs |
| [2. Grammar](02-grammar.md) | The grammar is LL with bounded lookahead and has no context-sensitive lexing |
| [3. Modules and packages](03-modules-and-packages.md) | A package is a directory with an `agl.toml` |
| [4. Types](04-types.md) | Every value has one static type |
| [5. Functions](05-functions.md) | Every function signature is fully annotated |
| [6. Interfaces, generics and operators](06-interfaces-generics-and-operators.md) | An interface is a named set of method signatures and laws |
| [7. Statements and expressions](07-statements-and-expressions.md) | Blocks, `if` and `match` are expressions |
| [8. Capabilities and purity](08-capabilities-and-purity.md) | A function can affect the world only through a capability value passed to it |
| [9. Errors and traps](09-errors-and-traps.md) | A failure the caller should handle is a value |
| [10. Values, memory and resources](10-values-memory-and-resources.md) | Every plain value behaves as its own copy |
| [11. Concurrency](11-concurrency.md) | Concurrency is structured |
| [12. Contracts, refinements and tests](12-contracts-refinements-and-tests.md) | The checker proves what interval arithmetic can prove, and the test runner checks the rest |
| [13. Standard library](13-standard-library.md) | The library offers one way to do each job, and every function that touches the world takes a capability or a resource |
| [14. Toolchain](14-toolchain.md) | One binary, `agl`, holds every tool, and every command can answer in JSON |
| [15. Implementation notes](15-implementation-notes.md) | This section is advice, not specification |
| [16. Open items](16-open-items.md) | This draft had to choose where the brief leaves a question open |

## Reading it

- It is a draft, and it changes. The revision above is the one this copy was
  made from.
- It refers to "the brief": the design brief that came before it. The brief
  is not part of this site. Where the two differ the specification wins, so
  nothing in it depends on the brief.
- "The user" in section 16 is the owner of the language, who rules on each
  open question.
- A number after `#`, such as #705, is an issue in
  [koblas/aglet](https://github.com/koblas/aglet/issues).
- For a first reading, [A tour of AGL](../tour/index.md) and
  [The language in brief](../language/index.md) cover the same ground with
  programs that run.
