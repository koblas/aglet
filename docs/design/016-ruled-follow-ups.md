# 016: Slice 008i, ruled follow-ups

**Implements:** DOC-SPEC (rev 244) 5 (receivers: "`take self` is only for resource types and
tasks (E0502); the fix writes `self`"; method lookup's interface path, IP-3), 6 (Coherence: "A
member of `impl Interface for Type` takes no `pub` … (E0232); the safe fix removes `pub`"), 7
(`let`: "The same rule holds for the pattern of a `for` loop and for a lambda's tuple parameter";
E0109's fix "`let p = e?` as a review fix" for `let Ok(p) = e` in a function returning `Result`),
constructor patterns and the formatter ("A field pattern `total: total` becomes `total`").
**Picks up:** PM-2, PM-6, PM-9, MB-3, MC-8, IP-3, VA-8's literal (all ruled; VA-8 at rev 245). **Status:** built

## Scope

| In (008i) | Out |
| --- | --- |
| PM-2: E0109's review fix `let p = e?` (`let p: T = e?` under `: Result<T, E>`) | A `?` fix for `let Some(p) = e` in an `Option` function (the spec names only `Ok`) |
| PM-6: E0109 on a refutable `for` pattern and a lambda's tuple parameter | `while let` (E0110, already built) |
| PM-9: `agl fmt` rewrites `total: total` to `total`, so `agl check` reports E0010 with the safe fix | |
| MB-3: E0232 on `pub` in `impl I for T`, safe fix removes it | |
| MC-8: E0502 on `take self` whose `Self` is not a resource or task, safe fix to `self` | E0502 on a `x: take T` parameter, a `take x` argument, `fn(take x)` lambdas and `fn(take T)` types: the rule is stated (DOC-SPEC 5's Take row, the code table), the fix is not; deferred to slice 010 (MC-9 in open-items) |
| IP-3: `I.m(a, …)` where `R`'s inherent `m` hides `I`'s is accepted, typed from the impl | |
| VA-8: a literal at a `pub opaque` refinement of another module is E0197 | E0700's predicate checks on literals |

## Design

- **PM-2** (`types/infer/pattern.rs`, `refutable_let`). The head is `Ok`. The one positional
  sub-pattern can't fail. The `let` has a value. `fn_result()`, the innermost function or closure,
  is `Result<…>` by its root (`Def::Prelude("Result")`): in a closure, the closure's own result
  decides (PM-13). When all of these hold, the fix has these edits:
  1. the pattern span becomes the sub-pattern's text;
  2. an annotation written `Result<T, E>` becomes `T`; one written any other way gets no fix;
  3. `?` goes after the value.

  No value of a binary or prefix expression can be a `Result` without a shape error, which already
  suppresses E0109, so the value is never wrapped. The fix is offered whether or not `?` would
  then check (the error types may differ, PM-11), which is why it is a review fix. `let Some(p)`
  keeps its `guard let` fix in any function.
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
  E0010 through the existing canonical-form check. A comment inside keeps the long form (PM-14).
  For a one-field constructor, `Wrap(value: value)` formats to the positional `Wrap(value)`, so
  E0200's "remove the label" is not reported for that form: E0010 is its one diagnostic (PM-12).
  Constructor expressions are untouched.
- **MB-3** (`items.rs`, the `impl I for T` member loop). A member with `pub` gets E0232 at the
  `pub` token, a `fn` or a `let`. The safe fix deletes `pub` and the spaces after it. The member
  is still entered as before. A member that `I` does not declare still gets E0232 alone: the
  extra member is E0230's, slice 009 (MB-16). Registered in `codes.rs` as `pub-in-impl`.
- **MC-8** (new `types/receivers.rs`, called from `types/mod.rs` after `sig::check_file`). For
  each `FnDecl` in an `ImplDecl` whose receiver is `take self`, `holds_resource(Self)` decides:
  - **No**: E0502 at `take`, with a safe fix that deletes `take` and the space after it. This
    covers a package type declared without `resource` whose fields hold none, a primitive, `()`,
    and a tuple or prelude type other than `Task` built only from such types (MC-12).
  - **Yes**: silent. This covers a type declared `resource`, a std resource, `Task`, and a
    package type that holds a resource field without the keyword (MC-11: the missing keyword is
    the resource rules' root cause, slice 010).
  - **Unknown**: silent. This covers a type parameter, a std type outside the resources, and an
    unresolved type.

  Inside `impl I for T`, where `I`'s own signature for the member is `take self`, E0502 carries no
  fix (MC-10). Registered as `take-not-resource`.
- **IP-3**: already built (`Found::Own` uses `forced`). The cherry-pick is 88d3217.
- **VA-8** (`types/infer.rs`, `unify_top`). A literal variable meeting a `pub opaque` refinement of
  another module (`opaque_elsewhere`, shared with `R.of`) queues E0197 for each literal it governs,
  kept only if the unification stands. The refinement still relaxes to its base, so nothing else
  is reported for it.
- **The resource walk** (`Env::holds`, review round 1). One walk serves `let _ =` (T-8) and
  `take self`, by leaf rule. It keeps the package types on its path, so a recursive type adds
  nothing and the walk ends, and it stops at the first `Yes`.

## Errors and recovery

- E0109 (`for` or lambda): the pattern still binds as usual, so the body doesn't cascade.
- E0232: one per `pub`. Visibility is the interface's, so nothing else is reported for it.
- E0502: one per receiver. The method is still typed with `Mode::Take`, so callers see the same
  signature. Slice 010 must revisit this: once E0501 exists, a later use after `c.finish()` would
  cascade from the E0502; it should type the receiver as read there.

## Spec gaps

| ID | Question | Reading |
| --- | --- | --- |
| PM-11 | PM-2's `?` where the value's error type does not fit the function's | The fix is review, so it is offered anyway; DOC-SPEC 7 states no condition |
| PM-12 | `Wrap(value: value)` on a one-field constructor: E0200 (a label) and E0010 (the shorthand) | E0010 alone, since `agl fmt` writes the positional form; another name keeps E0200 |
| PM-13 | Which function's result decides PM-2 inside a closure | The closure's own result, as `?` there returns from the closure |
| PM-14 | `total: // c` with `total` on the next line | The long form stays: DOC-SPEC 14 keeps comments in place |
| MB-16 | `pub` on a member `I` does not declare | E0232 alone; the extra member is E0230's (slice 009) |
| MC-10 | `impl I for T` where `I` declares `m(take self)` and `T` is not a resource | E0502 at the impl's `take`, no fix: writing `self` would contradict `I`'s signature (E0230, slice 009) |
| MC-11 | A package type that holds a resource field but is not declared `resource` | Not judged by E0502: the missing keyword is the root cause, for the resource rules (slice 010) |
| MC-12 | `take self` on a primitive, a tuple or a prelude type | E0502 when it is built only from non-resources; `Task` and anything holding a resource are silent |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0021-patterns` | Accepts | A `for (a, b) in pairs`, a lambda `fn((a, b))`, field patterns written `total` |
| `check/1060-refutable-let` | Rejects | `let Ok(p) = e` in a `Result` function, review fix to `let p = e?`; annotated, to `let p: T = e?`; a mismatched error type still offered (PM-11); in a closure that returns `Result`, and none in one that does not (PM-13); no fix in an `Option` function or for `Ok(Some(p))`; `let Some(p)` in a `Result` function keeps `guard let` |
| `check/1078-refutable-for-lambda` | Rejects | E0109 on `for Some(x) in xs`, `for (Some(a), b)` and `fn((Some(a), b))`; a shape error alone |
| `check/0022-members` | Accepts | `fn step` in `impl Step for Holder<Int>` without `pub` |
| `check/1079-pub-in-impl` | Rejects | E0232 with a safe fix on a method, an associated function and a member `I` lacks (MB-16); `pub` on an inherent method stays valid |
| `check/0028-take-self` | Accepts | `take self` on a `foreign resource type`, a `resource type`, `Task<Int>`, in an interface, and on a record holding a resource (MC-11) |
| `check/1080-take-not-resource` | Rejects | E0502 with a safe fix in an inherent impl and under an interface that reads; no fix under one that takes (MC-10); on `Int` and `(Int, Int)` (MC-12) |
| `check/1081-one-field-shorthand` | Rejects | `Wrap(value: value)` is E0010 alone (PM-12); `Wrap(value: v)` keeps E0200 |
| `check/1068-mut-self-receiver` | Rejects | Gains E0502 on `finish(take self)` of a plain record |
| `fmt/1048-field-pattern-shorthand` | Formats | `total: total` → `total`; `total: t` kept; a comment keeps the long form (PM-14); a constructor expression keeps its labels |

## Review

- spec-reviewer (design, ca8c755): fix-then-ship. MAJORs fixed: non-package `Self` judged (MC-12);
  MC-8 against MC-11 settled (silent); E0200 and E0010 on `Wrap(value: value)` (PM-12); PM-2
  under an annotation; PM-13 and PM-14 recorded and pinned; the missing cases. MINORs fixed: MC-9
  moved to open-items as deferred work; the E0501 cascade noted for slice 010; PM-10's id clash
  (now PM-11); no block comments; no wrapping; MB-16 recorded.
- rust-reviewer (review, a20c864): fix-then-ship. BLOCKERs fixed in e05f692: the formatter's
  self-check failing on `total:` across a line break, and a recursive record hanging the
  resource walk (also `let _ =`'s, from before). MAJORs fixed: a sum with payloads judged (now
  silent, MC-11); the walk duplicated (now one `Env::holds`). MINORs fixed: a misplaced doc line,
  `raw` duplicating `source`, the pins. Not pinned: an annotation that is not `Result<T, E>`,
  which no valid program reaches without a shape error first.
- spec-reviewer (review, a20c864): fix-then-ship. MAJORs fixed: sums (as above), recursive plain
  records judged, std types outside the resources judged (MC-12 widened). MINORs fixed: the PM-2
  annotation recorded, pins for a typed lambda, `Option<Int>`, `()`, `json.Value`,
  `Option<fs.File>` and `pub let`; MC-10's message names the interface; E0502's explain text
  gives one fix.
- VA-8 ruled at rev 245 during the fix pass; its literal check is added here (172).
- spec-reviewer (review r2, 4c5fdd9): fix-then-ship. MAJORs fixed: the walk's path compared
  definitions, not instantiations, so `Box<Box<fs.File>>` got E0502 and `let _ = Shell(Shell(r))`
  lost E0331 (now keyed on the whole type; pinned in 028 and 155); a refinement judged by its
  base (MC-12, pinned in 180). Noted, from before: `[1]` at `List<m.Opq>` is E0200 (containers do
  not relax refinements) beside the literal's E0197.
- rust-reviewer (review r2, 4c5fdd9): fix-then-ship. BLOCKER fixed: a wide type graph
  with no cycle still hung the walk; each walk now keeps its answers per type (`Walked`), and the
  depth cap rose to 32 since it only bounds a type that grows its own arguments (pinned in 180).
  MINORs: the doc line of `fields` restored; `q == 3` at `q: m.Opq` reads the literal at
  `m.Opq`, so E0197, as VA-8 says (pinned in 172); the list-literal note as above.
