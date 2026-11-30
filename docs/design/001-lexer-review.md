# 001: Lexer review findings

**Implements:** DOC-SPEC 1 and 14. **Status:** built. All 27 findings fixed in 5cfdf64; round-2 findings fixed in the commit that follows it.

The first run of the `agl-slice` review step, on the lexer as built before the pipeline existed.
Two reviewers ran: `rust-reviewer` (verdict fix-then-ship) and `spec-reviewer` in diff mode
(verdict fix-then-ship). Neither found a BLOCKER. A 600-input random sweep produced no panics,
and every AGL example in the spec lexes cleanly. Findings are deduplicated below. **R** = rust-reviewer, **S** = spec-reviewer.

## Fixes that do not clear their diagnostic, and cascades (DOC-SPEC 14, one per root cause)

1. **E0003 inside an interpolation.** The review fix appends `"` and leaves the `{` open, so the diagnostic comes back. Build the edit from the mode stack: `}` for each open interpolation and `"` for each open text. Pin the result in case 108. (R, S)
2. **Bad `\u{...}`.** It leaves its `}` behind, which raises a second E0004 with a harmful safe fix. Consume up to the `}` on the error path. Case 109 currently blesses the cascade; re-bless it. (R, S)
3. **E0007 runs.** `@@@@` and `'a'` give one diagnostic per character. Report one diagnostic per run of characters that cannot start a token. (R, S)
4. **`Self_`.** It gets a rename fix to the keyword `Self`. Use one keyword guard for both name shapes, and delete `is_valid_upper`. (R, S)
5. **`05m`.** Only E0006 is reported, so two fix rounds are needed. Also run `check_canonical` on the `m` path. (R)

## Wrong accept or reject

6. **`0b12`.** It lexes as `0b1` followed by `2`, with no diagnostic. A digit glued after the radix digits is an error. (R)
7. **`1e+9` and `1e-3`.** They give E0006 plus stray tokens. Take the signed-exponent path to E0005 with a fix to `1.0e+9`. (R, S)
8. **`a -- b`.** It is flagged as E0022 even though L-6 says it is `a - -b`. Look past the spaces before deciding. (S)
9. **`0755`.** The leading-zero fix guesses intent, so its applicability should be `review`, not `safe`. (S)
10. **Lone CR.** Code mode treats it as a newline, text mode as a character, and `SourceFile` does not break lines on it. Choose one meaning, make `SourceFile` agree, give the fix a title that matches its edits, and record it as L-11. (R, S)

## Choices made without a record (add to decisions.md, each with a case)

11. **Hex and binary durations.** `0x10ms` is rejected although the spec says "Int literal + unit". (S)
12. **`_` placement and hex digit case.** `10_00` and `0xff` are accepted, which is two spellings for one value under INV-8. Decide whether E0005 or the formatter (E0010) owns this. (S)
13. **`0X1F` and `0o17`.** Their message should be E0005's "no octal / unknown radix", not text about duration units. (S)
14. **Lone `&`.** It is flagged as E0037 even in `a & b`. Record that, or narrow it. (S)
15. **Non-UTF-8 input.** It prints only a stderr line, with no code and no JSON. Assign a code, emit a diagnostic, and add a case. (S)
16. **BOM and decomposed Unicode in identifiers.** Record how each is handled. (S)
17. **`/* */`.** There are no block comments, but it lexes silently as operators. Add a rejecting case, and possibly a foreign-idiom code. (S)
18. **Foreign idioms E0020–E0041.** Only E0022 and E0037 exist. Schedule the rest, by name, in the parser slice. (S)

## Robustness and performance

19. **`agl check` follows directory symlinks.** A loop prints the same diagnostic 64 times. Use `DirEntry::file_type`. (R)
20. **`line_col` is quadratic on long lines.** A 320k-token line takes 5 s. Use an incremental cursor or a column cache. (R)
21. **Inputs of 4 GiB or more.** Spans truncate to u32. Reject such files in `read`, and use `u32::try_from` in `Span::new`. (R)

## Tests and harness

22. **Losslessness test.** Move it into the conformance harness so it runs on every input. Either tokenize tabs and CRs, or state the whitespace exemption. (R)
23. **Case type.** Derive accepting or rejecting from the `0`/`1` prefix of the case name. Today `UPDATE_EXPECT` can silently flip a case. (R)
24. **Advice text.** The E0022 advice always says `x = x + 1`. Pass the right example from each call site. (R)
25. **Diagnostic output.** `explain --json`. Examples and fixes for E0003 and E0007. Text output that carries the span end and the fix edits. (S)
26. **Dead code.** Delete `is_trivia`, `nanos`, `with_related` and `Span::to` until a slice needs them. (R)
27. **Clippy restriction lints** (borrowed from heph). Turn on `string_slice`, `unwrap_used`, `expect_used`, `panic` and `indexing_slicing` for `agl-syntax`, so the gate enforces "never panic on input" instead of reviewers having to find each case. The lexer slices `&str` throughout today, so this pass has to rework those slices onto checked accessors. Allow the lints in `#[cfg(test)]`.

## Review

- rust-reviewer (review, working tree, no commits yet): fix-then-ship. 11 MAJOR, 4 MINOR.
- spec-reviewer (review, working tree, no commits yet): fix-then-ship. 7 MAJOR, 8 MINOR.
- spec-reviewer (review, 5cfdf64): fix-then-ship. All round-1 findings fixed or recorded. New: one MAJOR (`0_755` got a safe fix and the underscore message) and two MINORs (E0009 has no case; L-19 cited a note that does not exist). All fixed: case 140, a unit test with the exception recorded in L-2, and L-19 reworded.
- rust-reviewer (review, 5cfdf64): ship. All 15 round-1 findings fixed; 3000 random inputs gave no crash and no lost bytes. New: one MAJOR (the lone-CR fix guesses intent, so it should be review) and three MINORs (`\u{` recovery swallowed `{x}`, a fix on `'\''` produced an unterminated literal, `1e9ms` got overlapping diagnostics). All fixed: L-11 updated, cases 141–143.

No third round: the round-2 fixes are local and leave the design unchanged (agl-slice step 8).
