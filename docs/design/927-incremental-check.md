# 927: re-check only what an edit affects

**Implements:** nothing normative: DOC-SPEC sets no rule on incremental checking. Rests on DOC-SPEC 5
("Every function signature is fully annotated") and INV-4; must not weaken INV-10. Budgets: evaluation plan,
part 2 (proposed, not confirmed). **Pitfalls:** none listed. **Status:** reviewed

## Scope
`agl check`, `agl test`, `agl run` and `agl build` reuse the two costly per-file results of the last run: the
format check and the type pass. Everything else runs every time. Not here: the test cache, incremental code
generation, skipping the reads and parses, `agl fix`, `agl query`, `agl api` (these run uncached).

## Where the time goes
100,000 lines, `agl check`, Apple M1 Max, minimum of five runs, ms. The issue's table timed the lowering path,
which skips the format check, so `agl check` is slower than it says.

| Phase | plain | templated | modules | wide | Kept |
| --- | --- | --- | --- | --- | --- |
| read files | 18 | 24 | 334 | 18 | |
| parse | 64 | 75 | 71 | 72 | |
| format check | 311 | 381 | 331 | 339 | yes |
| names, imports, scope | 47 | 58 | 324 | 50 | |
| declared types | 10 | 15 | 14 | 11 | |
| type pass (bodies, flow, contracts) | 388 | 578 | 366 | 511 | yes |
| cross-file checks | 16 | 26 | 27 | 16 | |
| lowering and constants | 64 | 41 | 62 | 71 | |

- In `modules`, 260 of the 291 ms of scope is one line: `scope::check_file` finds the deepest module path of
  the whole package again for each file. It is found once per run instead. That alone puts the lowering
  path, which experiment 2 (#921) timed at 1,157 ms, under one second.
- A prototype codec loads every file's type-pass result in 9 to 25 ms from 0.8 to 1.5 MB. So those results
  are kept, and lowering, which is cheap and numbers functions across the whole program, is not.

## Design
**Unit: the file.** `types::check_file` already types one file into `(Laws, Reach, Facts)`.

**Store: one file per package in the user's cache directory**, read whole at the start and written whole at
the end when it changed (IC-1). A long-lived process would add a protocol and a stale-state risk for the
10 ms it saves. `agl_check::cache::Cache` is pure: `Cache::read(&[u8])`, `Cache::write() -> Option<Vec<u8>>`
(`None` when nothing changed). `agl` does the I/O in `crates/agl/src/cache.rs`. `run_program` takes
`Option<&mut Cache>`; the dependencies' own runs share it, since entries are found by content.

**Keys**, 128 bits, from two differently prefixed `DefaultHasher`s:
- *format*: the text. The entry is the key alone: `fmt::check_file` returned `Ok` with nothing in it.
- *header* `H`, made just before the type pass: the root's raw manifest; each member's name, directory and
  handles with the package each names, sorted; then for each unit in order (dependencies and doc-example
  units too) its package, path, kind and its text outside ordinary function bodies, for a doc-example unit
  without its empty lines, which stand for the original's; then every set in `Env` that the declaration
  passes filled (`bad_bounds`, `cyclic`, `endless`, `too_large`, `deep_uses`, `mismatched`), sorted, by unit
  and rank (below). Those sets are in `H` because `bad_bounds` can follow a body: scope reports an unknown
  `lib.secret` once a file, so its use in a body hides the one in a bound. An ordinary body is
  the `Block` of a `FnDecl` without `@deprecated`. So constants, refinement bounds, contract clauses, law
  bodies, attributes, imports, comments between declarations and `@deprecated` bodies are all in `H`.
- *types*: `H`, the unit's index, its text.

An edit to anything in `H` re-types the package, about a second at 100,000 lines and inside the five-second
budget, so there is no dependency graph to get wrong.

**What is stored.** A file's types entry exists only when its scope and type passes reported nothing, so no
diagnostic is ever stored, and a file with one is typed again each run. It holds a flag for whether the pass
judged `format` spellings (`Env::format`): `agl check` accepts only an entry with it set, and replaces one
without. `agl test` accepts either.

**Positions.** `Item` (`node`, `owner`), `ParamId` (`owner`) and `RefineOf::Pkg` and `Reach::Refine` (`decl`)
name a declaration by unit and syntax node, and a body edit in that unit moves both nodes and spans. The
codec writes the unit, the node's rank among that unit's nodes outside
ordinary bodies, and `Item::span` relative to the node's start. Equal `H` means equal ranks. Every reference
is written this way, the file's own included. A node with no rank means the entry is not stored. All other
node ids, binding ids and spans in `Facts`, `Reach` and `Laws` are the file's own, whose text is in the key.

**Codec.** Written by hand, since `Ty` holds `&'static str` and `Rc<str>`; each entry has its own string and
type tables, a type naming only earlier ones, so decoding does not recurse. Encoding destructures `Facts`
exhaustively: a new field does not compile until it is stored. Decoding is total and returns `Option`.
`&'static str` values come from a leaking interner, one copy per distinct name.

**Passes that look across files or functions**, all run every time on the (kept or new) results: constant
cycles (`types::consts`), instantiation cycles (`inst_cycle`), `@noalloc` instances, `law_data`, unused imports
and import cycles (`imports::finish`), `test_fns`, foreign grants, and compile-time evaluation. The type pass
itself reads other files only outside ordinary bodies. One reader of bodies crosses files:
`deprecate::build` with `inline::migration`, whose bodies are in `H`.

**Lowering** reads the kept `Facts` as it reads new ones, so `agl test` gains what `agl check` gains except the
format check, which it never ran.

## Errors and recovery
No new diagnostic. The file is a magic number, the build id, the entries and a checksum of all of it. A wrong
magic, build id, checksum or length gives an empty cache. An entry that does not decode is a miss. A read or
write that fails is ignored in silence: the answer is right without it. Writes go to a temporary file in the
same directory, then rename, so two runs at once leave one whole file. A run in which some file
of the root does not parse never reaches the names pass: it leaves the types entries as they were and adds none.
A dependency's own check that stops there costs only that dependency's entries. Decoding an entry copies at most
2^20 parts of types, strings included, so a forged one cannot use memory without bound; the writer counts alike
and stores none past it.

The build id is a hash, made by `crates/agl-check/build.rs`, of the sources of `agl-check`, `agl-syntax` and
`agl-ir`, the embedded `crates/agl-check/std/*.agli`, `Cargo.lock` and `rustc -vV`, with `rerun-if-changed` on
each. `CARGO_PKG_VERSION` does not change between development builds.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| IC-1 | Where kept results live | `$AGL_CACHE_DIR`, else `$XDG_CACHE_HOME/agl`, else `~/Library/Caches/agl` on macOS and `~/.cache/agl` elsewhere; file `check-<hash of the package's absolute path>`. Not in the package: a cloned package could then bring a forged cache that hides its errors, and checking would write into the tree. `AGL_CACHE_DIR` set and empty turns it off |
| IC-2 | Which packages | Those with 64 KiB of source or more, dependencies included. Below that a full check takes about 25 ms |
| IC-3 | Growth | A write removes the files it could have made (`check-` and 16 hex digits, and the temporary file of one) in the directory not written for 30 days |
| IC-4 | What a hit may change | Nothing a user sees: report, order, exit status and program equal a run without the cache |

## Test plan
No rule or code is added, so no conformance case; the tests are Rust.

| Test | Pins |
| --- | --- |
| `agl-check/tests/cache.rs` edit series | After each edit, warm report and program equal scratch's, for check and lower. Edits: grow a body above other declarations, shrink it, rename a local, add, change and fix an error in another module, change a signature, a constant used in a refinement bound, an `@deprecated` body, an import, add and delete a file, break and mend the syntax |
| same, counts | For check and for lower: a body edit types one file and formats at most one; a signature edit types all; no edit, none. In a file with a doc example a body edit types two units. Red before the build |
| same, bodies seen from afar | A body edit whose error is in a kept file: a constant cycle, an instantiation cycle, a `@noalloc` generic, a bound whose own error a body hides. A kept file's `Pct.of` after a body above `Pct` grows |
| same, dependencies | Swapping two handles in a dependency's manifest; a body edit in a dependency |
| same, modes | An entry from `lower_build` does not stand for `check_build`'s format spellings |
| same, corpus | For each clean package of several files in `conformance/` and `examples/`: fill the cache, grow the first ordinary body of each file in turn, compare warm with scratch |
| same, damage | Empty, truncated at each length of a small cache, one byte flipped at each place, another build id: equal to scratch, no panic |
| `agl/tests/cli.rs` | The file is written under `AGL_CACHE_DIR` for a large package, not for a small one; unwritable directory and `AGL_CACHE_DIR=` still check; a kept file 31 days old goes, `check-links.sh` stays |
| unit, `scope.rs` | The deepest path is computed once |

Timing is measured with `gen.py` from #921 and reported in the PR, not asserted in a test.

## Seen, not filed
- Reading 8,014 small files takes about 330 ms under load, the largest part left in `modules`.

## Review
- spec-reviewer (design, c54e573f): fix-then-ship. 1 BLOCKER (dependency handles not in `H`), 3 MAJOR (`bad_bounds`
  follows bodies; `RefineOf::Pkg` positions; missing tests) and 3 MINOR, all fixed in the note
- spec-reviewer (review, 09a801a7): ship. 1 MINOR (a broken dependency kept the root's old entries), fixed
- rust-reviewer (review, 09a801a7): fix-then-ship. 2 BLOCKER (a crafted type table that doubles without bound;
  pruning a user's own `check-*` file), 2 MAJOR (missing tests) and 3 MINOR, all fixed
