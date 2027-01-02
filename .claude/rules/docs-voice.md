---
paths:
  - "docs/index.md"
  - "docs/status.md"
  - "docs/llms.txt"
  - "docs/language/**"
  - "docs/toolchain/**"
  - "docs/contributing/**"
---

# Documentation voice

Applies to every published page of the docs site. Which page type a fact belongs on, and the
checks, are in the `agl-docs` skill; this file is how the sentence reads once it is there.
Model page: `docs/language/ranges.md`.

## Register follows the page type

- Tour lesson: second person, present tense, one path. "You run `agl check`. It reports one
  error."
- Feature page, reference, diagnostic page: third person, about the language or the tool.
  "A range states its end", "`agl fix` writes `..<`". Never "you should", never "we".
- Compare page: third person, the same program in each language, the trade-off stated for
  both sides. Say what AGL gives up.
- `llms.txt`: imperative, addressed to a model that is about to write AGL. "Write `var`, not
  `let mut`."

## Sentences

- Short declaratives. Lead with the fact; the condition follows ("The body does not run when
  the start is past the end").
- Join a rule and its consequence with a colon, not "which means".
- Present tense for what the language and the tools do. No "will" for normal behaviour.
- No filler or reassurance: "simply", "just", "easily", "of course", "note that", "please".
- No marketing adjectives ("powerful", "elegant", "blazing"), no exclamation marks, no
  "successfully". Say what it does and let the reader judge.
- No "we" or "our". The subject is AGL, a construct, a command, or the reader.
- Numbers and limits are exact and come from the code or the specification, never "a few" or
  "large".
- State a design choice with its reason in one sentence, and the cost in the next. A page
  that only praises is not finished.

## Words

- One term per concept, spelled as the specification spells it: capability, refinement, sum
  type, record, trap, diagnostic, fix. Never a synonym for variety.
- A diagnostic is named by its name in backticks (`syntax-range-end-ambiguous`), every time.
  Never "the range error".
- A fix is `safe` or `review`, in those words.
- Something not implemented is "not built yet", stated where the reader meets it, never
  "coming soon" or "planned".
- Code identifiers, commands, flags, file names and diagnostic names are in backticks.
- British spelling, as the specification uses: behaviour, labelled.

## Other languages

- Name the language and show its form. "It leaves the end out in Rust and Zig", not "some
  languages".
- Never call another language's choice wrong. Say what it was built for and what differs
  here.
- A reader's habit from another language is the reason a rule exists: say which habit.

## Compiler output

- Output on a page is what the tool printed, whole and unedited. Never shorten a message,
  renumber a position or write one from memory.
- Prose after a diagnostic says what the reader does next, in one sentence. It does not
  repeat the message.

## Admonitions

- Every admonition has a title that states the point ("Working name"), never a bare
  `!!! note`.
- `note`: context the reader needs first. `warning`: doing it wrong loses work. No `tip` or
  `info`.
- At most one at the top of a page; anything longer is a section.

## Links

- Link text is the target page's title or what the reader gets there, never "here" or "this
  page".
- The specification is cited as "the specification, section 7", linked to the site's own copy
  of that section under `docs/spec/`. The site is standalone: no page links to a Claude
  artifact or doc (claude.ai). No invariant,
  pitfall or decision ids (`INV-`, `IMP-`, `L-`, `D-`) and no design-note numbers on a
  published page.
