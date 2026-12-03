# 016: Slice 008i, ruled follow-ups

**Implements:** DOC-SPEC (rev 244) 5 (receivers: "`take self` is only for resource types and
tasks (E0502); the fix writes `self`"; method lookup's interface path, IP-3), 6 (Coherence: "A
member of `impl Interface for Type` takes no `pub` … (E0232); the safe fix removes `pub`"), 7
(`let`: "The same rule holds for the pattern of a `for` loop and for a lambda's tuple parameter";
E0109's fix "`let p = e?` as a review fix" for `let Ok(p) = e` in a function returning `Result`),
constructor patterns and the formatter ("A field pattern `total: total` becomes `total`").
**Picks up:** PM-2, PM-6, PM-9, MB-3, MC-8, IP-3 (all ruled). **Status:** draft

## Scope

| In (008i) | Out |
| --- | --- |
| PM-2: E0109's review fix `let p = e?` | A `?` fix for `let Some(p) = e` in an `Option` function (the spec names only `Ok`) |
| PM-6: E0109 on a refutable `for` pattern and a lambda's tuple parameter | `while let` (E0110, already built) |
| PM-9: `agl fmt` rewrites `total: total` to `total`, so `agl check` reports E0010 with the safe fix | |
| MB-3: E0232 on `pub` in `impl I for T`, safe fix removes it | |
| MC-8: E0502 on `take self` whose `Self` is not a resource or task, safe fix to `self` | E0502 on a `x: take T` parameter or a `take x` argument (MC-9, deferred to slice 010 resources) |
| IP-3: `I.m(a, …)` where `R`'s inherent `m` hides `I`'s is accepted, typed from the impl | |

## Design

- **PM-2** (`types/infer/pattern.rs`, `refutable_let`). The head is `Ok`. The one positional
  sub-pattern can't fail. The `let` has no `: Type`, and it has a value. `fn_result()`, the
  innermost function or closure, is `Result<…>` by its root (`Def::Prelude("Result")`). When all of
  these hold, the fix has two edits:
  1. the pattern span becomes the sub-pattern's text;
  2. `?` goes after the value.

  A `BinExpr` or `PrefixExpr` value is wrapped in parentheses first, as in design 015's receiver
  fix. The fix applies whether or not `?` would then check (the error types may differ), which is
  why it is a review fix.
- **PM-6** (`types/infer.rs`). `refutable_let` becomes `refutable_binding(site, pat, …)` with
  `Site::Let { stmt, value, annotated }`, `Site::For` and `Site::Lambda`. The `for` binder is
  checked after `bind_pattern` in `ForStmt`'s Block setup. The lambda's tuple parameter is checked
  after `bind_pattern` in `setup_lambda`. Both use the same `out.len()` guard as `let`, so a shape
  error is the only diagnostic.

  Messages:
  - `for`: "this `for` pattern can fail to match (`p` does not cover every value); bind a name
    and take it apart with `match` in the body". No fix.
  - lambda: "this parameter pattern can fail to match (…); take a name and use `match` in the
    body". No fix.
- **PM-9** (`agl-syntax/src/fmt/mod.rs`). `unit_results` grows into the set of nodes and tokens
  the formatter drops. A `FieldPat` qualifies when its label token equals the text of its one
  child, which is a `BindPat` holding only a `lower` token, and no comment sits inside. The
  formatter then drops the `FieldPat` node, the label token and the `:`. The printed `total`
  re-parses as a bare `BindPat`, so the self-check's normalised trees agree. `agl check` reports
  E0010 through the existing canonical-form check.
- **MB-3** (`items.rs`, the `impl I for T` member loop). A member with `pub` gets E0232 at the
  `pub` token. The safe fix deletes `pub` and the spaces after it. The member is still entered,
  with the interface's visibility. Registered in `codes.rs` as `pub-in-impl`.
- **MC-8** (new `types/receivers.rs`, called from `types/mod.rs` after `sig::check_file`). For
  each `FnDecl` in an `ImplDecl` whose receiver is `take self`, `Self` is judged as follows:
  - a package type declared without `resource`: E0502 at `take`, with a safe fix that deletes
    `take` and the space after it;
  - `Task`, a std resource, a type parameter or `Unknown`: silent.

  Inside `impl I for T`, where `I`'s own signature for the member is `take self`, E0502 carries no
  fix (MC-10). Registered as `take-not-resource`.
- **IP-3**: already built (`Found::Own` uses `forced`). The cherry-pick is 88d3217.

## Errors and recovery

- E0109 (`for` or lambda): the pattern still binds as usual, so the body doesn't cascade.
- E0232: one per `pub`. Visibility is the interface's, so nothing else is reported for it.
- E0502: one per receiver. The method is still typed with `Mode::Take`, so callers see the same
  signature (no cascade at the call sites, and no E0501 change).

## Spec gaps

| ID | Question | Reading |
| --- | --- | --- |
| MC-9 | E0502 on a `take` parameter or argument, which DOC-SPEC 5's Take row also limits to resources and tasks | Deferred to slice 010 (resources): DOC-SPEC 5's receiver sentence, the one MC-8 ruled, names only `take self` |
| MC-10 | `impl I for T` where `I` declares `m(take self)` and `T` is not a resource | E0502 at the impl's `take`, no fix: writing `self` would contradict `I`'s signature (E0230, slice 009) |
| MC-11 | What makes a package type a resource | Its declaration says `resource type` (DOC-SPEC 10). A record holding a resource field without the keyword is not judged here |
| PM-10 | PM-2's `?` where the value's error type does not fit the function's | The fix is review, so it is offered anyway; DOC-SPEC 7 states no condition |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/021-patterns` | Accepts | A `for (a, b) in pairs`, a lambda `fn((a, b))`, field patterns written `total` |
| `check/160-refutable-let` | Rejects | Adds `let Ok(p) = e` in a `Result` function, with a review fix to `let p = e?`; a binary value wrapped; no fix in an `Option` function, for an annotated `let`, or for `Ok(Some(p))` |
| `check/178-refutable-for-lambda` | Rejects | E0109 on `for Some(x) in xs` and on `fn((Some(a), b))`; a shape error alone |
| `check/022-members` | Accepts | `fn step` in `impl Step for Holder<Int>` without `pub` |
| `check/179-pub-in-impl` | Rejects | E0232 on `pub fn` in `impl I for T`, with a safe fix; `pub` on an inherent method stays valid |
| `check/028-take-self` | Accepts | `take self` on a `resource type`, and in an interface declaration |
| `check/180-take-not-resource` | Rejects | E0502 with a safe fix in an inherent impl; no fix under an interface that takes `take self` (MC-10) |
| `check/181-field-pattern-shorthand` | Rejects | E0010 for `Priced(total: total, expires)`, with the safe format fix; `total: t` and a commented `total: /* c */ total` kept |
| `fmt/148-field-pattern-shorthand` | Formats | `total: total` → `total`; a comment keeps it |
