# 16. Open items

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

This draft had to choose where the brief leaves a question open. Each choice below is a default, not a finding.

| Brief question | This draft assumes | Cost of reversing |
| --- | --- | --- |
| 3. Is value semantics enough? | Yes. No reference type exists | Low. A restricted reference type can be added |
| 4. Explicit conformance | Explicit `impl` | Low |
| 5. Cancelling CPU-bound code | Explicit `io.checkpoint()` | Low. Compiler-inserted checks can be added |
| 6. Where refinements stop | Intervals on every integer type; literals only for the rest | Low |
| 7. Error sets | Declared, closed unions. A module may wrap `Cancelled` | High. Every fallible signature |
| 8. Mixed-type arithmetic | None. Named methods instead | Low. A `Scale` interface can be added |
| 9. Reference-counting cost | Counting, with in-place update, views and storage shared between tasks (section 10). Other optimizations are unspecified | None. Not observable |
| 10. Performance signal | `@noalloc`, `@budget` and copy reports | Low |
| 11. Task groups as arenas | Not in 0.1 | None. Not observable |
| 12. Service form | Library code in `std.service`, provisional | Low |
| 13. Journaled replay | Not in 0.1 | Low |
| 14. Capabilities or effects | Capabilities as parameters, second-class | High. Every effectful signature |

Questions 1 and 2 are settled by measurement at gate G1, not by a specification.

**Additions beyond the brief.** Thirty-seven rules here have no counterpart in the brief and deserve a human decision:

1. A duration is an ordinary library type, `time.Duration`, built with functions such as `time.ms(800)`. The language has no duration literal and `Duration` is not in the prelude. An earlier draft had `800ms`; the user removed it on 1 December 2026 as magic parsing that invites more.
2. `;` separates positional parameters from labeled ones. Two positional parameters cannot share a type, and a `Bool` is always labeled.
3. Capabilities and tasks are second-class, and a closure never captures a capability.
4. `Int` is a 64-bit integer, overflow is a trap, and the sized integer and float types are built in (section 4). An earlier draft gave `Int` arbitrary precision so that arithmetic could not fail. The user reversed that on 1 December 2026: it cost performance, and a loop counter could rarely be proved to fit a range.
5. `Io` splits into narrower capability types, including `Console`.
6. Resources are linear, with an abandon action that runs on `?`, traps and cancellation.
7. Channels are bounded, and there is no unbounded form.
8. A task left unjoined is cancelled when its group's body returns.
9. There are no match guards, no type aliases and no inline refinements.
10. Handles are created only with a capability, so a pure function cannot make a channel or a locked cell.
11. Iteration has no interface. A pure sequence is a lazy `Seq<T>` value, and an effectful source is pulled with `while let Some(...)`. The alternative is an iterator interface with static dispatch, which would need default methods and opaque result types to be usable. The user chose the lazy sequence type on 30 November 2026, as simpler to understand.
12. `Data` is a marker interface that the compiler implements, so that generic code can ask for `==` and the other built-in operations.
13. Copies are specified. Section 10 lists every operation that may copy a buffer. `String` and `Bytes` slices are views, storage is shared between tasks instead of deep-copied, `read_into` reuses a buffer, and tools report copies. The user asked for these on 30 November 2026.
14. C bindings are defined, and off by default. A `foreign fn` carries only scalars, buffers and opaque handles, and section 8 lists the guarantees that stop at the boundary. A build with no foreign grant is pure: one static file with no C code outside the runtime.
15. Every `Err` carries a return trace, recorded at its origin and at each `?` that passes it up (section 9). It replaces hand-written wrapping for the question of where an error came from. The user asked for it on 30 November 2026, from Appendix H.
16. `find_cause<T>()` finds a wrapped error of a given type anywhere inside an error value, and is rejected when that type cannot occur (section 9). The user asked for it on 1 December 2026.
17. An interface method may be called on a union when every member implements the interface (section 9). The user asked for it on 1 December 2026.
18. `guard let` binds the success of an `Option` or a `Result` or leaves the enclosing scope (section 7). It follows Swift's `guard`, and adds a name for the error in the `else`. The user asked for it on 1 December 2026.
19. `@deprecated` retires a function and gives every caller a fix taken from the function's own body (section 5). The user asked for deprecation on 1 December 2026, and the first form was a `deprecated use` clause after Swift's `renamed:`, which could express a rename and nothing else. On 9 December 2026 the user asked for migrations in the manner of Go's `go:fix inline`, and for such features to stop adding keywords. Attributes are the answer to both.
20. A plain string literal is a constant, an `f` literal embeds values, and a `"""` block is the one way to write several lines (section 1). An earlier draft interpolated every literal and allowed one line only. The user changed this on 1 December 2026, after a review against the agent and readability goals.
21. Tests are ordinary functions that take a `Test` capability and live in sibling `_test.agl` files (section 12). There is no `test`, `expect` or `forall` keyword. An earlier draft put test blocks inline after each function. The user changed this on 3 December 2026. A test's name starts with test\_; the user added that on 6 December 2026, so that a helper that takes only a Test is not run as a test.
22. A function body with statements returns with `return`; only a single-expression body returns its expression (section 7). An earlier draft returned the final expression of any body. The user changed this on 3 December 2026, for readability.
23. Every name from another module is written with one qualifier token, an import says where it comes from by its first segment, a clash is settled with a guarded `as` alias, and packages are pinned in a protected lock file (section 3). The user set the one-token rule on 3 December 2026.
24. A program learns its operating system and processor only from `io.env.platform()`, as closed sum types; there is no conditional compilation (section 13). The user approved this on 4 December 2026.
25. Randomness is two types in `std.rand`: `rand.Secure`, built on the `Rand` capability, which has only `bytes`; and `rand.Seeded`, a pure value (section 13). An earlier draft had one `Rand` with `int`, `float` and `bytes` and did not say which kind it was. The user asked for the split on 5 December 2026.
26. A resource is the authority to act on the one thing it names. Its methods take no capability, and a function with a resource parameter is not pure (sections 8 and 10). Streams are built on two interfaces in `std.stream` (section 13). An earlier draft passed the capability to every call on a file or a connection. The user changed this on 5 December 2026.
27. `select` is a language form over channel operations, with guards. Timers are channels, and a blocking read goes behind a channel (section 11). An earlier draft had no select. The user asked for it as a language change on 5 December 2026 and for channel-only arms on 6 December.
28. A resource releases itself unless its type declares `requires`, and `defer` states a finishing call where the resource is acquired (section 10). An earlier draft required an explicit finishing call for every resource on every normal path. The user called that cleanup a gap on 5 December 2026.
29. A loop may carry a label, and a `break` or `continue` that leaves through a `match` or a `select`, or that acts on an outer loop, must name its loop; `for { }` is the loop with no condition (section 7). An earlier draft had no labels and wrote `while true`. The user asked for both on 6 December 2026, after seeing generated code that mixed a bare `break` with a flag variable inside a `select`.
30. A conversion that cannot lose information is written as the target type applied to the value, as in `Int32(small)` (section 4). An earlier draft sent every conversion through `Int`, so that widening an `Int8` to an `Int32` returned an `Option` that was never `None`. The user asked for the lossless form on 6 December 2026.
31. A diagnostic is identified by a name such as `match-arms-not-exhaustive`, and not by a number (section 14). Earlier drafts numbered every diagnostic and carried the name as a second field. The user asked for names on 8 December 2026: a number tells a model nothing, because no model has seen it.
32. A range between two bounds is written `a..<b` or `a..=b`, and a bare `a..b` is an error (section 7). An earlier draft followed Rust, where `..` leaves the end out. The user changed this on 8 December 2026, because `..` includes the end in other languages and the difference is an off-by-one error that compiles.
33. An attribute is a line that starts with `@` above a declaration, from a closed list: `@deprecated`, `@noalloc` and `@budget` (section 5). Earlier drafts gave each of these a reserved word. The user asked on 9 December 2026 that features of this kind stop adding keywords.
34. Shadowing is allowed, except for a name already bound in the same block (section 7). The brief and earlier drafts forbade all shadowing. The user removed the rule on 9 December 2026, because adding a function or an import to a module could break a local elsewhere in it.
35. Canonical form is reported only by `agl check`; `agl test`, `agl run` and `agl build` accept a file in any layout (section 14). The brief has the compiler check it. The user changed this on 9 December 2026: layout is validation of the text, not part of the program.
36. Every contract clause has a status that says whether it is proved or only tested, generated integers cover the whole range and the constants in the code, and `agl oracle-diff` lists a weakened contract, refinement or test for a person to approve (sections 3 and 12). The user asked for these on 1 January 2027. The brief protects only whole files.
37. Access is limited in the types (section 8). Files, the network and the console have narrower types, such as `FsRead`; a capability type names the few capabilities a function, a task or `main` receives in place of `Io`; and a C function takes `Foreign`. An earlier draft had one type for each, whose limits showed only at run time, and every task received a whole `Io`. The user asked for this on 1 January 2027: a library must not gain access that its caller lacks, and that belongs in the language, not in the manifest. The compiler does not have it yet.

**Known gaps.** An implementer will have to settle these, and should record each choice in the conformance suite:

- The full syntax of `matching` patterns.
- A proof command is not in 0.1 and is not decided. `agl prove` would try to prove the clauses of one function with a solver, on request and never as part of `agl check`, `agl test` or a build, so that no solver runs in the loop. A failure would name the inputs that break the clause, and no answer would leave the clause `sampled`. It is worth trying only if agents turn out to write exact contracts, since a prover cannot report a mistake the contract allows. The proposed measure, not yet agreed, is that their contracts reject at least half of the versions made by changing one operator or constant.
- Default limits for call depth and heap size.
- The contents of `agl guide`.
- The `std.service` and `std.sql` interfaces.
- Version ranges and a registry for dependencies; 0.1 pins exact revisions. Also TLS and time zones.
- A cryptography module. The brief promises one in the standard library; 0.1 has only secure randomness, in `std.rand`, with no hashing, signing or encryption.
- Trace and log context carried by `Io`, which the brief's request-context rule calls for.
- Callbacks from C, structs passed by value and variadic functions. In 0.1 each needs a C shim.
- A profiling command. The brief promises CPU and allocation profiles from the toolchain.
- Which library functions are marked @`noalloc`. Section 13 does not yet show it.
- A `Log` method that records an error's return trace, and whether `http.serve` logs the trace of a failed handler.
- The interface of `std.big`, and 128-bit integer types, which 0.1 leaves out.
- A shared interface for `rand.Secure` and `rand.Seeded`, so that one generic function accepts either. Their receivers differ, `self` and `mut self`, and an interface method has one.
- The resource rules of section 10 are argued from ownership and need a case-by-case check against the resource diagnostics: self-release, a resource as a type argument, `mut self`, and lending to a function literal. `isolate` and `task.each` do not lend, because a trap or a second task could leave the resource half-used.
- A form of `proc.run` that returns the child's output as a reader, and `Console` as a stream, are not designed.
- A selector value for a set of channels built at run time.
- Where an old number covered several causes, the name each rule now cites was chosen by reading the rule, and two of those choices are guesses: `type-value-mismatch` for `old(result)` and for a name bound inside `ensures` (section 12).
- Section 15, compiled backend: a runtime-only dialect, so that the runtime can be written in AGL (#705); native x86-64 timings; the shape of `Map` and `Set` nodes (balanced how, and how wide); the allocator.
- `Seq.range` and `Seq.count_from` take `Int` only. A range over another integer type can be written in a `for` header, in a pattern and in a refinement, but not yet as a sequence value.
- `agl query find` has no stated rule for ranking close matches beyond trying `Option` and `Result` first, and no limit on how many it lists.
- A deprecated type has no automatic fix, because there are no type aliases. A renamed type must be migrated by hand or with `agl refactor`.
- Migrations for changes to the language itself, such as the bare `a..b` range, are not designed. They would be tied to a language version in `agl.toml`.
- The rule that decides when replacing a call with a deprecated function's body is a safe fix is argued, not proved.
- A `Trap` is a plain record, so code can build one by hand and call `raise` on it. Whether that is allowed, or `raise` should accept only a trap that `isolate` returned, is not decided.
- What `http.serve` and `net.serve` answer and log when a handler traps, and a way for a service to supply its own response.
- Three diagnostic names are not yet in the table of section 14: `contract-invariant-violated`, `contract-trap-forbidden` and `call-update-rest-unused`.
- Type invariants and record update are limited to record types. A variant of a sum type has neither. Which library functions are marked `@notrap` is not listed.
- A program cannot declare a function that accepts any capability type, as `task.each` does (section 11). A helper that only waits takes a `TaskScope`; one that runs a caller’s body in tasks has no form yet.
- `std.collections` is provisional. `Heap` has no form ordered by a key or largest first, and no graph type is given.
- `Map` and `Set` became hash tables on 22 December 2026. Passages written for the tree map need a check: the Copies table in section 10, any example or conformance case that relies on key order, and the `// T: Ord` note on `Seq.to_set`, which should read `T: Data`. Whether the table is flat or a hash trie is left to the spike.
- `impl` blocks were removed on 23 December 2026 (section 5). Open points: the names `type-impl-member-private`, `type-method-misplaced` and `type-method-duplicate` are new and are not in the table of section 14; `type-impl-pub-forbidden` and `type-associated-function-ambiguous` no longer have a rule, and `type-impl-member-unknown` and `type-impl-parameter-unused` need a review. A method cannot be declared for one instance of a generic type, such as `List<Int>` alone. A library can no longer give a built-in type one of its interfaces unless the type already has the methods; it wraps the type. Whether a refinement may redeclare a method of its base is settled here as an error and was not discussed. `agl fix` needs a rewrite that turns an old block into top-level methods and an `impl` line.
