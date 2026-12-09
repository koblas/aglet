# 613: is_none, is_err and the nearest member

**Implements:** DOC-SPEC 13 (std, "Both halves of a pair"; the `Option<T>` and `Result<T, E>`
signatures), decision D-51 (rev 569). **Pitfalls:** none specific. **Status:** built

## Scope

- `Option<T>` gains `fn is_none(self) -> Bool`, `Result<T, E>` gains `fn is_err(self) -> Bool`:
  std signatures in `crates/agl-check/std/prelude.agli`, natives in
  `crates/agl-interp/src/natives/opt.rs` beside `is_some` and `is_ok`.
- `name-member-unknown` on a member the type lacks lists the type's members with the closest
  names and offers the nearest one as a `review` fix.
- `crates/agl/src/guide.md`: the `Option`/`Result` method lines name the new methods.

Sites (every place `agl-check/src/types/infer/member.rs` reports `name-member-unknown` on a
type): `no_member` (closed types and type parameters), `type_member`, `std_type_member`,
`iface_member_value` (`I.m(x)`), `refinement_path_member` (when the base lacks the member too).

Out of scope: `union_call` (a member missing from some members of a union: which names are
"the type's members" is unclear; deferred, issue in NM-2), module members in `scope.rs` (a
module is not a type), `()` and tuples (no members), the `foreign-*` idioms (`unwrap`, `iter`,
…, which keep their own codes), `type_upper_member` and the type parameter's upper-case member
(`T.Nope`): an upper-case name after a type is a variant or a type, not a member (MB-14), so
no list.

## Design

All in `agl-check`.

- **Candidates.** The members the failing use could have meant, taken from the same tables
  `Env::member` searches: for a value `x.m(…)` (a call), the type's `self` methods, own and
  through impls, at every refinement level down to the root (IV-22f); for a value `x.m` that is
  not a call, its fields; for a type path `T.m(…)` (a call), its associated functions and
  `self` methods (DOC-SPEC 13 says "members of that type"; MB-8 already rewrites `T.m(x)`);
  for a type path `T.m` outside a call, its constants and associated functions, never a `self`
  method (MB-11); a refinement's type path also has `of`; for a type parameter, the `self`
  methods its bounds declare, and on its path `T.m` the bounds' functions split the same way;
  for `I.m(x)`, the interface's methods. A new `Env` function returns these names for a type,
  deduplicated, private items of other modules and the fields of another module's
  `pub opaque` type left out.
- **Cost.** The edit distance is measured only when both normalised names have at most 64
  characters; a longer pair is close only by the prefix or leading-word rule. The manifest's
  table-name suggestion uses the same module's plain Levenshtein.
- **Closeness** (new `closest.rs`, pure, unit-tested). Compare normalised names: lower-cased,
  `_` removed (`isEmpty` and `is_empty` both become `isempty`). A candidate is close when its
  optimal-string-alignment distance (Levenshtein plus adjacent transposition) is at most
  `max(1, n / 3)` with `n` the longer normalised length, or when one normalised name is a
  prefix of the other and the shorter has at least 3 characters (`lenght` → `len`), or when
  both names start with the same word followed by `_` (`is_err` and `is_none`, `to_list` and
  `to_string`), so the swapped halves of a pair always find each other. Rank by distance on the
  normalised names (a prefix match scores the length difference), then by name. Keep at most 3.
  One exception ranks ahead of distance (NM-5): when the missing member is one side of a fixed
  table of the named pairs' analogues (`is_none` ↔ `is_err`, `is_some` ↔ `is_ok`) and the type
  has the other side, that analogue is close and comes first.
- **Message.** The existing text plus `; the closest member is `a``,
  `; the closest members are `a` and `b`` or `; the closest members are `a`, `b` and `c``. No
  close candidate: the message is unchanged.
- **Fix.** One edit replacing the member name's span with the first ranked name, label
  ``use `a` ``, `Applicability::Review`. A diagnostic that carries the fix is reported at every
  site, as `path_error_as` does for MB-8 (MB-15: each site needs its own edit), so
  `agl fix --review` fixes them all; one without a fix still folds through `member_error`.

## Errors and recovery

No new code; `name-member-unknown` keeps its span and severity, one diagnostic per site as
before. The fix does not change the inferred type (`Unknown`, with its free variables quietened as
now), so the suggestion never adds a second diagnostic.

## Spec gaps

| Id | Question | Choice |
| --- | --- | --- |
| NM-1 | What "closest" means and how many to list | Normalised OSA distance within `max(1, n/3)`, a 3+ character prefix, or the same leading `word_`; at most 3, nearest first (after NM-5's analogue), ties by name |
| NM-2 | Which uses get the list | Every type site above, type-parameter paths included; candidates match the use (`self` methods for a call on a value, fields otherwise; on a path, associated functions and `self` methods in a call, constants and associated functions outside one; a refinement's path also `of`). Private items of other modules and another module's opaque fields are never listed. `union_call` deferred (#616) |
| NM-3 | Nothing close | Message unchanged, no fix. The spec sets no threshold; a guess far from the name would mislead, and DOC-SPEC 16 should pin it (`ruling` issue #617) |
| NM-4 | Repeats | A `name-member-unknown` with the nearest-name fix is at every site (extends MB-15) |
| NM-5 | `is_none` on a `Result`, `is_err` on an `Option`: distance alone ranks `is_ok` first, the opposite meaning | A fixed table of the pairs' analogues (`is_none` ↔ `is_err`, `is_some` ↔ `is_ok`): when the type has the analogue it is close and ranks first, ahead of distance |

Each row goes into `docs/decisions.md` with its pinning case.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0081-is-none-is-err` | accepts, runs | `is_none`, `is_err` on both outcomes |
| `check/1495-member-unknown-nearest` | rejects | `is_empy` on `List`, `lenght` on `String`, a record field typo, `Set.form`, `Option.is_som(o)`, a refinement's `lenn`, a type parameter's and an interface path's typo; three close members listed, ties by name |
| `check/1496-member-unknown-nothing-near` | rejects | `frobnicate` on `List`, `s.fromm(…)` on a `Set` (an associated function is no candidate for a value call): no list, no fix (NM-3) |
| `check/1497-is-none-is-err-pairs` | rejects | `o.is_err()` on `Option` offers `is_none`, `r.is_none()` on `Result` offers `is_err`; `o.is_none(1)` and `let n: Int = r.is_err()` are the usual call and type errors |
| `fix/0012-member-nearest-review` | accepts after `--review` | the fix applied at two sites gives a program that checks clean |

## Seen, not filed

Spec defect raised in design review (the pairs rule reads as general, but `Float.is_nan` and
`Map`/`Set` have no opposites): ruling issue #617.

## Review

- spec-reviewer (design): fix-then-ship — 4 MAJOR fixed in the note (MB-15 repeats, swapped-pair threshold, all type sites, cases), 3 MINOR fixed; union site deferred (#616), threshold and pairs scope to ruling (#617)
- spec-reviewer (review, f897a240): fix-then-ship — 3 MAJOR fixed in 887381c4 (opaque fields, type-parameter path, refinement `of`), 1 MINOR fixed (`Float.max_value`), 1 MINOR deferred (#623), 1 coverage MINOR fixed
- rust-reviewer (review, f897a240): fix-then-ship — 2 MAJOR fixed in 887381c4 (distance cap, coverage of member_names branches), 1 MINOR fixed (shared Levenshtein)
- spec-reviewer (review round 2, 887381c4): ship — `T.m(x)` on a type parameter offering a `self` method (GN-15 follow-up, no fix) recorded in NM-2

