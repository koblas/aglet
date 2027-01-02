# Diagnostic names: mapping from numeric codes

The map from aglet's old numeric diagnostic codes (E0240 and so on) to the structured names the
toolchain prints, under DOC-SPEC 14 "Diagnostic names" (decision D-45). The user approved the
mapping as is on 2026-12-08 (phase 1), and phase 2 applied it: the registry
(`crates/agl-syntax/src/codes.rs`) holds names only, and nothing prints a number.

- Spec: "Language specification" tab at rev 541. The inventory was taken at `main` 6bd30123.
- Check every name with `python3 .claude/scripts/check-diag-names.py`. It reads the table below and
  fails when a registered name has no row or a row's name is not registered. The registry's own
  unit test checks every name's shape (`codes::well_formed`).
- "In spec?" is judged per old code: `yes` when DOC-SPEC 14 assigns the code (the range table or
  the foreign-idiom table), `no` for the codes the registry marked `provisional`. A split row
  inherits its code's answer.
- "Emitted from" lists `crate/path:function` for every place that builds the diagnostic. Places
  that only compare a diagnostic's name are listed under "Sites that match on a code".
- The spec doc still cites numbers as references between its sections; so do design notes,
  `docs/decisions.md` and comments in code and cases. Use this table to read them.

## Phase 2 corrections

Applying the mapping and reviewing it showed some rows of phase 1 to be wrong or too coarse. The table below has them fixed.

- `impls.rs:misplaced` builds the "`impl` outside the interface's or the type's module" message, so
  it emits `type-impl-misplaced`, not `type-impl-duplicate`.
- `refine_decl.rs:unknown_names` and `test_fns.rs:benches` only compare a code. They are listed
  as matching sites, and match `name-value-unknown` or `name-type-unknown`, and
  `test-type-forbidden`.
- `manifest.rs:read_package` also reports a missing `[package] name`; it now does so as
  `package-name-missing`, as `read` does.
- In `member.rs` the name now follows the branch, not the function. In `value_member` a constant
  reached through a value is `call-function-receiver-forbidden` and a method used as a value is
  `name-method-value-forbidden`. In `iface_member_value` an unknown interface method is
  `name-member-unknown`, a method used as a value is `name-method-value-forbidden`, and
  `I.f` without a type is `call-method-receiver-missing`. `path_error` (a method reached through
  a type or an interface) is `call-method-receiver-missing`, except `deeper_path_member`, which
  stays `name-member-unknown`. `union_lacks` gives `call-union-signature-mismatch` when the
  method takes `Self` beyond its receiver, and `call-union-method-missing` when a member lacks
  the interface.

## Counts

| | |
| --- | --- |
| Codes in the registry (`crates/agl-syntax/src/codes.rs`) | 149 (E0923 and E0924 are not in the spec yet, ruling #554) |
| Codes in the spec but not implemented | 2 (E0920, E0922) |
| Codes mapped | 150 (E0232 is gone with its one name, #967) |
| Rows (causes) | 272 (two added by #601, filed under E0050 and E0200; three by #635, under E0010; four attribute names added and two retired by #634, below; `name-type-deprecated` split from E0170 by #643, with no old code; `type-operator-not-pure` added by #837 and `contract-trap-forbidden` by #938, with no old code; four added and five retired by #967, below; the two of a stale look at a `Locked` added by #1089) |
| Distinct names | 271 (`test-call-forbidden` covers a cause that E0197 and E0802 both report) |
| Names in the registry | 268 (the 3 for the two unimplemented codes are not registered) |
| Codes split | 42, into 149 names |
| Codes kept whole | 107 |

Retired by #634 (attributes, D-56, D-57): `name-deprecated-replacement-invalid` (the replacement
path is gone; the body is the migration) and `syntax-deprecated-clause-duplicate` (a repeated
attribute is `syntax-attribute-forbidden`). The four attribute names have no old code (`—`).

Retired by #967 (no `impl` blocks): `type-impl-pub-forbidden`, `type-impl-member-unknown`,
`type-impl-law-forbidden`, `type-associated-function-ambiguous` and `name-interface-private`. No
program can reach them: an `impl` line has no members, and a type has one item of each name. The
same change added `syntax-impl-block-forbidden`, `type-method-misplaced`, `type-method-duplicate`
and `type-impl-member-private`, with no old code.

## For decision

### Causes that the rule cannot name cleanly

Approved as is; kept here as the open questions for DOC-SPEC 16. None was forced past the rule.
These are the ones where keeping to the shape cost clarity.

1. **Size and depth limits.** "Too large" and "too deep" need two words for the problem, which the
   four-word rule does not allow with a one-word subject. Used instead: `lex-source-oversized`
   (E0009), `syntax-nesting-excessive` (E0059), `match-coverage-uncheckable` (E0107, a match too
   large to check), `type-refinement-chain-excessive` and `type-refinement-base-oversized` (E0254).
2. **"Out of range"** (E0201) needs three words. Used `type-literal-unrepresentable`.
3. **"May be zero"** (E0710). `contract-divisor-zero` drops the "may"; the proof is what fails, the
   divisor need not be zero.
4. **Use after a move** (E0501). `resource-value-consumed` names the state, not the use.
   `resource-loan-consumed` (E0503) has the same weakness.
5. **E0050, the parser's no-progress guard** (`syntax-parser-stalled`) is an internal failure, not
   a mistake in the source. It may not want a user-facing name at all.
6. **E0263, a constant that reaches foreign code**, has no good subject: `type-constant-foreign-forbidden`.
7. **The checker's conversion causes under E0010**: the spec calls them "not canonical", but
   `format-literal-conversion-not-canonical` would be five words. Used `redundant` for both
   conversion rows so they read alike.

### Area list and problem vocabulary

- **`foreign` means two things.** The FFI diagnostics (E0900 to E0902, and E0263 by its subject)
  share the area with the foreign-idiom exception, whose names have no area-subject-problem
  order. `foreign-grant-missing` and `foreign-symbol-invalid` follow the normal rule, but the shape
  alone cannot say which kind a `foreign-*` name is: the validator tells them apart by the old
  code. A separate area for idioms (or for FFI) would make the name self-describing.
- **No area for mutation** (E0400, E0410): placed under `name` (`name-binding-immutable`,
  `name-temporary-immutable`) and `call` (`call-arguments-overlapping`).
- **No area for constants** (E0260 to E0263): placed under `type`.
- **No area for deprecation** (E0170, E0171) or module layout (E0150): placed under `name`.
- **No area for build modes** (E0340 `todo` in a release build): placed under `call`.
- **Problem words outside the vocabulary.** The validator lists them with counts. The ones that
  recur, and might earn a place: `unknown` (an unresolved name; `missing` reads as "you forgot
  it"), `private`, `misplaced`, `redundant`, `refutable`, `immutable`, `overlapping`,
  `deprecated`.
- **Negating a noun.** The spec's example negates an adjective (`not-exhaustive`). Several names
  here do the same (`not-closed`, `not-canonical`, `not-pure`, `not-satisfied`, `not-proved`,
  `not-callable`, `not-iterable`, `not-defined`, `not-diverging`, `not-finished`, `not-plain`,
  `not-escaped`, `not-multiline`). None negates a noun; `type-interface-mismatch` was used rather
  than `not-interface`.

### Splits and merges I was unsure of

- **E0050** split twelve ways by distinct message. The two `=>` messages (`else =>` in an `if`, a
  missing arm expression) stay under the generic `syntax-token-unexpected`.
- **E0200** split into families: value mismatch; type-argument count on a type and at a call;
  call arguments; mode markers; not callable; operator not defined; union misuse (two); not
  iterable; and eight pattern-shape causes under `match`. Within `type-value-mismatch`, "`return`
  needs a value", "`if` without `else` used as a value" and `old` forms stay together.
- **E0199** split ten ways. `name-member-unknown` still covers modules, types, interfaces, type
  parameters, unions and a variant written through its type. The union case ("a union has only
  the methods all its members implement") is close to E0351's `call-union-method-missing`.
- **E0197** split eight ways; its "call to a test" cause merges with E0802's into
  `test-call-forbidden` (the spec gives E0802 "any use of one").
- **E0240** kept whole across bounds, `main`'s error type, `f` placeholders and interface paths:
  one mistake (the type lacks the interface) in four places.
- **E0422 and E0440** kept whole across the places a value is stored. E0422's call on a wrapped
  resource is split out (`resource-wrapped-call-forbidden`).
- **E0500** kept whole, including "taking apart a value that declares `requires`".
- **E0160** split: an import of an item (`import-item-forbidden`) is apart from shadowing, which
  merges bindings, type parameters and an alias that equals an item.
- **E0210**: the spec's example `call-type-argument-missing` is placed on "type argument of a call
  cannot be inferred". It could instead belong to a call that gives too few type arguments (here
  `call-type-argument-mismatch`).
- **E0231**: an `impl` on a refinement whose base already has it merges into `type-impl-duplicate`.
- **E0251** kept whole for generic types and generic functions.
- **E0230**: a `let` where the interface declares a function merges into
  `type-impl-signature-mismatch`.
- **E0003, E0007, E0019, E0018**: E0003's three messages stay together; E0007's not-closed case and
  E0019's non-canonical spelling and E0018's byte order mark and single quotes are split out.
- **E0054** "missing or not first" stays one name, `syntax-module-line-missing`.
- **E0063** split four ways (repeated, unused, redundant on a jump, unknown).
- **E0920** split into missing and stale lock file.

## Spec and implementation

- **In the registry, not assigned by the spec** (all marked `provisional`): E0009, E0014, E0015,
  E0016, E0017, E0018, E0019, E0049, E0050, E0051, E0052, E0053, E0054, E0056, E0057, E0058, E0059,
  E0060.
- **In the spec, not implemented**: E0920 (lock file missing or out of date), E0922 (package does
  not match its hash). They have rows with no emission site.
- **E0830 is not a checker diagnostic.** `agl-interp/src/forall.rs:contract` writes its name into
  the text of a failing test's report.
- **CLI errors have no code.** `agl` prints errors such as `agl: … not a package (no agl.toml)`,
  `agl: unknown revision`, `agl: no diagnostic … is defined yet` and the internal-error lines
  (`crates/agl/src/main.rs`, through `errln!`) as plain text with no code. The spec's naming rule
  does not seem to cover them, so they have no rows.
- **New diagnostics** get a name, not a number: add the registry entry and a row here. Of wave
  18's E0923 and E0924 (ruling #554), step 2a of #556 built three names (rows in the mapping);
  the one below waits for step 3, which loads git packages.

## Proposed names for codes not yet built

Ruling #554 (decisions LK-23, LK-25). E0924 covers three causes, so it takes three names.

| Old code | Cause | Proposed name |
| --- | --- | --- |
| E0924 | a path dependency inside a git package (not in 0.1) | `package-path-dependency-forbidden` |

## Sites that match on a code

These compare `d.code` (to suppress, deduplicate or index), and emit nothing. Where the old code
split, each now matches every name the code became, through the groups in `codes.rs`
(`TYPE_MISMATCH`, `NOT_VISIBLE`, `UNRESOLVED`, `UNEXPECTED_TOKEN`, `IMPL_MISMATCH`, and
`NAME_AND_TYPE` for the old E0100 to E0299 range) or an explicit list; a check of the old E0010
matches the `format-` prefix.

- E0004: `agl-syntax/src/lib.rs:parse_root`
- E0005: `agl-syntax/src/lib.rs:parse_root`
- E0010: `agl-check/src/doc_examples.rs:fold`, `agl-check/src/types/consts.rs:check`, `agl-check/src/types/refine_decl.rs:check`, `agl-check/src/types/infer.rs:synth`, `agl-check/src/types/infer/bound_types.rs:type_bounds`
- E0015: `agl-syntax/src/lib.rs:parse_root`
- E0042: `agl-syntax/src/lib.rs:parse_root`
- E0050: `agl-syntax/src/parser/exprs.rs:placeholder`
- E0051: `agl-syntax/src/parser/exprs.rs:placeholder`
- E0053: `agl-syntax/src/parser/mod.rs:comma_held_at_end`
- E0161: `agl-check/src/types/mod.rs:check_unit`, `agl-check/src/types/infer/linear.rs:linearity`
- E0197: `agl-check/src/types/infer/diag_index.rs:sync`, `agl-check/src/types/infer/interval.rs:sites`, `agl-check/src/types/infer/interval.rs:requires`
- E0199: `agl-check/src/types/refine_decl.rs:unknown_names`, `agl-check/src/types/infer/member.rs:resolve_iface`
- E0200: `agl-check/src/types/infer.rs:missing_return`, `agl-check/src/types/infer.rs:leaf_type`, `agl-check/src/types/infer.rs:report_untyped_lits`, `agl-check/src/types/infer/diag_index.rs:sync`
- E0230: `agl-check/src/types/impls.rs:law_data`
- E0330: `agl-check/src/types/infer/linear.rs:linearity`
- E0400: `agl-check/src/types/mod.rs:check_unit`
- E0700: `agl-check/src/types/infer/interval.rs:sites`, `agl-check/src/types/infer/interval.rs:requires`
- E0710: `agl-check/src/types/infer/interval.rs:requires`
- E0800: `agl-check/src/test_fns.rs:benches`, `agl-check/src/types/infer/capture.rs:written_second_class`

## Mapping

| Old code | Cause | Proposed name | Emitted from | In spec? |
| --- | --- | --- | --- | --- |
| E0001 | tab or carriage return in source | `lex-whitespace-forbidden` | `agl-syntax/src/lexer.rs:report_format` | yes |
| E0002 | identifier does not have the shape its kind needs | `lex-identifier-invalid` | `agl-syntax/src/lexer.rs:bad_identifier` | yes |
| E0003 | letter directly after a number literal (octal prefix, unit suffix, other) | `lex-number-suffix-invalid` | `agl-syntax/src/lexer.rs:letter_after` | yes |
| E0004 | unknown or malformed escape in a string literal | `lex-escape-invalid` | `agl-syntax/src/lexer.rs:lex_escape`, `agl-syntax/src/lexer.rs:lex_unicode_escape` | yes |
| E0004 | bare `}` in an `f` literal (must be written `\}`) | `lex-brace-not-escaped` | `agl-syntax/src/lexer.rs:string_char` | yes |
| E0005 | line break inside a one-line string literal | `lex-string-not-closed` | `agl-syntax/src/lexer.rs:line_broken` | yes |
| E0006 | `f` literal with no placeholder | `lex-placeholder-missing` | `agl-syntax/src/lexer.rs:no_placeholder` | yes |
| E0007 | placeholder holds something other than one simple expression | `lex-placeholder-invalid` | `agl-syntax/src/lexer.rs:placeholder`, `agl-syntax/src/parser/exprs.rs:placeholder` | yes |
| E0007 | placeholder not closed on its line | `lex-placeholder-not-closed` | `agl-syntax/src/lexer.rs:broken_placeholder` | yes |
| E0008 | block string's closing delimiter not on the last content line | `lex-closing-delimiter-misplaced` | `agl-syntax/src/lexer.rs:lex_block` | yes |
| E0009 | source file too large | `lex-source-oversized` | `agl-syntax/src/lexer.rs:too_large` | no |
| E0014 | unknown string literal prefix | `lex-literal-prefix-invalid` | `agl-syntax/src/lexer.rs:lex_word` | no |
| E0015 | block string not closed | `lex-block-not-closed` | `agl-syntax/src/lexer.rs:lex_block` | no |
| E0016 | block string's opening delimiter does not end its line | `lex-opening-delimiter-misplaced` | `agl-syntax/src/lexer.rs:lex_block` | no |
| E0016 | block string written on one line | `lex-block-not-multiline` | `agl-syntax/src/lexer.rs:lex_block` | no |
| E0017 | source is not valid UTF-8 | `lex-encoding-invalid` | `agl-syntax/src/lib.rs:load_source` | no |
| E0018 | characters that begin no token | `lex-character-invalid` | `agl-syntax/src/lexer.rs:lex_unexpected` | no |
| E0018 | byte order mark at the start of the source | `lex-bom-forbidden` | `agl-syntax/src/lexer.rs:lex_code` | no |
| E0018 | single quotes around no character or several | `lex-single-quote-forbidden` | `agl-syntax/src/lexer.rs:quoted_text` | yes |
| — | character literal not closed after its character | `lex-char-not-closed` | `agl-syntax/src/lexer.rs:lex_single_quoted` | yes |
| E0019 | malformed number literal (missing digits, digit outside radix) | `lex-number-invalid` | `agl-syntax/src/lexer.rs:lex_number`, `agl-syntax/src/lexer.rs:lex_radix` | no |
| E0019 | number literal spelled in a non-canonical way | `lex-number-not-canonical` | `agl-syntax/src/lexer.rs:check_canonical` | no |
| E0010 | file differs from the canonical form `agl fmt` prints | `format-file-not-canonical` | `agl-syntax/src/fmt/check.rs:check_file` | yes |
| E0010 | conversion to the type the value already has | `format-conversion-redundant` | `agl-check/src/types/infer/convert.rs:same_type_conversion` | yes |
| E0010 | conversion of a literal (type belongs on the binding) | `format-literal-conversion-redundant` | `agl-check/src/types/infer/convert.rs:literal_conversion` | yes |
| E0010 | `while true` instead of `for` | `format-loop-condition-redundant` | `agl-check/src/types/infer/rewrite.rs:loop_condition` | yes |
| E0010 | body that is only `return e` | `format-return-redundant` | `agl-check/src/types/infer/rewrite.rs:lone_return` | yes |
| E0010 | negated `Option` or `Result` test | `format-negated-test-redundant` | `agl-check/src/types/infer/rewrite.rs:negated_test` | yes |
| — | item taken out of a collection, changed and put back | `format-element-copy-redundant` | `agl-check/src/types/infer/element_copy.rs:element_copies` | yes |
| E0020 | `try`, `catch`, `throw` | `foreign-try-catch` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify`, `agl-check/src/scope.rs:use_name (IDIOMS)` | yes |
| E0021 | `null`, `nil`, `undefined` | `foreign-null-value` | `agl-check/src/scope.rs:use_name (IDIOMS)` | yes |
| E0022 | `x += 1`, `x++` | `foreign-compound-assignment` | `agl-syntax/src/lexer.rs:compound` | yes |
| E0023 | C-style `for (i = 0; ...)`, `range(n)` | `foreign-c-for-loop` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify`, `agl-check/src/scope.rs:use_name (IDIOMS)` | yes |
| E0024 | `let mut x` | `foreign-let-mut` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:idiom_at`, `agl-syntax/src/parser/idioms.rs:classify` | yes |
| E0025 | `class`, `this`, `extends` | `foreign-class-inheritance` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify`, `agl-check/src/scope.rs:use_name (IDIOMS)` | yes |
| E0026 | ternary `c ? a : b` | `foreign-ternary-operator` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify` | yes |
| E0027 | `async`, `await` | `foreign-async-await` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify`, `agl-check/src/scope.rs:use_name (IDIOMS)` | yes |
| E0028 | `.unwrap()`, `.expect(...)` | `foreign-unwrap-call` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-check/src/types/infer/member.rs:no_member (METHOD_IDIOMS)` | yes |
| E0029 | `print(...)`, `println!`, `console.log` | `foreign-print-call` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify`, `agl-check/src/scope.rs:use_name (IDIOMS)` | yes |
| E0030 | `from x import y`, `use x::*` | `foreign-from-import` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify` | yes |
| E0031 | `;` at the end of a statement | `foreign-statement-semicolon` | `agl-syntax/src/parser/recover.rs:semicolon` | yes |
| E0032 | indexing `xs[i]` | `foreign-bracket-index` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify` | yes |
| E0033 | `switch`, `case` | `foreign-switch-case` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify` | yes |
| E0034 | `new Foo(...)` | `foreign-new-operator` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify` | yes |
| E0035 | `x => ...`, `\|x\| ...`, `lambda x:` | `foreign-arrow-lambda` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify` | yes |
| E0036 | `func`, `def`, `function` | `foreign-function-keyword` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify` | yes |
| E0037 | `&x`, `*p`, `&mut x` | `foreign-reference-pointer` | `agl-syntax/src/lexer.rs:lex_punct`, `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify` | yes |
| E0038 | `"a" + b` string concatenation | `foreign-string-plus` | `agl-syntax/src/parser/idioms.rs:string_operator`, `agl-check/src/types/infer.rs:string_operator` | yes |
| E0039 | `if let Some(x) = e` | `foreign-if-let` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify` | yes |
| E0040 | `.iter()`, `.collect()`, `.take(n)` | `foreign-iterator-method` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify`, `agl-check/src/types/infer/member.rs:no_member (METHOD_IDIOMS)` | yes |
| E0041 | `yield` | `foreign-yield-statement` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify`, `agl-check/src/scope.rs:use_name (IDIOMS)` | yes |
| E0042 | `${x}`, `\(x)`, `format!`, `%` formatting, backtick strings | `foreign-interpolation-syntax` | `agl-syntax/src/lexer.rs:lex_backtick`, `agl-syntax/src/lexer.rs:string_char`, `agl-syntax/src/lexer.rs:lex_escape`, `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify`, `agl-syntax/src/parser/idioms.rs:string_operator`, `agl-check/src/types/infer.rs:string_operator` | yes |
| E0043 | foreign test forms (`test name {}`, `#[test]`, `assert_eq!`, ...) | `foreign-test-form` | `agl-syntax/src/lexer.rs:lex_code`, `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify`, `agl-check/src/scope.rs:use_name (IDIOMS)` | yes |
| E0044 | `loop { }`, `while (true)`, `for (;;)` | `foreign-endless-loop` | `agl-syntax/src/parser/idioms.rs:advice`, `agl-syntax/src/parser/idioms.rs:classify`, `agl-syntax/src/parser/stmts.rs:paren_true` | yes |
| E0049 | block comment `/* */` | `foreign-block-comment` | `agl-syntax/src/lexer.rs:lex_block_comment` | no |
| E0050 | token that does not fit the grammar (generic expected/found) | `syntax-token-unexpected` | `agl-syntax/src/parser/mod.rs:error`, `agl-syntax/src/parser/exprs.rs:if_expr`, `agl-syntax/src/parser/exprs.rs:missing_arm_expr` | no |
| E0050 | parser made no progress (internal guard) | `syntax-parser-stalled` | `agl-syntax/src/parser/mod.rs:parse` | no |
| E0050 | `..` in a constructor pattern not last, or with no field before it | `syntax-rest-pattern-misplaced` | `agl-syntax/src/parser/patterns.rs:ctor_pat` | no |
| E0050 | tuple pattern or expression with one element | `syntax-tuple-element-missing` | `agl-syntax/src/parser/patterns.rs:tuple_pat`, `agl-syntax/src/parser/exprs.rs:one_tuple` | no |
| — | attribute on a declaration its table does not name, on no declaration, or repeated | `syntax-attribute-forbidden` | `agl-syntax/src/attrs.rs:attribute` | yes |
| — | `deprecated use`, `noalloc` or `budget(...)` written in its old clause form | `syntax-attribute-spelling-stale` | `agl-syntax/src/attrs.rs:stale_budget`, `agl-syntax/src/attrs.rs:stale_clause` | yes |
| E0050 | `>=` closing type arguments without a space | `syntax-closing-angle-ambiguous` | `agl-syntax/src/parser/mod.rs:split_ge` | no |
| E0050 | range used as a value | `syntax-range-value-forbidden` | `agl-syntax/src/parser/mod.rs:error` | no |
| E0050 | literal that must be plain embeds values | `syntax-literal-not-plain` | `agl-syntax/src/parser/exprs.rs:plain_string` | no |
| E0050 | `select` `else` arm not last, or repeated | `syntax-select-else-misplaced` | `agl-syntax/src/parser/exprs.rs:else_not_last` | no |
| E0050 | `f` prefix separated from its quote | `syntax-string-prefix-detached` | `agl-syntax/src/parser/idioms.rs:spaced_prefix` | no |
| E0050 | `guard let Ok(...)` with no error name after `else` | `syntax-guard-error-missing` | `agl-syntax/src/parser/stmts.rs:guard_stmt` | no |
| E0050 | `guard let Some(...)` names an error after `else` | `syntax-guard-error-forbidden` | `agl-syntax/src/parser/stmts.rs:guard_stmt` | no |
| E0051 | delimiter never closed | `syntax-delimiter-not-closed` | `agl-syntax/src/parser/mod.rs:report_swallowed`, `agl-syntax/src/parser/mod.rs:unclosed` | no |
| E0052 | chained comparison `a < b < c` | `syntax-comparison-chain-forbidden` | `agl-syntax/src/parser/exprs.rs:chained` | no |
| E0053 | match arm missing its `,` | `syntax-arm-comma-missing` | `agl-syntax/src/parser/exprs.rs:missing_comma` | no |
| E0054 | `module` line missing or not first | `syntax-module-line-missing` | `agl-syntax/src/parser/items.rs:missing_module` | no |
| — | `impl` with a block, or with no interface | `syntax-impl-block-forbidden` | `agl-syntax/src/parser/items.rs:impl_decl` | no |
| E0056 | type alias declaration | `syntax-type-alias-forbidden` | `agl-syntax/src/parser/items.rs:alias` | no |
| E0057 | assignment to something that is not a place | `syntax-assignment-target-invalid` | `agl-syntax/src/parser/stmts.rs:expr_stmt` | no |
| E0058 | range without both bounds | `syntax-range-bound-missing` | `agl-syntax/src/parser/stmts.rs:missing_bound`, `agl-syntax/src/parser/stmts.rs:refinement_bound_missing` | no |
| — | bare `..` between two bounds (#601, named by DOC-SPEC 14) | `syntax-range-end-ambiguous` | `agl-syntax/src/parser/stmts.rs:end_ambiguous` | yes |
| E0059 | nesting deeper than 256 levels | `syntax-nesting-excessive` | `agl-syntax/src/parser/region.rs:too_deep` | no |
| E0060 | doc comment with nothing to document | `syntax-doc-comment-unused` | `agl-syntax/src/parser/recover.rs:stray_docs` | no |
| E0061 | `break` or `continue` outside a loop | `syntax-enclosing-loop-missing` | `agl-syntax/src/parser/exprs.rs:stray_jump` | yes |
| E0062 | `break` or `continue` that needs a label | `syntax-loop-label-missing` | `agl-syntax/src/parser/labels.rs:needs_label` | yes |
| E0063 | label repeats the label of an enclosing loop | `syntax-loop-label-duplicate` | `agl-syntax/src/parser/labels.rs:loop_label` | yes |
| E0063 | label that no jump needs | `syntax-loop-label-unused` | `agl-syntax/src/parser/labels.rs:loop_label` | yes |
| E0063 | jump names a label where the bare form is required | `syntax-jump-label-redundant` | `agl-syntax/src/parser/labels.rs:loop_label` | yes |
| E0063 | jump names a label that labels no enclosing loop | `syntax-jump-label-unknown` | `agl-syntax/src/parser/labels.rs:unknown_name` | yes |
| E0107 | `match` does not cover every value | `match-arms-not-exhaustive` | `agl-check/src/types/infer/exhaust.rs:not_exhaustive` | yes |
| E0107 | `match` too large to check for exhaustiveness | `match-coverage-uncheckable` | `agl-check/src/types/infer/exhaust.rs:too_complex` | yes |
| E0108 | `match` arm never reached | `match-arm-unreachable` | `agl-check/src/types/infer/exhaust.rs:unreachable` | yes |
| E0109 | refutable pattern in a `let`, a `for` or a parameter | `match-binding-pattern-refutable` | `agl-check/src/types/infer/pattern.rs:refutable_binding` | yes |
| E0110 | `while let` pattern is not `Some(p)` | `match-loop-pattern-invalid` | `agl-check/src/types/infer/pattern.rs:loop_pattern` | yes |
| E0110 | pattern inside `while let Some(...)` is refutable | `match-loop-pattern-refutable` | `agl-check/src/types/infer/pattern.rs:loop_pattern` | yes |
| E0111 | `guard let` pattern is not `Some` or `Ok` | `match-guard-pattern-invalid` | `agl-syntax/src/parser/stmts.rs:guard_stmt` | yes |
| E0111 | pattern inside a `guard let` wrapper is refutable | `match-guard-pattern-refutable` | `agl-check/src/types/infer/pattern.rs:refutable_guard` | yes |
| E0112 | `guard` `else` block can fall through | `match-guard-not-diverging` | `agl-check/src/types/infer.rs:guard_else` | yes |
| E0200 | pattern cannot match a value of the scrutinee's type | `match-pattern-mismatch` | `agl-check/src/types/infer.rs:pattern_mismatch`, `agl-check/src/types/infer.rs:ctor_pattern` | yes |
| E0200 | constructor pattern has the wrong number of sub-patterns | `match-field-count-mismatch` | `agl-check/src/types/infer/pattern.rs:sub_patterns`, `agl-check/src/types/infer/pattern.rs:one_field` | yes |
| E0200 | sub-pattern labeled where positional is needed, or the reverse | `match-field-form-invalid` | `agl-check/src/types/infer/pattern.rs:one_field`, `agl-check/src/types/infer/pattern.rs:field_patterns` | yes |
| E0200 | pattern names a field the variant does not have | `match-field-unknown` | `agl-check/src/types/infer/pattern.rs:field_patterns` | yes |
| E0200 | pattern names a field twice | `match-field-duplicate` | `agl-check/src/types/infer/pattern.rs:field_patterns` | yes |
| E0200 | pattern fields out of declaration order | `match-field-order-invalid` | `agl-check/src/types/infer/pattern.rs:field_patterns` | yes |
| E0200 | pattern omits fields without `..` | `match-field-missing` | `agl-check/src/types/infer/pattern.rs:field_patterns` | yes |
| E0200 | `..` in a pattern that already names every field | `match-rest-unused` | `agl-check/src/types/infer/pattern.rs:field_patterns` | yes |
| E0150 | `module` line does not match the file's directory | `name-module-line-mismatch` | `agl-check/src/modules.rs:check_module_line` | yes |
| E0150 | directory under src/ is not a module name | `name-module-directory-invalid` | `agl-check/src/modules.rs:check_module_line` | yes |
| E0150 | `src/spec/` directory holds modules | `name-spec-directory-forbidden` | `agl-check/src/modules.rs:reserved_dir` | yes |
| E0152 | variant name used twice in one module | `name-variant-duplicate` | `agl-check/src/items.rs:duplicate` | yes |
| E0153 | module imported twice in one file | `import-module-duplicate` | `agl-check/src/imports.rs:resolve` | yes |
| E0153 | import binds a qualifier already bound, by another import or by a module item (ruling #618) | `import-qualifier-duplicate` | `agl-check/src/imports.rs:resolve` | yes |
| E0154 | import cycle | `import-cycle-forbidden` | `agl-check/src/imports.rs:report_cycles` | yes |
| E0155 | dotted qualifier at a use | `name-qualifier-invalid` | `agl-syntax/src/parser/types.rs:qualifier`, `agl-check/src/scope.rs:dotted_qualifier` | yes |
| E0157 | dependency handle declared twice | `package-handle-duplicate` | `agl-check/src/manifest.rs:read_dependencies` | yes |
| E0157 | dependency handle reserved or malformed | `package-handle-invalid` | `agl-check/src/manifest.rs:read_dependencies` | yes |
| E0158 | alias on an import that does not clash | `import-alias-redundant` | `agl-check/src/imports.rs:finish` | yes |
| E0159 | one alias names two modules | `import-alias-ambiguous` | `agl-check/src/imports.rs:report_second_aliases` | yes |
| E0159 | one module imported under two aliases | `import-alias-duplicate` | `agl-check/src/imports.rs:report_second_aliases` | yes |
| E0160 | import path names an item, not a module | `import-item-forbidden` | `agl-check/src/imports.rs:resolve` | yes |
| E0160 | name rebound in the same block, name bound twice in one pattern or parameter list, type parameter reusing a type or prelude name | `name-shadowing-forbidden` | `agl-check/src/scope.rs:activate`, `agl-check/src/scope.rs:signature_repeats`, `agl-check/src/scope.rs:type_param_clash` | yes |
| E0161 | binding never used | `name-binding-unused` | `agl-check/src/scope.rs:pop_scope` | yes |
| — | change to a `var` that nothing reads | `name-change-unused` | `agl-check/src/types/infer/unread.rs:report_unread` | yes |
| E0162 | import never used | `import-name-unused` | `agl-check/src/imports.rs:finish` | yes |
| E0163 | `{name}` in a plain string literal | `name-plain-placeholder-forbidden` | `agl-check/src/scope.rs:plain_literal` | yes |
| E0170 | use of a deprecated function or method | `name-function-deprecated` | `agl-check/src/scope.rs:deprecated_use`, `agl-check/src/types/infer/member.rs:deprecated_method` | yes |
| — | use of a deprecated type | `name-type-deprecated` | `agl-check/src/scope.rs:deprecated_type` | yes |
| — | attribute name not in the attribute table | `name-attribute-unknown` | `agl-syntax/src/attrs.rs:attribute` | yes |
| E0171 | method an `impl` line relies on marked deprecated | `name-impl-deprecation-forbidden` | `agl-check/src/deprecate.rs:build` | yes |
| E0194 | `self` outside the first parameter of a method | `name-self-misplaced` | `agl-check/src/types/receivers.rs:misplaced_self` | yes |
| E0195 | root `pub fn main` has the wrong signature | `type-main-signature-invalid` | `agl-check/src/types/kinds.rs:main_shape` | yes |
| E0196 | item declared twice in a module | `name-item-duplicate` | `agl-check/src/items.rs:duplicate` | yes |
| E0196 | item named after a prelude name | `name-prelude-redefinition-forbidden` | `agl-check/src/items.rs:try_add` | yes |
| E0196 | interface named twice in one type parameter's bounds | `type-bound-duplicate` | `agl-check/src/types/kinds.rs:type_bounds` | yes |
| E0196 | member repeated in a union type | `type-union-member-duplicate` | `agl-check/src/types/kinds.rs:union_type` | yes |
| E0197 | member of another module that it does not export | `name-member-private` | `agl-check/src/scope.rs:member`, `agl-check/src/types/infer/member.rs:private_member` | yes |
| E0197 | constructor another module does not export (private or `pub opaque` type, std type without one) | `name-constructor-private` | `agl-check/src/scope.rs:opaque_of`, `agl-check/src/scope.rs:member` | yes |
| E0197 | private type shown by a `pub` signature | `name-private-type-exposed` | `agl-check/src/types/exposed.rs:name` | yes |
| E0197 | fields of a `pub opaque` type read outside its module | `name-opaque-fields-private` | `agl-check/src/types/infer/member.rs:value_member` | yes |
| E0197 | value of a `pub opaque` type made outside its module | `type-opaque-construction-forbidden` | `agl-check/src/types/infer.rs:join_opaque`, `agl-check/src/types/infer.rs:unify_top`, `agl-check/src/types/infer.rs:settle_refine_sites`, `agl-check/src/types/infer/join.rs:fixed_base_e0197` | yes |
| E0197 | value of a `pub opaque` type changed through `mut` outside its module | `type-opaque-mutation-forbidden` | `agl-check/src/types/infer.rs:opaque_mut_args` | yes |
| E0197 | call to a `test_` function | `test-call-forbidden` | `agl-check/src/scope.rs:member` | yes |
| E0198 | import of a module that does not exist | `import-module-unknown` | `agl-check/src/imports.rs:resolve` | yes |
| E0199 | unknown lower-case name | `name-value-unknown` | `agl-check/src/scope.rs:unknown` | yes |
| E0199 | unknown type, variant or interface name | `name-type-unknown` | `agl-check/src/scope.rs:report_unknown_upper` | yes |
| E0199 | module, type, interface or type parameter has no such member | `name-member-unknown` | `agl-check/src/scope.rs:statement_member`, `agl-check/src/scope.rs:member`, `agl-check/src/types/infer.rs:field_expr`, `agl-check/src/types/infer/member.rs:value_member`, `agl-check/src/types/infer/member.rs:union_call`, `agl-check/src/types/infer/member.rs:param_member`, `agl-check/src/types/infer/member.rs:no_member`, `agl-check/src/types/infer/member.rs:type_member`, `agl-check/src/types/infer/member.rs:type_upper_member`, `agl-check/src/types/infer/member.rs:iface_member_value`, `agl-check/src/types/infer/member.rs:refinement_path_member`, `agl-check/src/types/infer/member.rs:std_type_member`, `agl-check/src/types/infer/member.rs:path_error` | yes |
| E0199 | type used as a value | `name-type-value-forbidden` | `agl-check/src/scope.rs:type_as_value` | yes |
| E0199 | constructor with several fields used as a value | `name-constructor-value-forbidden` | `agl-check/src/types/infer.rs:ctor_not_value` | yes |
| E0199 | method used as a value without a call | `name-method-value-forbidden` | `agl-check/src/types/infer/member.rs:value_member`, `agl-check/src/types/infer/member.rs:iface_member_value` | yes |
| E0199 | method reached through a type or interface instead of a value | `call-method-receiver-missing` | `agl-check/src/types/infer/member.rs:param_member`, `agl-check/src/types/infer/member.rs:type_member`, `agl-check/src/types/infer/member.rs:iface_member_value`, `agl-check/src/types/infer/member.rs:std_type_member` | yes |
| E0199 | associated function or constant reached through a value | `call-function-receiver-forbidden` | `agl-check/src/types/infer/member.rs:value_member`, `agl-check/src/types/infer/member.rs:std_call`, `agl-check/src/types/infer/member.rs:bound_call`, `agl-check/src/types/infer/member.rs:receiver_call` | yes |
| E0199 | bound or `impl` names something that is not an interface | `type-interface-mismatch` | `agl-check/src/types/kinds.rs:type_bounds`, `agl-check/src/types/kinds.rs:not_an_interface` | yes |
| E0199 | interface used as the type of a value | `type-interface-value-forbidden` | `agl-check/src/types/kinds.rs:an_interface` | yes |
| E0200 | value's type differs from the expected type | `type-value-mismatch` | `agl-check/src/types/infer.rs:mismatch`, `agl-check/src/types/infer.rs:synth`, `agl-check/src/types/refine_decl.rs:fault_diagnostic`, `agl-check/src/types/refine_decl.rs:judge`, `agl-check/src/types/infer/convert.rs:judge_conversion`, `agl-check/src/types/infer/convert.rs:judge_typed`, `agl-check/src/types/infer/old.rs:old_form` | yes |
| E0200 | wrong number of type arguments on a type | `type-argument-count-mismatch` | `agl-check/src/types/kinds.rs:arity_error` | yes |
| E0200 | wrong number of type arguments at a call | `call-type-argument-mismatch` | `agl-check/src/types/infer.rs:explicit_type_args`, `agl-check/src/types/infer/member.rs:find_cause`, `agl-check/src/types/infer/member.rs:resolve_iface` | yes |
| E0200 | arguments do not match the callee's parameters | `call-arguments-mismatch` | `agl-check/src/types/infer.rs:match_args`, `agl-check/src/types/infer/old.rs:old_form` | yes |
| — | attribute arguments missing, of the wrong shape, type, or not constant; a bench with no `@budget` | `call-attribute-arguments-mismatch` | `agl-syntax/src/attrs.rs:attribute`, `agl-syntax/src/attrs.rs:bench`, `agl-check/src/types/infer.rs:budget_value`, `agl-check/src/types/consts.rs:foreign_reach` | yes |
| E0200 | `mut`/`take` marker at a call differs from the parameter's mode | `call-mode-marker-mismatch` | `agl-check/src/types/infer.rs:match_args`, `agl-check/src/types/infer/member.rs:forced` | yes |
| E0200 | value called that is not a function | `call-value-not-callable` | `agl-check/src/types/infer.rs:match_args` | yes |
| E0200 | operator not defined for the operand type | `type-operator-not-defined` | `agl-check/src/types/infer.rs:prefix_type`, `agl-check/src/types/infer.rs:bin_type_of`, `agl-check/src/types/infer.rs:through_iface` | yes |
| E0200 | union type used other than as `Result`'s error argument | `type-union-misplaced` | `agl-check/src/types/kinds.rs:union_type` | yes |
| E0200 | union member that is not a declared type | `type-union-member-invalid` | `agl-check/src/types/kinds.rs:union_type` | yes |
| E0200 | `for` over a value that is not a `List`, `Set`, `Seq` or `Map` | `type-value-not-iterable` | `agl-check/src/types/infer.rs:loop_element` | yes |
| — | `for` range bounds of two integer types (#601, named by DOC-SPEC 7) | `type-range-bounds-mismatch` | `agl-check/src/types/infer.rs:bounds_mismatch` | yes |
| E0201 | literal outside the range of its type, or of a refinement's base | `type-literal-unrepresentable` | `agl-check/src/types/refine_decl.rs:rootless_bounds`, `agl-check/src/types/refine_decl.rs:unlisted_bounds`, `agl-check/src/types/refine_decl.rs:fault_diagnostic`, `agl-check/src/types/refine_decl.rs:judge`, `agl-check/src/types/refine_decl.rs:int_within`, `agl-check/src/types/infer.rs:range_errors` | yes |
| E0201 | refinement range that holds no value | `type-refinement-range-empty` | `agl-check/src/types/refine_decl.rs:empty_range` | yes |
| E0202 | conversion by type name that can lose information | `type-conversion-lossy` | `agl-check/src/types/infer/convert.rs:judge_typed` | yes |
| E0210 | type argument of a call cannot be inferred | `call-type-argument-missing` | `agl-check/src/types/infer.rs:discard`, `agl-check/src/types/infer/member.rs:undecided_foralls`, `agl-check/src/types/infer/member.rs:resolve_iface_route`, `agl-check/src/types/infer/undecided.rs:undecided_site` | yes |
| E0210 | type of a binding or conversion source cannot be inferred | `type-annotation-missing` | `agl-check/src/types/infer.rs:binding`, `agl-check/src/types/infer/convert.rs:late_conversions` | yes |
| E0210 | function literal parameter type cannot be inferred | `closure-parameter-type-missing` | `agl-check/src/types/infer.rs:report_untyped_lits` | yes |
| E0210 | union member a value belongs to cannot be inferred | `type-union-member-ambiguous` | `agl-check/src/types/infer.rs:ambiguous_member` | yes |
| E0220 | method declared by two bounds with different signatures | `call-method-ambiguous` | `agl-check/src/types/infer/member.rs:ambiguous` | yes |
| E0230 | type of an `impl` lacks members its interface declares | `type-impl-member-missing` | `agl-check/src/types/impls.rs:conformance` | yes |
| E0230 | type's method does not match the interface's signature | `type-impl-signature-mismatch` | `agl-check/src/types/impls.rs:conformance` | yes |
| E0230 | hand-written `impl Json` | `type-json-impl-forbidden` | `agl-check/src/types/impls.rs:data` | yes |
| E0230 | method an `impl` relies on has a `requires` | `contract-impl-requires-forbidden` | `agl-check/src/types/impls.rs:relied_requires`, `agl-check/src/types/impls.rs:std_requires` | yes |
| — | `impl` relies on a method that is not `pub`, where interface and type are | `type-impl-member-private` | `agl-check/src/types/impls.rs:private` | yes |
| — | method, associated function or constant on a type of another module | `type-method-misplaced` | `agl-check/src/types/methods.rs:strays` | yes |
| — | second item of one name on a type or along its refinement chain | `type-method-duplicate` | `agl-check/src/types/methods.rs:duplicates` | yes |
| E0231 | `impl` outside the interface's or the type's module | `type-impl-misplaced` | `agl-check/src/types/impls.rs:misplaced` | yes |
| E0231 | second `impl` of one interface for one type, a refinement of a base that has it included | `type-impl-duplicate` | `agl-check/src/types/impls.rs:duplicate`, `agl-check/src/types/impls.rs:over_base` | yes |
| E0231 | `impl` type parameter that does not appear in the target type | `type-impl-parameter-unused` | `agl-check/src/types/impls.rs:unused_params` | yes |
| — | operator method on a resource type | `type-operator-not-pure` | `agl-check/src/types/impls.rs:impure` | no |
| E0240 | type does not implement an interface a bound, `main`, an `f` placeholder or an interface path needs | `type-bound-not-satisfied` | `agl-check/src/types/kinds.rs:main_show`, `agl-check/src/types/kinds.rs:unmet`, `agl-check/src/types/infer.rs:interp_show`, `agl-check/src/types/infer/member.rs:resolve_iface_route` | yes |
| E0250 | type is not `Data` where `Data` is needed | `type-data-not-satisfied` | `agl-check/src/types/kinds.rs:unmet`, `agl-check/src/types/impls.rs:law_data`, `agl-check/src/types/infer.rs:law_param_data`, `agl-check/src/types/infer.rs:data_operator`, `agl-check/src/types/infer/member.rs:find_cause` | yes |
| E0251 | generic type or function needs a copy for ever larger types | `type-instantiation-unbounded` | `agl-check/src/types/inst_cycle.rs:check_types`, `agl-check/src/types/inst_cycle.rs:check` | yes |
| E0252 | variant field named `tag` | `type-tag-field-forbidden` | `agl-check/src/items.rs:tag_field` | yes |
| E0253 | type has no JSON codec | `type-json-not-satisfied` | `agl-check/src/types/kinds.rs:unmet` | yes |
| E0254 | refinement base cycle | `type-refinement-cycle-forbidden` | `agl-check/src/types/refine_decl.rs:base_cycle` | yes |
| E0254 | refinement base chain deeper than 128 levels | `type-refinement-chain-excessive` | `agl-check/src/types/refine_decl.rs:too_deep`, `agl-check/src/types/refine_decl.rs:too_deep_through`, `agl-check/src/types/deep_uses.rs:check`, `agl-check/src/types/infer/deep_chain.rs:judge_depth`, `agl-check/src/types/infer/deep_chain.rs:judge_args_depth`, `agl-check/src/types/infer/deep_chain.rs:judge_binding_depth` | yes |
| E0254 | refinement base larger than 1024 types | `type-refinement-base-oversized` | `agl-check/src/types/refine_decl.rs:too_large_base` | yes |
| E0260 | constant needs its own value | `type-constant-cycle-forbidden` | `agl-check/src/consts_eval.rs:diagnostic`, `agl-check/src/types/consts.rs:report` | yes |
| E0261 | constant initializer traps | `type-constant-traps` | `agl-check/src/consts_eval.rs:diagnostic` | yes |
| E0262 | constant initializer does not finish within the budget | `type-constant-unfinished` | `agl-check/src/consts_eval.rs:diagnostic` | yes |
| E0263 | constant initializer reaches a foreign call | `type-constant-foreign-forbidden` | `agl-check/src/consts_eval.rs:diagnostic`, `agl-check/src/types/consts.rs:foreign_reach` | yes |
| E0310 | two positional parameters share a type | `call-positional-type-duplicate` | `agl-check/src/types/sig.rs:check` | yes |
| E0311 | positional `Bool` parameter | `call-bool-label-missing` | `agl-check/src/types/sig.rs:check` | yes |
| E0320 | `?` on a value that is not an `Option` or a `Result` | `call-propagate-operand-invalid` | `agl-check/src/types/infer.rs:try_type` | yes |
| E0320 | `?` outside a function, closure or test | `call-propagate-context-invalid` | `agl-check/src/types/infer.rs:try_type` | yes |
| E0320 | `?` in a function or closure whose result does not fit | `call-propagate-result-mismatch` | `agl-check/src/types/infer.rs:try_type`, `agl-check/src/types/infer.rs:finish_closure`, `agl-check/src/types/infer.rs:closure_not_either` | yes |
| E0320 | `?` can return an error the function's error set lacks | `call-propagate-error-mismatch` | `agl-check/src/types/infer.rs:try_type` | yes |
| E0330 | value never used | `call-value-unused` | `agl-check/src/types/infer.rs:discard` | yes |
| E0330 | final expression of a statement body never used (no `return`) | `call-return-missing` | `agl-check/src/types/infer.rs:missing_return` | yes |
| E0331 | `let _ =` discards a `Result`, resource or task | `call-discard-forbidden` | `agl-check/src/types/infer.rs:binding` | yes |
| E0340 | `todo` in a release build | `call-release-todo-forbidden` | `agl-check/src/release.rs:refuse_todo` | yes |
| E0350 | `find_cause` looks for a type that cannot occur | `call-cause-type-unreachable` | `agl-check/src/types/infer/member.rs:find_cause` | yes |
| E0351 | union member lacks the interface of a called method | `call-union-method-missing` | `agl-check/src/types/infer/member.rs:union_call`, `agl-check/src/types/infer/member.rs:resolve_iface_route` | yes |
| E0351 | interface method's signature differs by union member | `call-union-signature-mismatch` | `agl-check/src/types/infer/member.rs:union_call`, `agl-check/src/types/infer/member.rs:resolve_iface_route` | yes |
| E0400 | assignment to, or `mut self` call on, an immutable binding | `name-binding-immutable` | `agl-check/src/scope.rs:check_place`, `agl-check/src/types/infer/member.rs:mut_receiver_at` | yes |
| E0400 | assignment to, or `mut self` call on, a temporary value | `name-temporary-immutable` | `agl-check/src/scope.rs:check_place`, `agl-check/src/types/infer/member.rs:mut_receiver_at` | yes |
| E0410 | one variable passed twice where one may change or take it | `call-arguments-overlapping` | `agl-check/src/types/infer/capture.rs:overlapping_mut`, `agl-check/src/types/infer/capture.rs:report_nested` | yes |
| — | a record update that writes every field, so its base gives nothing | `call-update-rest-unused` | `agl-check/src/types/infer/update.rs:rest_unused` | yes |
| E0420 | closure assigns to, or calls `mut self` on, a captured variable | `closure-capture-immutable` | `agl-check/src/scope.rs:check_place`, `agl-check/src/types/infer/member.rs:mut_receiver_at` | yes |
| E0421 | closure captures a resource | `closure-resource-capture-forbidden` | `agl-check/src/types/infer/capture.rs:report_capture` | yes |
| E0422 | resource held in a `var`, a list, a message, a plain record field or a type argument | `resource-storage-forbidden` | `agl-check/src/types/infer/capture.rs:head_arg_error`, `agl-check/src/types/infer/capture.rs:var_second_class`, `agl-check/src/types/infer/capture.rs:field_resource`, `agl-check/src/types/infer/capture.rs:iface_arg_resource`, `agl-check/src/types/infer/capture.rs:written_resource`, `agl-check/src/types/infer/capture.rs:element_second_class`, `agl-check/src/types/infer/capture.rs:impl_param_resource`, `agl-check/src/types/infer/capture.rs:type_arg_resource`, `agl-check/src/types/env.rs:head_arg_code` | yes |
| E0422 | method called on an `Option`/`Result` that holds a resource | `resource-wrapped-call-forbidden` | `agl-check/src/types/infer/wrapped.rs:check_wrapped_calls` | yes |
| E0440 | capability or task stored in a `var`, a collection, a type argument or a closure result | `capability-storage-forbidden` | `agl-check/src/types/infer/capture.rs:f`, `agl-check/src/types/infer/capture.rs:var_second_class`, `agl-check/src/types/infer/capture.rs:element_second_class`, `agl-check/src/types/infer/capture.rs:type_arg_second_class`, `agl-check/src/types/infer/capture.rs:closure_results` | yes |
| E0441 | closure captures a capability or task | `closure-capability-capture-forbidden` | `agl-check/src/types/infer/capture.rs:report_capture` | yes |
| E0500 | resource not finished on some path, dropped by `_`, `..` or a temporary, or taken apart | `resource-value-not-finished` | `agl-check/src/types/infer/linear.rs:dropped`, `agl-check/src/types/infer/linear.rs:drop_temp`, `agl-check/src/types/infer/linear.rs:taken_apart`, `agl-check/src/types/infer/linear.rs:leave` | yes |
| E0501 | resource used after it was given away | `resource-value-consumed` | `agl-check/src/types/infer/linear.rs:touch` | yes |
| E0502 | `take self` or `take` on a type that is not a resource or task | `resource-take-target-invalid` | `agl-check/src/types/receivers.rs:check_file`, `agl-check/src/types/receivers.rs:take_not_resource`, `agl-check/src/types/infer.rs:report_take_sites` | yes |
| E0503 | lent resource finished or given away | `resource-loan-consumed` | `agl-check/src/types/infer/linear.rs:give_lent_at` | yes |
| E0504 | `requires` on a type that is not a resource | `resource-requires-type-invalid` | `agl-check/src/types/requires.rs:check_file` | yes |
| E0504 | `requires` names a method twice | `resource-requires-method-duplicate` | `agl-check/src/types/requires.rs:check_file` | yes |
| E0504 | `requires` names a method the type does not have | `resource-requires-method-unknown` | `agl-check/src/types/requires.rs:check_file` | yes |
| E0504 | `requires` names a method that does not take `take self` | `resource-requires-method-invalid` | `agl-check/src/types/requires.rs:check_file` | yes |
| E0505 | `defer` of something that is not a call | `resource-defer-target-invalid` | `agl-syntax/src/parser/stmts.rs:defer_not_call` | yes |
| E0506 | resource type holds a value that must be finished but declares no `requires` | `resource-requires-missing` | `agl-check/src/types/env.rs:head_arg_code`, `agl-check/src/types/requires.rs:missing` | yes |
| E0610 | `Locked` contents hold a handle or a function | `task-locked-contents-invalid` | `agl-check/src/types/infer.rs:report_cell_or_message` | yes |
| — | change to a `Locked` that rests on an earlier look at it | `task-locked-value-stale` | `agl-check/src/types/infer/locked.rs:judge` | yes |
| — | `read` of a `Locked` right after a `with` that changed it | `task-locked-read-split` | `agl-check/src/types/infer/locked.rs:judge` | yes |
| E0611 | channel message type holds a `Receiver` or a function | `task-message-type-invalid` | `agl-check/src/types/infer.rs:report_cell_or_message` | yes |
| E0620 | `select` arm is not a direct `recv` or `send` | `select-arm-invalid` | `agl-check/src/types/infer/select.rs:select_arm_body` | yes |
| E0622 | every `select` arm guarded and no `else` arm | `select-else-missing` | `agl-check/src/types/infer/select.rs:select_type` | yes |
| E0622 | `select` `else` arm that can never run | `select-else-unreachable` | `agl-check/src/types/infer/select.rs:select_type` | yes |
| E0623 | `select` with no channel arm | `select-channel-arm-missing` | `agl-check/src/types/infer/select.rs:select_type` | yes |
| E0624 | `select` guard is not pure | `select-guard-not-pure` | `agl-check/src/types/infer/select.rs:guard_purity` | yes |
| E0700 | value not proved to lie in its refinement | `contract-refinement-not-proved` | `agl-check/src/types/infer.rs:written_back`, `agl-check/src/types/infer/interval.rs:e0700` | yes |
| E0701 | call makes a `requires` clause certainly false | `contract-requires-violated` | `agl-check/src/types/infer/interval.rs:e0701` | yes |
| — | a record's `ensures` certainly false where its value is made or changed | `contract-invariant-violated` | `agl-check/src/types/infer/interval/invariant.rs:violated` | yes |
| E0702 | `matching` pattern outside the subset or too large | `contract-matching-pattern-invalid` | `agl-check/src/types/refine_decl.rs:pattern` | yes |
| E0710 | integer divisor may be zero | `contract-divisor-zero` | `agl-check/src/types/refine_decl.rs:fault_diagnostic`, `agl-check/src/types/infer/interval.rs:divisors` | yes |
| E0720 | impure expression in a contract | `contract-clause-not-pure` | `agl-check/src/types/infer.rs:clause_purity` | yes |
| E0730 | `noalloc` function allocates | `contract-allocation-forbidden` | `agl-check/src/types/infer/noalloc.rs:noalloc_fn` | yes |
| — | `@notrap` function can trap | `contract-trap-forbidden` | `agl-check/src/types/infer/notrap.rs:notrap_fn` | yes |
| E0800 | `Test` named outside a test file | `test-type-forbidden` | `agl-check/src/scope.rs:test_upper` | yes |
| E0800 | bench outside `spec/` | `test-bench-misplaced` | `agl-check/src/test_fns.rs:benches` | yes |
| E0801 | import of a module that holds only test files | `test-module-import-forbidden` | `agl-check/src/imports.rs:resolve` | yes |
| E0801 | test-file item used by code outside the module's test files | `test-item-use-forbidden` | `agl-check/src/scope.rs:member`, `agl-check/src/modules.rs:test_use` | yes |
| E0801 | `impl` in a test file for shipped type and interface | `test-shipped-impl-forbidden` | `agl-check/src/types/test_impls.rs:check_file` | yes |
| E0802 | call to a `test_` function | `test-call-forbidden` | `agl-check/src/test_fns.rs:check` | yes |
| E0802 | `test_` function with another signature | `test-signature-invalid` | `agl-check/src/test_fns.rs:declarations` | yes |
| E0802 | method named with the `test_` prefix | `test-method-prefix-forbidden` | `agl-check/src/test_fns.rs:declarations` | yes |
| E0803 | helper in a test file that nothing calls | `test-helper-unused` | `agl-check/src/test_fns.rs:check` | yes |
| E0820 | `std.testing` used outside a test file | `test-simulation-forbidden` | `agl-check/src/scope.rs:field_expr` | yes |
| E0821 | integration test item or impl reached from another file | `test-integration-item-forbidden` | `agl-check/src/scope.rs:test_use_message`, `agl-check/src/modules.rs:test_use`, `agl-check/src/types/test_impls.rs:check_file` | yes |
| E0821 | `t.system()` outside an integration test | `test-system-io-forbidden` | `agl-check/src/types/infer/member.rs:value_member` | yes |
| E0830 | generated inputs almost all fail `requires` | `test-inputs-unsatisfiable` | `agl-interp/src/forall.rs:contract` | yes |
| E0900 | foreign item in a package the manifest does not grant | `foreign-grant-missing` | `agl-check/src/foreign.rs:grant`, `agl-check/src/foreign.rs:dependency_grant` | yes |
| E0901 | foreign function takes `self` | `foreign-receiver-forbidden` | `agl-check/src/foreign.rs:signature` | yes |
| — | `foreign fn` with no `Foreign`, no foreign resource parameter and no `@trusted_pure` | `foreign-capability-missing` | `agl-check/src/foreign.rs:authority` | yes |
| E0901 | parameter or result type that cannot cross to C | `foreign-signature-type-invalid` | `agl-check/src/foreign.rs:signature` | yes |
| E0902 | foreign symbol is not a C identifier | `foreign-symbol-invalid` | `agl-check/src/foreign.rs:symbol` | yes |
| E0910 | SQL statement is not a plain literal | `type-sql-statement-invalid` | `agl-check/src/types/infer.rs:unknown_statement`, `agl-check/src/types/infer.rs:sql_mismatch` | yes |
| E0920 | `agl.lock` missing | `package-lock-missing` | (not implemented) | yes |
| E0920 | `agl.lock` out of date | `package-lock-stale` | (not implemented) | yes |
| E0921 | two revisions of one package | `package-revision-duplicate` | `agl-check/src/build.rs:revisions` | yes |
| E0922 | package does not match its hash | `package-hash-mismatch` | (not implemented) | yes |
| E0923 | a dependency has diagnostics in its own files | `package-dependency-invalid` | `agl-check/src/build.rs:own_failure` | no |
| E0924 | no `agl.toml` at a dependency's `path` | `package-manifest-missing` | `agl-check/src/build.rs:run_build` | no |
| E0924 | a package cycle, the root included | `package-cycle-forbidden` | `agl-check/src/build.rs:run_build` | no |
| E0930 | `api.agli` stale | `package-interface-stale` | `agl-check/src/api/mod.rs:check` | yes |
| E0930 | `api.agli` missing | `package-interface-missing` | `agl-check/src/api/mod.rs:check` | yes |
| E0930 | `api.agli` in a directory with no module | `package-interface-misplaced` | `agl-check/src/api/mod.rs:check` | yes |
| E0940 | `agl.toml` has no `[package] name` | `package-name-missing` | `agl-check/src/manifest.rs:read`, `agl-check/src/manifest.rs:read_package` | yes |
| E0940 | `agl.toml` is not valid TOML or has the wrong shape | `package-manifest-invalid` | `agl-check/src/manifest.rs:invalid`, `agl-check/src/manifest.rs:at` | yes |
