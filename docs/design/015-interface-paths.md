# 015: Slice 008h, interface-path calls

**Implements:** DOC-SPEC 5 (method lookup: "Two candidates are error E0220; write `Ord.cmp(a, b)`
to choose. Otherwise a method is called on its receiver: reaching it through a type or interface,
as in `Money.percent(m, 25)`, is error E0199, and its safe fix writes `m.percent(25)`"; a receiver
"takes no marker at the call"), 6 (an interface is not a type; one impl per interface and type,
"whatever the arguments"; E0231 coherence; E0240; type arguments inferred from the arguments and
the expected type, else E0210). **Picks up:** MB-8 (ruled), design 013 review r1 findings 1–7.
**Leaves:** MB-9 (unruled). **Status:** draft

## Scope

| In (008h) | Out |
| --- | --- |
| `I.m(…)`, `m.I.m(…)` and the prelude interfaces (`Ord.cmp(…)`, `Show.show(…)`, …) typed from the interface's signature with `Self` inferred | Bounds on type parameters, E0240 at generic calls, E0230, E0231 themselves, impls checked against interfaces: slice 009 |
| E0199 for a member the interface does not declare, a law, or `I.m` used as a value | Interface paths whose receiver is a type parameter (`Walk.walk(x)` with `x: T`): slice 009, silent here |
| E0240 when `Self` is decided and does not implement `I`, where the impl index is complete | Prelude interfaces on prelude and std types (`Show.show(3)`): STD-1, silent |
| E0210 when nothing decides `Self` | Moves through `take self` (flow checks) |
| MB-8: E0199 with a safe fix for `I.m(a, …)` and `T.m(a, …)` that are second spellings of `a.m(…)`; `T.f(…)` for `I.f(…)` on an associated function | Any choice for MB-9 (E0220 between associated functions) |
| E0220 through a type (`Version.cmp(a, b)`) points to the interface path for a method, "rename one" only for an associated function | |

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

**Resolution of `I.m(a, …)`** (`R` the type of `Self`; "lookup" is `Env::member(R, m, call)`,
which already falls back to a refinement's base, so `impl Walk for Int` serves `p: Pct`, r1 #7):

| `R` / lookup | Result |
| --- | --- |
| `Unknown`, a type parameter | Silent; result from the interface signature |
| Undecided (a variable that is not a literal's) | E0210 "cannot infer which type's `m` this calls: write it through the type, as `T.m(…)`" (associated function), or through the receiver. A literal variable defaults first |
| Index incomplete: `R` not a package type and `I` a prelude interface; or `R` not a package type and `m` is a prelude interface method name (an unmodelled prelude impl could make `a.m` ambiguous) | Silent; result from the interface signature |
| `R` has no impl of `I` (blanket impls count until slice 009) | E0240 "`R` does not implement `I`", no fix; `Unknown` |
| Lookup `Ambiguous` and includes `I` | Accepted (E0220 forces it). Typed from the impl |
| Lookup `Iface` from `I` | E0199 "`m` is a method of `R`: call it on its receiver, `a.m(…)`" with the safe fix; `Unknown` |
| Lookup `Own`: an inherent `m` shadows `I`'s (MB-7) | E0199, no fix: `a.m(…)` calls a different function (IP-3, for the user); `Unknown` |

An associated function (no receiver) follows the same table with `R.m(…)` in place of
`a.m(…)`; but where `R.m` is itself ambiguous (MB-9) the path is left as today, `Unknown` and
silent, and pinned as open.

**E0240's index is complete** when `I` is a package interface (any impl must sit in `I`'s module
or `R`'s, E0231) or `R` is a package type (a prelude interface's impl must sit in `R`'s module).
`Walk.walk("s")` is E0240 (r1 #4).

**The MB-8 fix** (safe). Built at resolution, one per call site: `member_error`'s once-per-file
key would drop the second site's fix, so a fix-bearing E0199 bypasses it.
- `X.m(a, rest…)` → `a'.m(rest…)`: two edits, the callee path to `a'.m`, and the receiver
  argument through to the next argument (or to `)`) deleted. `a'` is the argument's expression
  without its mode marker, in parentheses unless it is postfix-safe (a name, a field, a call, an
  index, a parenthesised expression, a string, list or tuple literal); a number literal is
  wrapped (`(5).m`).
- `I.f(args)` → `R.f(args)`: the path is rewritten to `R` as this file writes it, when `R` is a
  package type of this module or of a module this file imports; else no fix.
- Withheld when the first argument is labeled or missing, or (type path) its type does not fit
  `T`; or when the lookup on the rewritten form would not reach the same item.

**`I.m` not called** (r1 #5): E0199 "`m` is a method of interface `I`, and a method is not a
value: call it on a value, or wrap the call in `fn(…) { … }`"; an associated function: "…needs
the type that implements `I`: write `T.m`". `Unknown`.

**Receiver modes** (r1 #6, IP-2). The receiver takes no marker, through a path as on a value. A
marker on argument 0 is E0200 "the receiver takes no marker at the call". A `mut self` method
reached through an accepted path runs `mut_receiver` on argument 0's expression (E0400 on a
`let`, as for `a.m()`).

**E0220 through a type.** `type_member`'s ambiguous case says "rename one" only for an
associated function; a method gets "`cmp` is a method of both `Ord` and `Rank`: call it as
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
`Box.size(b)` on a deprecated method is E0199 with the fix; the rewritten `b.size()` is then
E0170 (MD-4's reason changes, the outcome does not).

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| IP-1 | `Self` of an associated function reached as `I.f(…)` | Inferred from the arguments and the expected type (DOC-SPEC 6's type-argument rule; r1 #1); E0210 only when nothing decides it |
| IP-2 | Marker on the receiver through a path (`Bump.bump(mut c)`) | None: DOC-SPEC 5 says the receiver takes no marker. A marker is E0200; E0400 on a frozen receiver |
| IP-3 | **For the user.** `Ord.cmp(a, b)` where `a`'s type has an inherent `cmp` (MB-7: inherent wins) | MB-8's literal rule: E0199, since E0220 does not force it. No fix exists, because `a.cmp(b)` calls the inherent method, so outside generic code the interface's method has no spelling. Alternative: accept, since it is not a second spelling of anything |
| IP-4 | Which `I.m(a)` can be judged against an incomplete impl index | Only where every interface that could supply `m` for `R` is in the package's index (above); silent otherwise. `x.show()` on `Int` with a package `Pretty.show` implemented for `Int` is not reported as E0220 today (STD-1) |
| IP-5 | E0240 on a type with a blanket impl (`impl<T: Show> Walk for T`) | Counts as implementing; the bound is slice 009's |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/026-interface-paths` | Accepts | `Rank.cmp(a, b)` and `Ord.cmp(a, b)` forced by E0220, typed `Ordering`; `m.Rank.cmp(a, b)` through an import; a generic interface whose argument the impl fixes (`Conv.conv(b)` typed `Int` under E0220); a forced `mut self` path on a `var`; `Show.show(3)` and `Ord.cmp(1, 2)` silent (IP-4); a type parameter receiver silent; a blanket impl (IP-5); `let s: Score = Named.named("x")` left open (MB-9) |
| `check/164-ambiguous-method` (edited) | Rejects | `Version.cmp(a, b)` points to `Ord.cmp(…)`; `Ord.cmp(a, b)` now typed |
| `check/163-unknown-type-member` (rebless) | Rejects | `Sized.len(s)` gains its fix `s.len()` |
| `check/169-deprecated-method-call` (rebless) | Rejects | `Box.size(b)` gains its fix |
| `check/174-interface-path-second-spelling` | Rejects | E0199 with fix: `Walk.walk(b)`, `Money.percent(m, 25)`, `m.Money.percent(m, 25)`, two sites in one file, a receiver in parentheses (`if`, a binary, a number), a marker dropped, a refinement receiver of `impl Walk for Int` (r1 #7), `let b: Box = Walk.named(2)` → `Box.named(2)`; no fix: `Money.percent(5, 25)` (no E0200), a labeled first argument, an inherent shadow (IP-3) |
| `check/175-interface-unknown-member` | Rejects | E0199: `Walk.nope(b)`, `Ord.nope(a)`, a law, `let f = Walk.walk`, `Walk.named` as a value |
| `check/176-bound-not-met` | Rejects | E0240: `Rank.cmp(c, d)` for a package type with no impl, `Walk.walk("s")` (r1 #4), `Show.show(c)` for a package type |
| `check/177-interface-path-infer` | Rejects | E0210 `let x = Named.named("x")`; E0200 for `let s: String = Conv.conv(b)` against the impl's `Int` (r1 #3), a marker on the receiver (IP-2); E0400 for a forced `mut self` path on a `let` |
