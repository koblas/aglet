# 015: Slice 008h, interface-path calls

**Implements:** DOC-SPEC 5 (method lookup: "Two candidates are error E0220; write `Ord.cmp(a, b)`
to choose. Otherwise a method is called on its receiver: reaching it through a type or interface,
as in `Money.percent(m, 25)`, is error E0199, and its safe fix writes `m.percent(25)`"; a receiver
"takes no marker at the call"), 6 (an interface is not a type; one impl per interface and type,
"whatever the arguments"; E0231 coherence; E0240; type arguments inferred from the arguments and
the expected type, else E0210). **Picks up:** MB-8 (ruled), design 013 review r1 findings 1–7.
**Also builds:** MB-9, ruled during the slice (DOC-SPEC rev 243, section 6 Coherence). **Status:** built

## Scope

| In (008h) | Out |
| --- | --- |
| `I.m(…)`, `m.I.m(…)` and the prelude interfaces (`Ord.cmp(…)`, `Show.show(…)`, …) typed from the interface's signature with `Self` inferred | Bounds on type parameters, E0240 at generic calls, E0230, E0231 themselves, impls checked against interfaces: slice 009 |
| E0199 for a member the interface does not declare, a law, or `I.m` used as a value | Interface paths whose receiver is a type parameter (`Walk.walk(x)` with `x: T`): slice 009, silent here |
| E0240 when `Self` is decided and does not implement `I`, where the impl index is complete | Prelude interfaces on prelude and std types (`Show.show(3)`): STD-1, silent |
| E0210 when nothing decides `Self` | Moves through `take self` (flow checks) |
| MB-8: E0199 with a safe fix for `I.m(a, …)` and `T.m(a, …)` that are second spellings of `a.m(…)`; `T.f(…)` for `I.f(…)` on an associated function | |
| E0220 through a type (`Version.cmp(a, b)`) points to the interface path for a method | |
| MB-9 (ruled mid-slice): E0220 at the second `impl` when two interfaces implemented for one type both declare an associated function of one name; nothing at the call | |

## Design

**Order of typing.** `match_args` runs as the `ArgList` opens, before any argument has a type, so
a lookup at the callee finds `Self` undecided (and `target_fits` would match every impl). The
path is therefore typed in two steps:

1. **Callee** (`member.rs::iface_member`, from `field_expr`). The base resolves to an interface:
   a package one through `type_path` when its item is an `InterfaceDecl`, or a prelude one
   (`Ord`, `Show`, `Add`, `Sub`, `Mul`, `Data`) by name. The member must be a `FnSig` of the
   interface (else E0199, below). Its signature is lowered with a new `Env::iface_sig`: the
   interface's own type parameters and a synthetic `Self` parameter are added to `tparams`, so
   `sig_value` gives each a fresh variable. A method's receiver becomes positional parameter 0,
   named `self`, with the receiver's mode. Prelude interface signatures are written out
   (`cmp(self, other: Self) -> Ordering`, `show(self) -> String`, `add|sub|mul(self, other:
   Self) -> Self`). The callee is registered as a `PathCall { iface, member, self_var, sig }`
   keyed by the `CallExpr`.
2. **Resolution** (`call_type`). The arguments and the expected type have now unified `Self`.
   With `R` = `Self` resolved, the table below decides. The accepted case instantiates the
   impl's own item signature (concrete, its arguments fixed by the impl) and unifies its
   parameters and result with the interface instantiation; a clash is E0200 at the call
   (r1 #3). The result is the impl's result.

`T.m(a, …)` through a type (`type_member`, receiver method) registers a `PathCall` too, with no
interface signature and no argument checking: the callee stays untyped, as today, so a receiver
of the wrong type adds no E0200. Its resolution only decides the fix.

**Resolution of `I.m(a, …)`** (`R` the type of `Self`; "lookup" is `Env::member(R, m, call)`).
A refinement counts as its base throughout (MB-2: its member set is open; DOC-SPEC 4 subtyping).
"Closed" is MB-2's closed member set: a package record, sum or newtype.

| `R` / lookup | Result |
| --- | --- |
| `Unknown`, a type parameter | Silent; result from the interface signature |
| Undecided (a variable that is not a literal's; a literal's takes its default first) | An associated function inside another call's arguments waits for the end of its statement, where a later argument may have decided it (`Rank.cmp(Rank.zero(), a)`); then, or at once otherwise, E0210 "cannot infer which type's `m` this calls: write it through the type, as `T.m(…)`" (associated function) or "…call it on its receiver" (method); `Unknown` |
| No impl of `I` for `R` (blanket impls count until slice 009), where the index is complete (below) | E0240 "`R` does not implement `I`", no fix; `Unknown` |
| `R` not closed (a prelude, std or foreign type, a refinement; a tuple or `()` when `m` is a prelude interface method, whose impls there are not modelled), whatever else holds | Silent; result from the interface signature. Its own and prelude members are not modelled, so whether `a.m(…)` reaches the same function cannot be told (IP-4) |
| `R` closed, lookup `Ambiguous` and includes `I` | Accepted (E0220 forces it). Typed from the impl |
| `R` closed, lookup `Iface` from `I` | E0199 "`m` is a method of `R`: call it on its receiver, `a.m(…)`" with the safe fix; `Unknown` |
| `R` closed, lookup `Own`: an inherent `m` hides `I`'s (MB-7) | Accepted, typed from the impl item's signature as in the forced row (IP-3, ruled at rev 244) |

On the silent rows an interface parameter that nothing decided becomes `Unknown`, so no
`let` E0210 follows (`let y = Conv.conv(x)` with `x: T`).

An associated function (no receiver) follows the same table with `R.m(…)` in place of
`a.m(…)` (IP-6); but where `R.m` is itself ambiguous, the second `impl` has MB-9's E0220
and the path is `Unknown` and silent (one root cause).

**E0240's index is complete** when `I` is a package interface (any impl must sit in `I`'s module
or `R`'s, E0231) or `R` is a closed package type (a prelude interface's impl must sit in `R`'s
module). A refinement is judged by its base: `Show.show(p)` with `p: Pct` is silent, and
`Walk.walk(p)` is E0240 only when `Walk` has no impl for `Pct` or `Int`. `Walk.walk("s")` is
E0240 (r1 #4).

**The MB-8 fix** (safe). Built at resolution, one per call site: `member_error`'s once-per-file
key would drop the second site's fix, so a fix-bearing E0199 bypasses it (MB-15 amended).
- `X.m(a, rest…)` → `a'.m(rest…)`: two edits, the callee path to `a'.m`, and the receiver
  argument through to the next argument (or to `)`) deleted. `a'` is the argument's expression
  without its mode marker, in parentheses only for a binary or prefix expression: that is what
  `agl fmt` keeps, since a postfix applies to a whole `if`, `match` or closure, and `5.walk()`
  lexes as `5`, `.`, `walk`.
- `I.f(args)` → `R.f(args)`: the path is rewritten to `R` as this file writes it, when `R` is a
  package type of this module or of a module this file imports; else no fix.
- Offered only where the rewritten call checks, since a safe fix brings no new diagnostic:
  - the first argument is positional, and the arguments match the parameters in number and
    label (an interface path's E0200 shape error, or a type path's own check);
  - a type path's other arguments fit the method's parameters (checked by trial unification,
    which binds nothing), and the receiver's lookup reaches the same item;
  - a `mut self` receiver is a place that can change (a name not frozen, or a field of one);
  - the method is not deprecated (MD-4: `b.size()` would be E0170);
  - `R.f` reaches the same impl through the type without its arguments (not for
    `impl Walk for Wrap<String>`);
  - the call is on one line with nothing but `,` and spaces after the receiver: a comment would
    be lost, and a receiver copied from a multi-line call keeps its old indentation;
  - no path call waiting for its `Self` sits inside the receiver: `Rank.zero().cmp(b)` would
    lose the argument that decides it.
- A receiver fix spans two edits, so fixes must be applied whole: `diag::apply_fixes` skips a
  fix any of whose edits overlaps one already taken (`Walk.walk(id(Walk.named(2)))` carries two
  fixes). `agl fix` must use it (FIX-1).

**`I.m` not called** (r1 #5): E0199 "`m` is a method of interface `I`, and a method is not a
value: call it on a value, or wrap the call in `fn(…) { … }`"; an associated function: "…needs
the type that implements `I`: write `T.m`". `Unknown`.

**Receiver modes** (r1 #6, IP-2). The receiver takes no marker, through a path as on a value. On an
accepted path a marker on argument 0 is E0200 "the receiver takes no marker at the call",
except where the marked place cannot change: then E0400 alone (T-22). A `mut self` method
reached through an accepted path runs `mut_receiver` on argument 0's expression (E0400 on a
`let`, as for `a.m()`). The E0199 rows add no marker E0200: their fix drops the marker.

**MB-9** (`types/clash.rs`, ruled at rev 243). For each `impl I for T` of the file, an earlier
impl in package order (`Env::impls`) of another interface that may apply to the same type (equal
keys whose targets fit, or a blanket impl) and also declares an associated function `f` with no
`self` makes this `impl` E0220 at its interface: "`f` is an associated function of both `I1` and
`I2` here, and no call could choose between them: rename one", with the earlier impl related
when it is in the same file. `T.f(…)` and `I.f(…)` then report nothing at the call.

**E0220 through a type.** `type_member`'s ambiguous case said "rename one" for every
call; an associated function now has nothing at the call (MB-9), and a method gets "`cmp` is a method of both `Ord` and `Rank`: call it as
`Ord.cmp(…)` to choose", as on a value.

## Errors and recovery

| Code | When | After it |
| --- | --- | --- |
| E0199 | `I` declares no `m` ("interface `Walk` has no method `nope`"); a law ("`tidy` is a law of `Walk`: the test runner checks it, nothing calls it"); `I.m` not called; second spelling (with fix) | `Unknown`; arguments still typed |
| E0240 | `Self` does not implement `I` | `Unknown` |
| E0210 | Nothing decides `Self` | `Unknown` |
| E0200 | An argument or result against the interface signature or the impl's; a marker on the receiver | As for any call |
| E0400 | `mut self` through an accepted path on a receiver that cannot change | As for `a.m()` |

A private interface from another module keeps the scope walk's E0197 and gets nothing more.
`Box.size(b)` on a deprecated method stays E0199 with no fix (MD-4): a safe fix must not bring
a new diagnostic, and `b.size()` would be E0170.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| IP-1 | `Self` of an associated function reached as `I.f(…)` | Inferred from the arguments and the expected type (DOC-SPEC 6's type-argument rule; r1 #1); E0210 only when nothing decides it |
| IP-2 | Marker on the receiver through a path (`Bump.bump(mut c)`) | None: DOC-SPEC 5 says the receiver takes no marker. A marker is E0200; E0400 on a frozen receiver |
| IP-3 | **Ruled at rev 244.** `Ord.cmp(a, b)` where `a`'s type has an inherent `cmp` (MB-7: inherent wins) | DOC-SPEC 5: an interface path is the way to call a function the short form cannot reach, including one an inherent method hides. Accepted, typed from the impl |
| IP-4 | Which `I.m(a)` can be judged when `R`'s members are not all known | E0240 only where the impl index is complete; the second-spelling rows only for a closed `R` (MB-2), a refinement judged by its base. Otherwise silent. `x.show()` on `Int` with a package `Pretty.show` for `Int` is not E0220 today (STD-1) |
| IP-5 | E0240 on a type with a blanket impl (`impl<T: Show> Walk for T`) | Counts as implementing; the bound is slice 009's |
| IP-6 | **Ruled at rev 244.** `I.f(…)` for an associated function, `Self` decided (`let b: Box = Walk.named(2)`) | MB-8 by analogy (INV-8): `Box.named(2)` is the one spelling, so E0199 with the safe fix to it. Where `R.f` does not reach the same impl (a generic type's impl for one argument), `I.f` is the one spelling: accepted. DOC-SPEC 5's sentence names methods "called on its receiver" only |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0027-interface-paths` | Accepts | `Rank.cmp(a, b)` and `Ord.cmp(a, b)` forced by E0220, typed `Ordering`; `m.Rank.cmp(a, b)` through an import; a generic interface whose argument the impl fixes (`Conv.conv(b)` typed `Int` under E0220); a forced `mut self` path on a `var`; `Show.show(3)` and `Ord.cmp(1, 2)` silent (IP-4); a type parameter receiver silent; a blanket impl (IP-5); `let y = Conv.conv(x)` with `x: T` (no E0210); `Show.show(p)` and `Walk.walk(p)` on a refinement over `Int` with `impl Walk for Int`; `Walk.walk(5)`, a tuple receiver. two interfaces' associated functions of one name on different types (MB-9); `Ord.cmp(a, b)` beside an inherent `cmp`, typed from the impl (IP-3); `Labeled.labeled("a")` on `Pack<Int>` (IP-6) |
| `check/1064-ambiguous-method` (MB-9) | Rejects | E0220 at `impl Titled for Score`, none at `Score.named("x")` or `let t: Score = Named.named("y")` |
| `check/1064-ambiguous-method` (edited) | Rejects | `Version.cmp(a, b)` points to `Ord.cmp(…)`; `Ord.cmp(a, b)` now typed |
| `check/1063-unknown-type-member` (rebless) | Rejects | `Sized.len(s)` gains its fix `s.len()` |
| `check/1069-deprecated-method-call` (unchanged) | Rejects | `Box.size(b)` keeps no fix (MD-4) |
| `check/1074-interface-path-second-spelling` | Rejects | E0199 with fix: `Walk.walk(b)`, `Box.walk(b)` (a type path to an interface method), `Ord.cmp(v, w)` with one `Ord` impl, `Money.percent(m, 25)`, `m.Coin.half(c)`, two sites in one file, a receiver bare (`if`) and in parentheses (`b + b`), a marker dropped, `let b: Box = Walk.named(2)` → `Box.named(2)` (IP-6); no fix: `Money.percent(5, 25)` (no E0200), a labeled first argument |
| `check/1075-interface-unknown-member` | Rejects | E0199: `Walk.nope(b)`, `Ord.nope(a)`, a law, `let f = Walk.walk`, `Walk.named` as a value |
| `check/1076-bound-not-met` | Rejects | E0240: `Rank.cmp(c, d)` for a package type with no impl, `Walk.walk("s")` (r1 #4), `Show.show(c)` for a package type, `Walk.walk(p)` on a refinement with no impl for it or its base. Only E0197 for a private interface from another module (`m.Hidden.go(b)`) |
| `check/1077-interface-path-infer` | Rejects | E0210 `let x = Named.named("x")` and a method path whose receiver is undecided; E0200 for `let s: String = Conv.conv(b)` against the impl's `Int` (r1 #3), a marker on the receiver (IP-2); E0400 alone for a forced `mut self` path on a `let`, marked or not (T-22) |

## Review

- spec-reviewer (review, f864c8b): fix-then-ship. MAJORs fixed: no receiver fix where the
  rewritten call would be E0400 (`mut self` on a frozen receiver) or E0200 (a type path's
  other arguments), nor an `R.f` fix the type cannot reach (`Wrap<String>`); tuples judged for
  a package interface (`Walk.walk((1, 2))` is E0199 with its fix). MINORs fixed: no fix for a
  multi-line call; MB-9's pin cited as 164; the labeled pin no longer deduplicated; E0240's
  wording for an associated function; "call it on its receiver".
- rust-reviewer (review, f864c8b): fix-then-ship. BLOCKER fixed: a fix dropped a comment
  after the receiver. MAJORs fixed: two-edit fixes applied whole (`diag::apply_fixes`, unit
  test); an associated function's E0210 waits for its statement, so it no longer depends on
  argument order. MINORs fixed: no fix on an arity or label error; the prelude interface names
  come from one table; pins for a comment, a nested path, a closure, a labeled first argument
  and an unimportable type. The deprecated branch through an interface path was dropped as
  unreachable (MD-1).
- MB-9, ruled mid-review at rev 243, added in 9b81142 (`types/clash.rs`), reviewed in round 2.
- spec-reviewer (review r2, 6ce1b84): fix-then-ship. One MAJOR, fixed: `I.f(…)` where `R.f`
  cannot reach the impl (`impl Named for Wrap<Int>`) was E0199 pointing to a spelling that is
  itself E0199; it is now accepted (IP-6, pinned in 027 and 174).
- rust-reviewer (review r2, 6ce1b84): fix-then-ship. One MAJOR, fixed: a statement inside a
  block in a later argument flushed an earlier argument's deferred path call, giving a false
  E0210 and a fix that kept it. Each deferred call now carries its frame depth and waits for its
  own statement (pinned in 174's `extra.agl`).
- IP-3 and IP-6 ruled at DOC-SPEC rev 244, after round 2: an inherent shadow's interface path is
  now accepted (`Grade` in 027). Not re-reviewed: `Found::Own` now reuses `forced`, and `forced`
  checks the receiver marker only for a method.
- spec-reviewer (design, 12fc9ba): fix-then-ship. MAJORs fixed: the second-spelling rows only
  for a closed `R`, never for an open member set (`Sized.len(s)` on `String`); a refinement
  judged by its base for E0240; IP-6 named for associated functions; rejecting pins for a type
  path to an interface method, a prelude interface's second spelling, a private interface, the
  refinement rows, a method path's E0210. MINORs fixed: IP-3 put with MB-7's re-reading; the
  shadow message suggests nothing; E0400 alone on a frozen marked receiver (T-22); free
  interface parameters `Unknown` on silent rows; MB-15 amended; `5.walk()` unwrapped; MB-9's
  pin recorded as open; case 027 renumbered.
