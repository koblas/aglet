# 012: Slice 008f, deprecated method calls

**Implements:** DOC-SPEC 5 "Deprecation". "Any use of a deprecated function is error E0170. Its
safe fix rewrites the use to the replacement." E0171 for a clause whose replacement cannot serve.
**Picks up:** CHK-2 (E0170 on method-call syntax), design 011's split, N-29. **Status:** built

## Scope

Design review r1 found that `impl I for T` functions cannot be deprecated safely:
- Callers also reach them through operators (`a + b` for `Add.add`), interpolation (`Show.show`),
  bounds and laws, where no rename applies.
- The impl must keep the function anyway (E0230).

**The user ruled (2026-12-02): reject `deprecated use` inside `impl I for T`** (MD-1). That
supersedes the impl-for half of N-26. So this slice covers inherent methods only:

| In | Out |
| --- | --- |
| E0170 on method-call syntax `x.m(…)` for a deprecated inherent method; E0171 for a clause in `impl I for T`; E0171 for a method whose replacement is not a package method | E0170 on interface-path calls (slice 008d); deprecating an interface method itself (a future spec question) |

## Design

**E0171 additions** (`deprecate::Cx::check`):
- **A clause in `impl I for T`** is E0171 over the whole clause: "a function of `impl I for T`
  cannot be deprecated: callers also reach it through the interface, where no rename applies"
  (MD-1). `deprecate::build` reports it before resolving the path, and the scope walk skips the
  clause, so an unknown name in it adds no E0199. Its uses are silent.
- **A method's replacement** must be a package method of its own type, so that `x.m(…)` renames
  to `x.g(…)` (MD-2). A prelude, std or dependency path is E0171 for a method: it is unchecked
  (STD-1), so the rename could name a method that does not exist. For an associated function or
  a free function these paths stay "taken as written" (N-29), since the scope walk's path rewrite
  carries the import.
- The existing signature comparison already makes a method's replacement a method of the same
  type, with the same receiver mode:
  - a free function: "parameter 1 is `b`, not `self`";
  - `mut self` against `self`: "`self` takes `mut`";
  - another type: `self` resolves to that type.

**E0170 on a method call.** `deprecate::build` records every clause's result in
`Deprecations::by_decl: (unit, FnDecl) → Option<Replacement>`. The type pass reads it through
`Env::deps` in `receiver_call`:
- **E0170** goes at the member token, naming the function: "`kit.Kit.old` is deprecated: use
  `kit.Kit.fresh`". The safe fix renames the member token. A method call needs no import.
- **Silent** when the clause has E0171 or E0199, because the clause is the root cause.
- **Silent** when the use already has E0197 (a private method from another module), which is
  the root cause there.
- **No exemption:** a method calling itself is reported.

**The scope walk** keeps E0170 on free functions and on `T.f` paths to inherent associated
functions, with N-29's whole-path rewrite. A free-function replacement for `Box.old` renames the
call to `made_box(…)`. One change: a `T.m` path to a method that takes `self` is skipped
(`Deprecations::methods`), because the type pass's E0199 (MB-8) is its root cause (MD-4).

## Errors and recovery

| Code | When | After it |
| --- | --- | --- |
| E0170 | A method call resolving to a deprecated inherent method whose clause is usable | Typed as the deprecated method |
| E0171 | A clause in `impl I for T` (MD-1), or a method's replacement that is not a package method (MD-2) | Uses are silent |
| E0199 | `Box.size(b)` on a `self` method (MB-8) | No E0170 |

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| MD-1 | `deprecated use` on a function of `impl I for T` | **Ruled by the user (2026-12-02):** rejected, as on interface methods. Code: E0171 at the clause |
| MD-2 | A method's replacement from the prelude, std or a dependency (`deprecated use Int.parse`) | E0171: the rename `x.parse()` cannot be checked to exist |
| MD-4 | `Box.size(b)` on a deprecated `self` method | E0199 (MB-8) alone; no E0170 |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0024-deprecated-methods` | Accepts | A deprecated method never called; calls to its replacement and to an impl-for method in another module |
| `check/0015-deprecated-interface-method` | Accepts (edited) | Inherent and interface methods of one name; the impl-for clause it held is now E0171 |
| `check/1069-deprecated-method-call` | Rejects | E0170 with the member rename: on `b.size()`, on a recursive call, and on `k.old()` from another module. `Box.old(3)` is renamed by the scope walk to a free function. None when the clause has E0171. E0171 for a free function, for a `mut self` mismatch, for `Int.parse` and for an impl-for clause. `Box.size(b)` gives E0199 only |
| `check/1070-method-replacement-invalid` | Rejects | E0171: an impl-for method and an impl-for associated function (MD-1); an impl-for clause naming an unknown module (E0171 alone); a `pub` method with a private replacement; a replacement from another impl; a std replacement for a method (MD-2). A private deprecated method from another module gives E0197 only (MD-5) |

## Review

- spec-reviewer (design, r1): **rethink**. `impl I for T` functions cannot be deprecated safely,
  because of operators, interpolation, bounds, laws and E0230. Taken to the user, who ruled to
  reject the clause (MD-1). This made the impl-for rules moot. The inherent MAJORs were fixed:
  MD-2 (an unchecked replacement for a method) and E0197 over E0170 (MD-5). MD-1 no longer
  narrows inherent associated functions.
- spec-reviewer (diff, r2, 0b9e2fa): fix-then-ship. MINORs fixed: the N-26 record; the E0199 and
  E0171 cascade on an impl-for clause; the MD-1 span covering the whole clause; the std pin.
  Left: no accepting pin for an inherent associated function with an unchecked replacement,
  which is N-29's behaviour and unchanged.
- rust-reviewer (diff, 0b9e2fa): fix-then-ship. MAJORs fixed: MD-5 and the std arm pinned in
  170. MINORs fixed: the dead `Ok(_)` arm (MD-1 moved into `build`); the `HashSet` import. The
  f-string and untyped-closure misses are recorded as TY-2.
- TY-2 (#49), 2026-12-07: already met on `main` (placeholders typed since #25, closure
  parameters from the expected type since #299 and the std signatures). Pinned by
  `check/0092-members-in-placeholders-and-closures`, `check/1287-members-in-placeholders-and-closures`
  and `fix/0007-deprecated-call-in-placeholder`.
