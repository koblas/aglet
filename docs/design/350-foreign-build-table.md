# 350: the `[foreign]` build table

**Implements:** DOC-SPEC 8 rule 3 (reading only), DOC-SPEC 3 (manifest, E0940 as ruled in #439,
DOC-SPEC rev 514). **Issues:** #350 (SI-D2), #439.
**Pitfalls:** INV-11 (no silent bypass of a guarantee). **Status:** built

## Scope

A binding package lists its C sources and libraries under `[foreign]` in its own `agl.toml`
(`sources`, `link`). This slice reads that table strictly, reports a malformed one, and hands the
result to the toolchain. It compiles and links nothing: `agl build` is not built, so that half of
#350 moves to #435 (SI-D3), together with the check that each source file exists.

## Design

- `manifest.rs`: `read_foreign_build(doc: &DeTable) -> Result<ForeignBuild, Diagnostic>`, beside
  `read_grants` and in its style: read from the spanned table that `read` already parses once, not
  through serde `Raw` (which ignores unknown keys). `Manifest` gains
  `foreign_build: ForeignBuild` (empty when there is no `[foreign]` or when it is malformed).
- `ForeignBuild { sources: Vec<String>, link: Vec<String> }`, public in `agl_check`, in written
  order. Invariant: every `sources` entry passes `is_source_path_form`, every `link` entry is one
  plain name (`is_plain_name`, below), and neither list repeats an entry (SI-24).
- `Report` gains `pub foreign_build: ForeignBuild`, the consumer the future `agl build` reads
  (#435). Set from the manifest; empty when the manifest is unreadable.
- No change in `foreign.rs`: E0900 stays about items (SI-22).

Accepted forms:
- `[foreign]` is a table whose keys are only `sources` and `link`, each optional. No table, an
  empty table and `sources = []` all mean no C (SI-24).
- A *plain name* is `[A-Za-z0-9_][A-Za-z0-9_.+-]*`: never a flag (`-`), a response file (`@`),
  a hidden or parent segment (`.`), a space, a NUL or a separator.
- `sources`: a list of strings. Each is a package-relative path of plain-name segments joined by
  `/` (so no leading `/`, no `\`, no empty segment): `c/shim.c` passes; `../x.c`, `/abs.c`,
  `./x.c`, `c//x.c`, `c/-x.c`, `@opts` fail.
- `link`: a list of strings. Each is one plain name, so `zstd`, `stdc++`, `z` pass and `-lzstd`,
  `-Wl,x`, `/usr/lib/libz.a`, `` fail.
- No entry repeats within its list (SI-24).

## Errors and recovery

E0940 (the manifest code, ruled in #439, DOC-SPEC rev 514) at the offending value. Each bad key
is its own root cause and gets one E0940: an unknown key (at the key); `sources` or `link` not a
list (at the value), or its first bad entry (not a string, wrong form, or a repeat; at the
string). `[foreign]` not a table is one E0940 at the value. An unknown top-level table, such as
`[foriegn]`, is one E0940 at its name, naming the closest known table (MF-1 for `[bootstrap]`). After any of them the table counts as empty: a partial build
list is never handed on. The rest of the manifest, `[grants]` included, still stands, and the
source files are checked as usual. A malformed `[foreign]` causes no other diagnostic.

## Spec gaps

| Id | Question | Reading chosen |
| --- | --- | --- |
| SI-19 | Code for a malformed `[foreign]` | E0940 (ruled #439, DOC-SPEC rev 514) at the value, as SI-16 does for `[grants]`. One per bad key, the first bad entry of each list: two keys wrong are two root causes, one list's later entries are not checked |
| SI-20 | Keys other than `sources` and `link` | E0940 (ruled #439, DOC-SPEC rev 514) at the key. Unlike `[grants]`, a typo here (`source =`) would silently build no C; strict reading follows INV-11. A misspelled table name (`[foriegn]`): an unknown top-level table is E0940 (ruling #439) |
| SI-21 | Form of a `sources` path and a `link` name | Plain-name characters only, as above: no argument a C compiler or linker reads as a flag or a response file, no path outside the package. No extension rule: the build judges `.c` |
| SI-22 | `[foreign]` in a package with no grant, or with no foreign items | No diagnostic from the checker: E0900 is about foreign items (rule 1). The build must refuse such a table, not skip it (#435): C is built only for granted packages (DOC-SPEC 8 table, "the C code of each granted package"), and a refused build is never silent |
| SI-23 | A `sources` path that names no file | Not checked here: the checker sees only `agl.toml` and `.agl` files. Left to the build (#435). `check/0085-foreign-build-table` names `c/shim.c`, which does not exist, and is clean |
| SI-24 | Repeats, and the empty forms | A repeated entry in `sources` or `link` is E0940 at the repeat (a source compiled twice fails at link with duplicate symbols). No table, `[foreign]` empty and `[]` lists are all accepted and mean no C: TOML allows each, and none can be misread |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0085-foreign-build-table` | accepts | the spec's zstd-shaped table in a granted package with a `foreign fn` |
| `check/0086-foreign-build-without-grant` | accepts | SI-22: table in an ungranted package with no foreign items |
| `check/1268-foreign-build-not-table` | rejects | `foreign = "c/shim.c"`: E0940 at the value |
| `check/1273-foreign-build-unknown-key` | rejects | SI-20: `source = [...]`, E0940 at the key |
| `check/1274-foreign-build-not-list` | rejects | SI-19: `sources = "c/shim.c"` and `link = ["zstd", 3]`: two E0940, not a list, entry not a string |
| `check/1275-foreign-build-source-path` | rejects | SI-21: `"../shared/x.c"`, first bad entry of three (`@opts` unreported) |
| `check/1276-foreign-build-link-name` | rejects | SI-21: `"-Wl,--wrap=malloc"` |
| `check/1277-foreign-build-entry-kinds` | rejects | SI-19: `sources = [3]` and `link = "zstd"`, the other way round from 1274 |
| `check/1278-foreign-build-repeat` | rejects | SI-24: `c/shim.c` twice |
| `check/0087-foreign-build-empty` | accepts | SI-24: empty `sources` and `link` lists |
| `check/0088-manifest-known-tables` | accepts | MF-1: every known top-level table, `[protect]` and `[bootstrap.limits]` included |
| `check/1279-manifest-unknown-table` | rejects | #439: `[foriegn]`, E0940 at the name, suggesting `[foreign]` |
| `check/1282-manifest-misspelt-package` | rejects | MF-2: `[pkg]` with `name`: one E0940 at `pkg`, suggesting `[package]` |
| `check/1284-manifest-top-level-key` | rejects | MF-2: top-level `edition` and `[deps]`: two E0940, the second suggesting `[dependencies]` |
| `check/1285-manifest-table-shapes` | rejects | MF-1, MF-3: `version = 3`, `billing = 3`, `paths = 3`, `[bootstrap.limts]`: four E0940 |
| `check/1286-manifest-keys-per-table` | rejects | MF-3: `protect` not a table, unknown key in `[package]` and `[grants]` and a dependency, `git` without `rev`, `rev` alone, `path` with `git`, dotted `path` + `rev`: eight E0940 |
| `check/0089-manifest-dependency-forms` | accepts | MF-3: path, git and rev, dotted `k.path`, `[dependencies.k]`, `[protect] paths` |

Unit tests in `manifest::tests` cover each path and name form, and that `[grants]` still reads
when `[foreign]` is malformed.

## Review

- spec-reviewer (design): fix-then-ship — 5 MAJOR fixed before cases (stray E0197/E0010 in cases, `@`/NUL paths, SI-22 now "build refuses", entry-kind cases 1274/1277, repeats SI-24); MINORs fixed (one E0999 per key, SI-20 limit, SI-23 pin); umbrella ruling #439 for the manifest code
- spec-reviewer (review, a0d40833): fix-then-ship — 4 MAJOR (spans, table shapes, closest name, coverage) fixed in a9f3c5ef/847a1f44
- rust-reviewer (review, a0d40833): fix-then-ship — 2 MAJOR (missing-`[package]` cascade, vacuous suggestion test) fixed in a9f3c5ef
- spec-reviewer (round 2, 847a1f44): fix-then-ship — 1 MAJOR (MF-3 rejecting cases) fixed by `check/1286-manifest-keys-per-table`
- rust-reviewer (round 2, 847a1f44): ship — 1 MINOR deferred (#447)
