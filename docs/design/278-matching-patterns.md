# 278: `matching` patterns

**Implements:** DOC-SPEC 12 (`matching` row of the refinement table, the pattern subset), DOC-SPEC 14
(E0702). **Issues:** #278 (IV-8), #311 (IV-8c, ruling #306). **Status:** built

## Scope

- A pattern parser and a linear-time matcher for the DOC-SPEC 12 subset.
- E0702 at a `matching` pattern outside the subset, once, at the declaration; the declaration is bad
  (IV-19), so its uses report nothing more.
- The checker proves a string literal into a `matching` refinement (DOC-SPEC 12: "Literals"): a
  literal the pattern matches is accepted, one it does not is E0700. Any other value stays E0700,
  now with the `R.of(x)` fix offered, as for `len`.
- `R.of` on a `matching` refinement is built: `Option<R>`, as for the other forms, including chains
  that mix `matching` with `len` or with another `matching` (`type Short = Sku len 5..=5`). JSON
  decoding of a `matching` refinement follows, since it reads the same `ir::Refine` (test/1009).

Ruling #375 (DOC-SPEC rev 505) settles quantifier spellings and the size rule (IV-8e).

## Design

**`agl_ir::pattern`** (new module in `agl-ir`, which both `agl-check` and `agl-interp` already use;
no dependencies):

- `Pattern::parse(&str) -> Result<Pattern, PatternError>` over the *decoded* text of the pattern
  literal (AGL string escapes already applied, so a pattern escape is written `"\\."` in source).
  `PatternError { at: usize /* byte offset in the decoded text */, construct: String, message }`.
  The parser stops at the first error.
- Recursive-descent parse to an AST (`Alt`, `Concat`, `Repeat{min,max}`, `Class{negated, ranges}`,
  `Any`, `Lit(char)`, `Group`), compiled to a Thompson NFA (`Char`, `Class`, `Any`, `Split`, `Jmp`,
  `Match`). `is_match(&str) -> bool` runs a Pike-style state-set simulation over Unicode scalars:
  O(text × program), no backtracking. Success only when `Match` is reached at end of input.
- Counted repeats expand into copies. A compiled program over 10 000 instructions is E0702 ("too
  large"): an interim limit, not part of the subset (ruling #375).
- `Pattern` is immutable, held in `Arc<Pattern>`, and keeps its source text.

**`ir::Refine::Matching { patterns: Vec<Arc<Pattern>>, low: Option<i128>, high: Option<i128> }`**:
every pattern matches and the scalar length is in `low..=high`. `Refine` drops `Copy` and stays
`Clone + Debug`; `PartialEq` on patterns compares source text. Call sites that relied on `Copy` take
`&Refine` or `.cloned()`. `lower::meet` gains: `Matching ⊓ Matching` concatenates the patterns and
meets the lengths; `Matching ⊓ Len` (either order) meets the lengths into the `Matching`.

**Declaration check** (`types/refine_decl.rs`): for each `RefineDef` with `matching`:
- a lexer error inside the literal (E0004 for `"\d"`) needs no branch: decision N-1 skips the type
  pass for the package, so the E0004 stands alone (IV-8f);
- decode the `StringLit` (plain or `"""` block; `f` is already E0050) and `Pattern::parse`;
  on `Err` push E0702 at the literal's span and add the declaration to `bad`.
A refinement whose base is bad is already bad by the chain rule (IV-19).

**Lowering** (`lower/mod.rs::refinement`): `matching` yields `Refine::Matching` with one pattern when
it parses, `None` otherwise (only reachable for a bad declaration). `refine_not_built` keeps its
wording for the bounds-not-literal case only.

**Interval proofs** (`types/infer/interval.rs`, edits limited to the `Matching` arms):
`Level::Matching(Refine)` from the same lowering; the leaf arm decodes a placeholder-free string
literal (sharing `len_literal`'s decoding, which covers block literals) and checks it with
`refine_holds`-equivalent logic in `agl_ir` (`Refine::Matching::holds_str`). A literal that does not
match is "this literal does not match `Sku`'s pattern"; a non-literal is the existing
`Fail::Literal{literal:false}` text, with the `.of` fix kept. `Fail::Matching` and its "(#278)"
message go away.

**Interpreter** (`eval.rs`): `refine_holds` for `Matching` on `Value::Str` calls the same
`holds_str`; `unproved` renders `matching "<source>"`.

## Errors and recovery

| Code | Where | After |
| --- | --- | --- |
| E0702 | the pattern literal; message names the construct | declaration bad (IV-19); uses, `R.of`, refinements over it, literals into it report nothing |
| (earlier) E0004 inside the pattern literal | lexer | N-1: no type pass, so no E0702 and no E0700 |
| E0700 | a literal the pattern does not match, or a non-literal | as today |

One diagnostic per pattern: the parser stops at the first construct outside the subset.

## Spec gaps

DOC-SPEC 16 lists "the full syntax of `matching` patterns" as open. Choices (decision IV-8d, new),
each with one spelling per pattern (INV-8):

1. **Literals outside a class**: any scalar except `\ . [ ] ( ) | * + ? { } ^ $`, written as itself.
   Those fourteen are written `\` + the character. `-` is an ordinary character and `\-` outside a
   class is E0702. Any other `\x` (`\d`, `\w`, `\b`, `\1`, `\p`, `\-`) is E0702 naming `\x`; this
   covers backreferences. A trailing lone `\` is E0702 naming `\`.
2. **Classes**: `[...]` of scalars and `a-z` ranges, `[^...]` negated; `.` is any scalar. Inside a
   class only `\ ] [ - ^` are special and are always written escaped (`\]`, `\[`, `\-`, `\^`, `\\`),
   apart from the leading `^` that negates. Every other character (`. * | ( $` …) is written as
   itself; escaping it is E0702. An unescaped `[` in a class (`[[:digit:]]`) is E0702 naming `[`; a
   `-` that is not between two scalars, an unescaped `^` after the first place, an empty `[]` or
   `[^]`, a reversed range `[z-a]`, and an unclosed `[ab` are E0702.
3. **Groups**: `( )` only, and not empty. `(?=`, `(?!`, `(?<=`, `(?<!`, `(?:` are E0702 naming that
   opener; any other `(?` names `(?`. `()`, an unbalanced `(` or `)` are E0702.
4. **Alternation**: `a|b`; an empty side (`a|`, `|a`, `(|a)`) is E0702 (one spelling: `a?`).
5. **Quantifiers**: `*`, `+`, `?`, `{m}`, `{m,n}` with `m <= n`, decimal, no spaces, no leading zeros (`{01}` is E0702). A quantifier on a
   quantifier (`*?`, `++`, `a{2}*`) is E0702 naming the pair; so is one with nothing before it
   (`*a`), `{m,}`, `{,n}`, `{x}`, and an unclosed `{`. `{0,1}` and `{m,m}` stay accepted until #375.
6. **Anchors**: `^` and `$` outside a class are E0702 ("a pattern already matches the whole text").
7. **Malformed patterns** are E0702: a pattern that does not parse is outside the subset.
8. **Size**: over 10 000 compiled instructions is E0702 (interim, #375).
9. Matching is over Unicode scalars, case-sensitive; `.` and negated classes include newlines. The
   empty pattern `""` matches only the empty text. A `"""` block literal is a plain literal here.
10. **Literal** (IV-10 extended): at a `matching` level, a string literal with no placeholder, plain
   or block, is proved by running the pattern over its decoded text.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/0047-matching-literals | accepts | every construct of the subset, each escape in and out of a class, `[\]a]`, `[a\-]`, `a{1000}`, `""`, a `"""` literal; literals at let, argument, return, field; chains over `matching` |
| check/1139-matching-literal-mismatch | rejects | E0700 for a non-matching literal (prefix, suffix, each construct), a non-literal (with `.of` fix), a chain whose inner pattern fails |
| check/1153-matching-pattern-subset | rejects | E0702 per construct in Spec gaps 1-8, one E0702 for `"^\\d"`; `"\d+"` gives E0004 only; uses, `.of` and a refinement over a bad type report nothing |
| test/0056-matching-of | accepts | `R.of` `Some`/`None` at run time: alternation, counted repeat, negated class, non-ASCII scalars, `Sku len 5..=5`, two patterns in a chain |
| check/1370-refinement-not-proved | rejects (updated) | the `Sku` literal site changes to a non-matching literal |
| test/1009-json-failures | (updated) | `decode<Sku>` accepts a match and fails on a non-match |

## Departures in the build

- The parser uses an explicit frame stack over a flat arena, not recursion: no depth limit.
- Program size is computed before expansion; a body under `{0}` is not compiled.
- `Level::Matching` in `interval.rs` holds `{patterns, low, high}` directly; the shared literal
  decoder is `lower::plain_string`.
- E0700 for a pattern failure names the level that owns the pattern and its text (IV-8g).
- Added cases: `check/1154-matching-len-literal`, `check/1205-matching-pattern-lexer-escape`.

## Review

- spec-reviewer (design, draft 1): fix-then-ship — BLOCKER (INV-8 spellings) and 6 MAJOR addressed in
  this revision; quantifier spellings and the size limit sent to ruling #375.
- spec-reviewer (review, 345e3db1): fix-then-ship — 4 MAJOR fixed in 9f56e625 and a396a96c (records, `Int matching`
  as IV-8i, conformance coverage); INV-8 scope for patterns added to ruling #375; 1 MINOR fixed (size error names
  the repeat), 1 MINOR pre-existing deferred (#388)
- rust-reviewer (review, 345e3db1): fix-then-ship — BLOCKER (class ranges cloned per repeat) and 2 MAJOR fixed in
  9f56e625; 2 MINOR fixed (dead fields, per-call re-parse); 1 MINOR deferred (#387)
- ruling #375 applied after review: `{0,1}`, `{1,1}`, `{m,m}` are E0702; size is a 10 000-atom spec rule counted before compiling (IV-8e)
