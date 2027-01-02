# 0. Status and scope

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

This specification specifies version 0.1 of the language closely enough to implement a parser, checker, interpreter and standard library from it. It is a draft. Where the brief leaves a question open, this specification picks the recommended answer and section 16 lists the choice.

- **Working name.** AGL. Source files end in `.agl`, the command is `agl`, and the manifest is `agl.toml`. Rename freely; nothing depends on the name.
- **Precedence.** Where an example in the brief differs from this specification, this specification wins.
- **Normative words.** "Must" and "must not" bind an implementation. A name such as `match-arms-not-exhaustive` is the diagnostic a violation produces (section 14).
- **Build order.** Sections 1 to 12 and 14 are Phase 1: the checker, the interpreter and the tools. Section 13 is split by phase. Section 15 describes the compiled backend for Phase 2, which targets LLVM. Foreign functions in section 8 also wait for Phase 2.
- **Not in 0.1.** Macros, reflection, type aliases, default arguments, a package registry and a proof tier.
