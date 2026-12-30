# 1074: build a changed program without compiling all of it again

**Implements:** DOC-SPEC 14 `agl build`, no rule of the language. **Issue:** #1074. **Status:** built

## Scope
`agl build` handed clang the whole program as one module. For the reference program of gate 3
(7,184 lines, 3.5 MB of IR) that is 7.5 s of an 8.4 s release build, after any edit and after
none. This cuts a large module into units, compiles them side by side, and keeps the objects.
The checker's own 0.3 s is not in scope.

It changes no emitted instruction of a program under the size below, and nothing in `agl-rt`, so
the core that BK-159 freezes (memory, counts, checks, scheduler) stays as it was.

## Design
**Where.** `agl-llvm/src/units.rs` cuts the emitted text; `agl/src/build.rs` compiles and links;
`agl/src/cache.rs` (`Objects`) keeps. `agl_llvm::emit` still gives one module.

**When.** From 512 KiB of module text. The largest program of the speed bar has 185 KB, so
clang gets the same bytes for all of them as before. A smaller module is one unit, compiled and
linked in one clang call as before, which wrappers named by `AGL_CLANG` rely on, and nothing is kept:
such a build takes about a second at most.

**What goes where.** A named function, a lambda and a constant go with the module that declares them.
A helper without a name (a release, a compare, a `Seq` thunk) goes with the one module that uses
it, or apart when several do. A module with more than 128 KiB of text is cut by a digest of the names,
into a power of two of parts. What the runtime reads, and the table of locations, are a unit of
their own. Each function is defined once. One of at most 2 KiB is also given to each unit that
calls it as `available_externally`: clang may inline it and emits no copy. What that function calls
in turn is only declared, or a chain of short functions would go to every unit whole.

**Why an edit stays local.** A unit's text must not depend on the rest of the program, and three things did.
- *Names.* `@f12` counts functions. In units a name is a digest: of what the program calls the
  function, or of its text and, eight turns deep, what it refers to. Two with one digest get a
  number each, so a clash costs a compile and never a wrong link.
- *Site numbers.* A call site is an index into `@agl_locs`, written as an immediate. The emitter now
  writes a mark (`At`), which `whole` numbers as before and `split` numbers per unit, from
  a base with room for a power of two of sites. So a new site moves other units' only when its unit
  outgrows its room.
- *Line numbers.* They are in the table alone.

**What is kept.** One object per unit, under a 128-bit digest of the unit's text, clang's
`--version`, path, size and time, its flags, and the variables it reads. The digest covers all that goes into
an object, so nothing has to be invalidated. If a link with kept objects fails, all are compiled again
and replaced.

## Errors and recovery
No new diagnostic. A clang failure is the one line it was. What cannot be read or written in the
cache is passed over.

## Spec gaps
BK-162 to BK-164 in `docs/decisions.md`.

## Measured
Linux x86-64, 4 cores, clang 18, `g3/agl`, `agl build --release`:

| Build | Before | After | Units compiled |
| --- | --- | --- | --- |
| First | 8.4 s | 2.7 s | 51 of 51 |
| Nothing changed | 8.4 s | 0.4 s | 0 |
| A statement added to a function | 8.4 s | 0.5 s | 2 |
| A small function used widely, changed | 8.4 s | 1.0 s | 15 |

On an M1 Max with clang 21: 1.3 to 1.8 s for the first build, from 3.7 s, 0.34 s with nothing changed
and 0.44 s after the added statement.

The program built in units gives the same output for all 139 sample commands. With 160,000 usage
lines added to a sample, three commands took the same user time as built whole, within the spread
between runs (about 5%). Every `agl-run` case, built in units once by hand, passed.

A chain of 2,000 short functions in one module, each calling the next: 2.3 s, from 5.5 s, for 7.6 s
of processor time, from 5.4 s.

## Conformance plan
No rule changes, so no new case.

| Test | Pins |
| --- | --- |
| `build_suite`, `UNITS` | Twelve cases built in units give the same output, status and counts |
| `cli.rs`, `build_compiles_only_the_units_an_edit_changes` | How many units are compiled first, again and after an edit; output and trace equal a build from nothing |
| `cli.rs`, `build_does_without_what_was_kept` | Damaged objects are replaced; no cache directory |
| `gen_suite` | Its longer programs are cut into units, plain and with the sanitizers; a count left out of one is caught |
| `units.rs` | Homes, names, site numbers, one definition each |

## Review
- rust-reviewer (review, 283f9ce9): fix-then-ship. One BLOCKER (small programs lost their one clang call) and 2 MAJOR (short functions inlined through one another; a clang named by a path was not in the digest), all fixed.

## Seen, not filed
None.
