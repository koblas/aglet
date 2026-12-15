# 750: a constructor pattern on an error union names its member

**Implements:** DOC-SPEC 3 (imports, variants), DOC-SPEC 4 (error unions), DOC-SPEC 7
(patterns). **Status:** built

## Scope

A constructor pattern matched against a value whose type is an error union (`Err(Failed(w))`
on `Result<Int, stream.Error | Mine>`) matches only the member that owns the variant the
pattern resolves to, under `agl run` and `agl build` alike. Today `Pat::Ctor` carries only the
variant's name, so the interpreter matches any member with a variant of that name: `Failed(w)`
catches a `stream.Failed`, and `stream.Failed(w)` catches a `Mine.Failed`. `agl build` refuses
the pattern when two members carry the name (case `agl-run/0123`, listed in `build-skip`).

Out of scope: a constructor pattern against a union with two members of one head
(`Bag<Int> | Bag<String>`). The checker already rejects it with `match-pattern-mismatch`, since
the pattern's type arguments stay open, so nothing matches silently.

## Design

Resolution is unchanged. `pattern_ctor` (`types/infer/pattern.rs`) already resolves an
unqualified name in this module (or the prelude) and a qualified one through its import, which
is what DOC-SPEC 3 says: a variant from another module is always written through it.

1. **Checker.** `ctor_pattern` (`types/infer.rs`) records `p -> (owner, scrutinee)` in a new
   `Facts::ctor_pats: HashMap<u32, (Ty, Ty)>`, next to `is_pats`, and the map joins the zonk
   chain (`infer.rs` ~3641) so type arguments and union-ness are resolved before lowering.
2. **Lowering.** `ctor_pattern` (`lower/body.rs`) builds `Pat::Ctor` as today. When the
   recorded scrutinee, resolved, is `Ty::Union`, it wraps the result as
   `Pat::Is { ty, targs, pat: Box::new(ctor) }`, with `(ty, targs) = mono::member_key(owner)`.
   `member_key` covers package, std and `Cancelled`/`Trap` owners; this slice adds the other
   prelude types UN-10 allows as members, `Ordering` and `TrapKind` (their prelude ids exist in
   `lower/mod.rs`). If it returns `None`, the pattern lowers to `Pat::Unsupported` as
   `is_pattern` does, never to a bare name match.
3. **IR.** No new variant. `Pat::Ctor`'s doc changes to say that on a union it is always
   wrapped in `Pat::Is`, so the name decides only within one type.
4. **Interpreter.** Unchanged: `Pat::Is` checks `d.ty` and the type arguments, then binds the
   inner `Pat::Ctor` against the same value.
5. **Exhaustiveness.** `exhaust.rs` today turns a constructor pattern on a union column into
   `Key::Variant`, which the union's signature (`Key::Member` keys only) does not list, so
   coverage goes silent (`ex.unknown`) and a missing arm reaches `agl run` as "no arm matched".
   A constructor pattern whose column is a union becomes `Key::Member(owner)` with one
   sub-pattern, the constructor itself, at the owner's type: the shape lowering gives it. The
   member's sub-column is then split by the owner's variants as for a plain sum, and the
   witness for a missing member stays `e is T` as today.
6. **LLVM.** The `Pat::Ctor` arm's union branch (`emit.rs` ~3337, the name search over
   members) is deleted. `Pat::Is` finds the member by type, calls `union_member`, and recurses
   with the member's type, where `Pat::Ctor` takes the plain sum path. A `Pat::Ctor` reaching a
   union falls to the existing `no(...)` refusal, which BK-4 allows.

## Errors and recovery

No new diagnostic. A constructor whose owner is not a member of the union stays
`match-pattern-mismatch`, reported once per arm as today. A pattern with an error in it records
no fact and lowers to nothing, since lowering runs only on a clean check.

## Spec gaps

- **UN-19: which member a constructor pattern on a union matches.** The spec gives `e is T` for
  members and resolves variant names lexically (DOC-SPEC 3), but does not say that a
  constructor pattern on a union is restricted to the member owning the variant. Reading: it
  is. The pattern names one variant of one type, and DOC-SPEC 4 calls the members distinct
  nominal types. Matching by name alone would bind fields at the wrong type. Pinned by
  `agl-run/0133` and `agl-run/0134`.

- **UN-20: exhaustiveness of constructor arms on a union.** A constructor arm covers only the
  owner's member, and only the variants it names: `Err(Failed(w))` alone on
  `stream.Error | Mine` misses `Err(Other)` and every `stream.Error`. Follows from UN-19.
  Pinned by `check/1539` (rejects) and `agl-run/0135` (accepts).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0133-union-variant-pattern-own-member` | accepts | the issue's example, fed a `stream.Failed` and a `Mine.Failed`: prints `other`, then `local mine` |
| `agl-run/0134-union-variant-pattern-qualified` | accepts | `Err(stream.Failed(w))` fed both values: prints `stream theirs`, then `other` |
| `agl-run/0123-build-union-variant-pattern` | accepts | renamed from `…-not-built`, leaves `build-skip`; header comment updated |
| `agl-run/0135-union-variant-pattern-exhaustive` | accepts | arms `Failed`, `Other`, `e is stream.Error` cover the union (UN-20) |
| `agl-run/0136-union-variant-pattern-nested` | accepts | the union as the scrutinee itself, a tuple column, an `Option` payload |
| `agl-run/0137-union-variant-pattern-ordering` | accepts | `Less` on `Ordering \| Mine`: a prelude member (`member_key`) |
| `agl-run/0138-union-variant-pattern-generic-member` | accepts | `Full(x)` on `Bag<Int> \| Mine`: type arguments from the owner (DI-1) |
| `agl-run/0139-union-variant-pattern-no-fields` | accepts | `Ended` with no fields, fed a `stream.Ended`: prints `other` |
| `check/1538-union-ctor-pattern-not-member` | rejects | `match-pattern-mismatch`: a constructor whose owner is not a member of the union |
| `check/1539-union-ctor-pattern-not-exhaustive` | rejects | `match-arms-not-exhaustive` for `Err(Failed(w))` alone on `stream.Error \| Mine` (UN-20) |

Every `agl-run` case not in `build-skip` also runs compiled, so 0133 and 0134 pin `agl build`.

Added in build and fix pass: `check/1540-union-ctor-pattern-unreachable`,
`check/1541-union-ctor-pattern-missing-variant`, `check/1542-union-ctor-binding-refutable`
(`let`, `for`, `while let` on a union are refutable), `check/1543-union-ctor-pattern-many-members`,
`agl-run/0140-union-variant-pattern-record-member` (`Trap` record and `TrapKind` members).

## Seen, not filed

- `match-pattern-mismatch` on `Full(x)` against `Bag<Int> | Bag<String>` says the pattern
  matches `Bag<_>` and does not suggest `e is Bag<Int>`. The reject is correct; only the
  wording could help more.
- LLVM `Pat::Is` (`emit.rs` ~3319) finds the member by type id only, ignoring type arguments;
  safe while two members of one head cannot be matched by a constructor pattern.
- `Ok(n is Int)` on an `Int` column gives a false `match-arms-not-exhaustive`; pre-existing.
- `Err(Other)` after `Err(e is Mine)` on a plain `Result<Int, Mine>` gets no unreachable
  diagnostic; pre-existing.
- An untyped closure tuple parameter with a refutable constructor pattern is accepted; same
  root cause as #607, example added there.

## Review

- spec-reviewer (design, 7aa6532b): fix-then-ship — BLOCKER (exhaustiveness on union columns), 2 MAJOR (`member_key` prelude members, nested-position cases) folded into the note at c2b91af2, MINOR (no-fields case) added
- spec-reviewer (review, dccbf871): fix-then-ship — 1 MAJOR (refutable bindings on a union) fixed in 7b6f10d4; 2 MINOR (record/`TrapKind` run case, UN-20 scope) fixed
- rust-reviewer (review, dccbf871): fix-then-ship — 3 MAJOR (refutable, fail-open lowering, `ex.many` case) fixed in 7b6f10d4; 2 MINOR (comment, single decision point) fixed
