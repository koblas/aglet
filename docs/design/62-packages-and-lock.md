# 62: packages and the lock (`agl.lock`, `agl lock`, E0920–E0922, `agl query package`)

**Implements:** DOC-SPEC 3 "Where an import comes from", "Handles", "Pinned packages" and the
manifest; DOC-SPEC 8 rule 1 (grants come from the root); DOC-SPEC 14 (`agl lock`,
`query package`, E0920–E0922). **Invariants:** INV-8, INV-10, INV-11, INV-12. **Decisions:** D-37,
U-41; LK-1 to LK-49, C-7 and C-8 (this note). **Issues:** #62; ruling #554. **Status:** reviewed

Read at DOC-SPEC rev 533, DOC-NOTES rev 130. The user's rulings of 2026-12-08 on #62 are final and
are LK-1 to LK-6.

## Scope

| Step | Issue | Delivers | Codes |
| --- | --- | --- | --- |
| 1 | #62 | This note, the LK rows, ruling #554 | none |
| 2a | #556 | Load **path** dependencies, check them, resolve `handle.module.item` to real items; E0260/E0263 walk a loaded package's bodies (LK-32); migrate the 93 `check/` cases | E0923, E0924 (not found, cycle), E0940 (`rev`, `path` shape) |
| 2b | #556 (second PR) | E0921 among manifests reachable by path; E0900 for a dependency; lowering, so `agl test` calls dependency code (`agl run` is not built yet) | E0921, E0900 |
| 3 | #557 | The lock model (parse, serialize, hash), `agl lock` **without git**, lock checks in `check`/`test`/`run`; git packages read from the cache | E0920, E0922, E0921 through cached packages |
| 4 | #558 | `agl lock` fetches git packages and resolves `rev`; `agl query package <handle>` | E0921 by resolved hash, E0922 on refetch |

Step 3 takes path-only `agl lock` from #62's step 4: once step 3 lands every case with a dependency
needs an `agl.lock`, and its hash function is step 3's anyway. Out of all four: `agl api` reading a
dependency (#84), `agl build` and `[foreign]`
compiling (#435), `agl oracle-diff`, version ranges and a registry (DOC-SPEC 16).

## Design

### Manifest values (step 2a; LK-8, LK-9)

`rev` must be 7 to 40 lowercase hex digits ("names an exact revision": a branch name is not one);
`path` must be relative. Either otherwise is E0940 at the value, amending MF-3 (every `rev` in the
suite today is `4f2a9c1`; no `path` is absolute). A wrong `rev` or `path` keeps its handle (MF-3)
and the package does not load.

### Identity and locations (step 2a; LK-7)

`agl-check/src/build.rs` (new). No crate below `agl` touches the file system, so the caller reads:

```rust
pub enum Source { Path(String), Git { url: String } }   // identity
pub struct Requirement { pub handle: String, pub source: Source, pub rev: Option<String>, pub span: Span }
pub struct Loaded { pub source: Source, pub package: PackageSource, pub hash: Option<String> }
pub fn requirements(manifest: &[u8], at: &Source, root_abs: &str) -> Vec<Requirement>;   // pure
pub fn load_build(root: PackageSource, root_abs: &str,
                  read: &mut dyn FnMut(&Source, Option<&str>) -> Option<Loaded>) -> Build;
pub fn check_build(b: Build, lock: Option<Vec<u8>>) -> Report;  // check_package(src) == no deps, no lock
```

- **Path identity** `path+<p>`: the `path` value joined to the declaring package's absolute
  directory, lexically normalized (`.` and `x/..` removed; symlinks not followed), then made relative
  to the root's absolute directory with `/`. The root is `path+.`, so `b` at `../b` declaring
  `app = { path = "../app" }` from root `…/app` names `path+.`, the root (E0924 cycle).
- **Git identity** `git+<url>`, the string byte for byte; `rev` is not identity (DOC-SPEC 3).
- `load_build` walks breadth first (root manifest order, then each package's), calls `read` once per
  identity (a diamond loads once), and does not follow a package already on the walk. `read` returns
  `None` when no `agl.toml` is at the location; in steps 2a–2b it returns `None` for git packages,
  which then stay `Unknown` with no diagnostic until step 3.
- A dependency contributes `agl.toml` and `src/**/*.agl` only: its `spec/` and its own `agl.lock`
  are ignored inside a build (the root's lock governs: "a build holds one revision").

### Checking a build (step 2a; LK-10 to LK-12)

- Dependencies are checked first, each seeing only its own handles. A dependency's own grant
  judgment is skipped (SI-10: the root's grants decide; 2b reports it at the root).
- `Target::Dependency(handle)` (`imports.rs:129`) gains a resolved form for a handle whose package
  loaded clean: the handle maps to the package, and the rest of the import path is a module path
  under that package's `[package] name` (which need not equal the handle). Uses keep DOC-SPEC 3's one
  token: `import billing.accounts`, then `accounts.post(1)`; `billing.accounts.post(1)` stays E0155.
  Types, variants and visibility (`pub`, `pub opaque`, E0197) are real across packages.
- **Reach walks a loaded package's bodies for E0260 (LK-32, supersedes LK-11 for loaded packages;
  INV-11).** #541 closed with TL-11p (the type-judged escaped set) for packages that are not loaded,
  and its note's hook is `opaque_dependency(module) = !loaded(module)`, judged by the handles of the
  package whose body is being read. For E0260 a member of a **loaded** package is an ordinary item:
  its body's calls, reads, calls through function-typed parameters, bound dispatch and the taken hub
  are edges of the one reach graph (LK-33). So `fn step() -> Int { billing.apply(step) }` with a
  constant reading `step` is E0260 only when the loaded `apply` calls its argument back. A loaded
  body that hands the function on to a package that did not load (git in 2a, or a failed one) is
  judged there by TL-11p, so the escaped set still applies inside loaded bodies.
- **E0260 to E0263 judge a loaded call as a root-local one (LK-36).** Round 4 of the design
  review chose "keep the hub for E0263 until 2b"; the build took the review's other option instead:
  2a lowers the units of loaded packages **for constant evaluation only** (`agl test` and `agl run`
  calling dependency code stay 2b). So a value handed to a loaded function is judged by the
  evaluator exactly as one handed to a root function (E0261, E0262, E0263 all live), and a loaded
  body that calls foreign code is E0263 statically. No escaped-hub edge is added for a loaded call.
  As for root code, a leg the evaluator settles is not judged while the program has other errors
  (TL-11m's gate).
- TL-11l to TL-11p hold as written for a handle whose package did not load. `agl api` does not
  load dependencies in 2a (#84 does), so its `traps`/`foreign` lines (API-6) and the `api/` cases
  are unchanged.
- A handle whose package did not load (E0923, E0924, E0921, E0940, or git before step 3) keeps
  today's `Unknown` fallback (N-11, T-2, TL-11*), so the root gets no cascade. These codes are
  manifest and lock diagnostics, not name or type pass errors: they do not close TL-11m's gate.
- Item and module keys carry a `PackageId`: two packages both named `utils` never collide.
- `agl fmt` and `agl fix` never edit a dependency's files.

### How 2a builds it (amendment, #556)

- **Manifest values kept.** `manifest.rs` keeps each dependency's `path`, `git`, `rev` values and
  their spans (today it keeps only the handle), so E0940 lands at the value and E0923/E0924 at the
  entry.
- **One loader.** The walk lives in `agl-check/src/build.rs` behind the `read` callback; the CLI
  (`main.rs` `read_package`) and the conformance harness (`tests/conformance.rs`, confined to the
  case directory, C-7) both supply only `read`.
- **One program per check.** Checking a package with loaded dependencies parses every loaded
  package's modules into one module/item table whose modules carry a `PackageId`; name resolution
  runs per package with that package's own handles (a dependency's dependencies are invisible to
  the root, E0198), and the type and reach passes run over the whole table. `Target::Dependency`
  carries the resolved module.
- **The build is one package for reach (LK-33).** DOC-SPEC 5's "every impl in the package" and
  TL-6's taken hub ("every function the package names as a value") range over the whole program:
  a dependency body's `x.size()` on a bound `T: billing.Size` reaches the root's impl, and a
  dependency's taken functions join the hub.
- **CN-2 in a build (LK-33).** The cycle search starts only at the checked package's own constants
  and reports only at them; a dependency's constant is a node it passes through, never the one
  reported. Any diagnostic the root program still places in a dependency's file is a compiler bug:
  it is kept (reported, never dropped; no panic), and the conformance harness fails any case
  whose diagnostics name a file under `deps/`.
- **Order and failure (LK-34).** A depth-first walk over identities from the root finds cycles: an
  edge to a package on the current path is `package-cycle-forbidden`, once per cycle, at the root
  entry reaching it (LK-27); packages on a cycle do not load. A diamond (an edge to a package already
  done) is not a cycle. Then dependencies are checked leaves first, each as its own program over
  itself and its loaded dependencies. A package's **own diagnostics** are those in its `src/` files
  and its `agl.toml`, except: `format-*` (E0010; formatting is not checked across packages), and
  the E0923/E0924 its run places at its own `[dependencies]` entries (those are reported once, for
  the failing package, through LK-27). Its own E0940s count (LK-17). A package with any own
  diagnostic does not load: one `package-dependency-invalid` at the root entry reaching it. So in
  root → b → c with c failing, the root gets one diagnostic for c and b loads, unless b's own code
  fails as judged with c unloaded (TL-11p), which is b's own second cause.
- **Names.** E0923 is `package-dependency-invalid`; E0924 is `package-manifest-missing` (no
  `agl.toml` at the path) and `package-cycle-forbidden`. `package-path-dependency-forbidden` stays
  proposed until step 3 (no git loading yet). The rows move to the built table of
  `docs/diagnostic-names.md` with their emission sites (`check-diag-names.py` passes).

### How 2b builds it (amendment, #556)

- **E0921 (LK-22, LK-50).** After the walk, `check_build` groups the `rev`s of every requirement
  that names a git identity, taken from every manifest the walk read (root first, then breadth
  first, each in manifest order: the walk order), a package that then fails its check (E0923)
  included: its manifest still asks. Path requirements carry no `rev` and never conflict. When
  the root has entries for the identity (LK-26 allows two handles), they decide: no E0921 among
  the others; two root entries that disagree are one E0921 at the second, in manifest order.
  Two root entries that agree decide with the longer `rev` (built in step 3, whose lock reads it). LK-50 refines LK-22's "second
  requirement": the first requirement, in walk order, that disagrees with an earlier one (so for
  `4f2a9c1`, `4f2a9c1e6d`, `9999999` the third). **One root cause:** when a root `[dependencies]`
  entry names nothing because its own value is wrong (E0940, E0157), the root's dependency table
  is the cause, and neither E0921 nor a dependency's E0900 is reported for the build.
  Otherwise the first requirement
  whose `rev` disagrees (neither is a prefix of the other) with an earlier one gives one
  `package-revision-duplicate` for the package, at the root entry through which that requirement's
  manifest is reached (LK-27; the root entry itself when the manifest is a direct dependency's).
  The message names both manifests (by directory) and both `rev`s and says that a root entry
  decides. Explain-only: `agl.toml` is protected (INV-12). Git packages do not load before step 3,
  so nothing else changes; from step 3 a package with E0921 does not load.
- **E0900 for a loaded package (LK-24, LK-51).** The root's run (`grants` true) judges every
  loaded package `p > 0` that declares a `foreign fn` or `foreign resource type`: granted iff the
  root's `[grants] foreign` lists a root handle whose entry names `p`'s identity. The root's own
  package name grants only the root (LK-41); a dependency's package name grants nothing. Otherwise
  one `foreign-grant-missing` for `p`, at the root entry through which `p` is reached (LK-27); the
  message names `p`'s identity, the file and item of its first foreign item (path then source
  order, SI-11) and its other foreign items, in words: **no related label**, since a span in a
  dependency's file would break N-12. When the root's `[grants]` is malformed (E0940, SI-16), no
  dependency's E0900 is reported. E0900 is explain-only (SI-14), so `agl fix` offers nothing for
  it; `package-revision-duplicate` joins `build::is_build_diagnostic`. `foreign.rs` gets the per-package entry spans and the root's granted packages from
  `run_program` (built in `build::program`); a check without a build (`check_package`) has none
  and is unchanged. An ungranted package still loads: E0900 is the root's permission, not the
  package's failure, so the root's uses of it are still checked (one root cause, one diagnostic).
  A package that did not load (E0923, E0924) is not judged, nor one reached only through it (it is
  outside the root's program; the failing package is the one cause).
- **Lowering (LK-52).** `build::lower_build(b) -> (Report, Option<Program>)` runs `check_build`'s
  walk with the root's run asking for `Want::Lower`; the program is `None` when the report holds
  any diagnostic, build diagnostics included, as `lower_package`. The program is the one the root
  checks with: every loaded package's units, dependency files named `dir/file`. `agl test` reads
  the build (`check_with_dependencies`'s loader) and lowers through it, so a test calls dependency
  code; two packages with one name (LK-12) run apart. `agl query overflow` keeps `lower_package`
  (matching by name across packages needs its own rule; #84's area). **Only the root's tests run**: test functions, `*_test.agl` files,
  law tests and contract tests of a unit with `package != 0` are not collected (a dependency's tests
  are its own `agl test`'s). A law test belongs to the `impl` that owes it, not to the interface
  that declares the law: a root `impl` of a dependency's lawful interface is the root's test. No
  test cache exists yet (step 8), so no cache key changes. **Stand-ins (LK-53):** a dependency's
  foreign call under simulation needs a stand-in as a root one does (DOC-SPEC 8 rule 5); the root
  names the target by its qualified name, so only a `pub` foreign function can be stood in for. A
  test reaching a private one fails `no-stand-in`, saying it is private (ruling #584, built to its
  recommendation). A dependency's foreign resource type is abandoned through its own package's
  binding, never a root binding to the same symbol (rule 5); destructors are chosen per package. `agl run` is not built in the bootstrap compiler yet; it takes the
  same `lower_build` when it is.

### The lock (step 3; LK-1 to LK-3, LK-13 to LK-16)

```toml
# Written by `agl lock`. Do not edit.

[[package]]
source = "git+https://example.com/ledger.git"
rev = "4f2a9c1e6d0b8a7f3c2e1d0c9b8a7f6e5d4c3b2a"
hash = "sha256:<64 lowercase hex>"
required_by = ["path+.", "path+../billing"]

[[package]]
source = "path+../billing"
hash = "sha256:<64 lowercase hex>"
required_by = ["path+."]
```

Entries sorted by `source` in byte order; keys in this order; a path entry has no `rev`;
`required_by` holds the identities whose manifests name the package, sorted and deduplicated. The
root has no entry. TOML basic strings, one blank line between entries, a trailing newline. With no
dependencies `agl lock` writes the comment line alone.

**Hash.** The set: `agl.toml`, `src/**/*.agl`, every `api.agli` outside `spec/`, and each path in
`[foreign] sources` (LK-31: each must be relative and inside the package, else E0940 at the value
from step 3, so the hash never depends on the machine; a listed file that is missing is E0924 at the
entry through which the package is reached); never `spec/`, `.git`, symlinks or submodules. Paths package-relative with `/`,
sorted by bytes; each file adds its path, `0x00`, its length as a big-endian `u64`, its bytes;
SHA-256 of the whole, lowercase hex. `sha2` is added to `agl-check` (`lock.rs`, pure over
`&[(String, Vec<u8>)]`): the ruling fixes SHA-256, and one audited crate beats hand-written
cryptography. A unit test pins a golden vector computed outside the code (`printf` the bytes,
`shasum -a 256`), so locks blessed with the code's own hash are not the only check.

**Cache.** `$AGL_CACHE`, else `$XDG_CACHE_HOME/agl`, else `$HOME/.cache/agl`. A git package's tree
is `<cache>/src/<key>/<rev>/`, its bare clone `<cache>/git/<key>.git`; `<key>` is the first 16 hex
digits of SHA-256 of the identity string (fixtures: `printf %s 'git+…' | shasum -a 256 | cut -c1-16`).
`check`, `test`, `run` and `query package` read the tree for the locked `rev` and never fetch
(INV-10). Only `agl lock` writes the cache. `fmt`, `fix` and `api` load dependencies with the
`Unknown` fallback and report no E092x.

`agl.lock` is a reported file in `Report`, after `agl.toml`, when it has a diagnostic.

### `agl lock` (steps 3 and 4; LK-17 to LK-20)

- Loads the build as `check` does. Writes nothing, exit 1, on E0921, E0924, or an E0940 on a value
  the walk needs (a `[dependencies]` value, its `path` or `rev`, a `[foreign] sources` path). Any other
  diagnostic in a dependency, its other E0940s included, is only its E0923 and does not stop it; the
  no-lock E0920 (LK-28) then shows beside that E0923.
- A git package: when the old lock has an entry for the identity whose `rev` starts with the deciding
  `rev` (LK-22) and the cached tree hashes to it, reuse it, no `git` call. Otherwise `git clone
  --bare` or `git fetch` into `<cache>/git/<key>.git`, `git rev-parse --verify <rev>^{commit}` to 40
  hex, and build the tree from raw blobs (`git ls-tree -r -z` and `git cat-file --batch`), so no
  checkout filter or `core.autocrlf` changes the bytes; write to a temp directory and rename.
- **A refetch never rewrites a hash.** When the old entry's full `rev` equals the resolved one and the
  fresh tree hashes differently, that is E0922, exit 1, nothing written. A new hash is accepted only
  for a new entry, a changed `rev`, or a path package (editing one is legitimate).
- `git` runs as `agl api --diff` runs it (`crates/agl/src/main.rs` ~748); no new crate. A fetch or
  resolve failure is an error line, exit 2, nothing written.
- The whole file is written atomically (temp and rename), and left untouched when the bytes equal.
  Running it twice changes nothing (INV-8).
- Step 3's `agl lock` refuses a build with a git dependency (error line naming #558, exit 2).

### `agl query package <handle>` (step 4; LK-21)

A handle of the root manifest only (DOC-SPEC 3). Runs `check`'s lock checks; any diagnostic is
printed, exit 1. Otherwise prints `source`, `rev` (git only), `hash` from the lock, then
`required by`, one identity a line, computed from the live manifests. Unknown handle: usage error,
exit 2 (QY-5), listing the root's handles. `--json`: one object, keys sorted (QY-6):
`{"hash":…,"required_by":[…],"rev":…,"source":…}`, `rev` absent for a path package.

## Errors and recovery

### Which diagnostics from a dependency reach the root run (LK-23 to LK-27)

A diagnostic stays in one file (N-12); the root's run reports only `agl.toml`, `agl.lock`, `src/`,
`spec/`. Anything about a dependency is placed at **the root's `[dependencies]` entry through which
it is reached**: its own entry when direct, else the first direct dependency (root manifest order) on
the breadth-first path to it.

| Cause | Code | At | Step |
| --- | --- | --- | --- |
| A dependency's own diagnostics: those in its own files (`src/`, `agl.toml`), not those its run places at its own entries | **E0923** (ruling #554), one per failing package | Entry; message: identity, count, first code and `path:line:col`, "run `agl check` in it" | 2a |
| A path package not found; a cycle (a package reaches one on its walk, root included); a path dependency inside a git package; a listed `[foreign] sources` file missing (LK-31, step 3) | **E0924** (ruling #554), one per cause | Entry | 2a (git: 3) |
| A dependency declares foreign items and the root's `[grants] foreign` does not list a root handle for it | E0900, one per package (SI-11; SI-14 explain only) | Entry; message names the first foreign item's file | 2b |
| Two manifests ask for revisions that disagree (LK-22), root has no entry for that package | E0921, one per package | Entry through which the second requirement (walk order) is reached; names both manifests and revs, says a root entry decides | 2b, 3, 4 |
| Lock forms of E0920; E0922 | below | | 3 |
| Root code using a dependency's items (E0155, E0170, E0197, E0198/E0199, types) | as today | Root's own file and span | 2a |

E0923 counts only a package's own-file diagnostics: in root → B → C with one E0199 in C, the root gets
one E0923 for C (at B's entry), and B still loads. Not reported: a dependency's diagnostics one by
one, its `spec/`, its E0930, its own E0900. A package with E0923, E0924, E0921, E0920 or E0922 does
not load (`Unknown` fallback).

**LK-22, "different revisions".** Two `rev` strings agree when one is a prefix of the other
(`4f2a9c1` and `4f2a9c1e6d`); the **deciding rev** is the root manifest's when it has an entry,
else the longest of a set that agrees. From step 4, two that agree as strings still disagree when
they resolve to different full hashes.

### E0920 and E0922 (step 3; LK-4, LK-28 to LK-30)

Only when the build has a dependency or `agl.lock` exists. One diagnostic per root cause:

| Form | Code | At |
| --- | --- | --- |
| Dependencies, no `agl.lock`, and nothing that makes `agl lock` refuse (no E0921, E0924, E0940) | E0920, one; no per-package E0920 | The first `[dependencies]` or `[dependencies.k]` header in file order |
| `agl.lock` not TOML or the wrong shape (unknown key, missing `source`/`hash`, `rev` on a path entry or missing or not 40 hex on a git one) | E0920, one; no other lock diagnostic follows | The first bad spot in `agl.lock` |
| A package in the build with no entry | E0920 | Root entry through which it is reached |
| An entry no manifest in the build requires | E0920 | The entry's `[[package]]` header |
| An entry whose `rev` does not start with the deciding `rev` | E0920 | The entry's `rev` value; names the deciding manifest and its `rev` |
| A git package's tree for the locked `rev` not in the cache | E0920, "run `agl lock`" | Root entry through which it is reached |
| A git package's cached tree does not hash to its entry | E0922 | The entry's `hash` value |
| A path package's tree does not hash to its entry (edited) | E0922, "run `agl lock`" | The entry's `hash` value |

`required_by` is not compared (LK-4 lists the three "out of date" forms); `agl lock` rewrites it.
All are explain-only (the fix is a command; `agl.lock` is protected, INV-12).

## Spec gaps

Rows LK-1 to LK-49, C-7 and C-8, in `docs/decisions.md` § "Packages and the lock (design 62)".

- **Ruled:** LK-1 to LK-6.
- **New codes (ruling #554), designed to the recommendation, reversible by renumbering:**
  E0923 "dependency does not check" and E0924 "dependency cannot be loaded" (not found, a package
  cycle, a path dependency inside a git package). DOC-SPEC 14's E0920 ("lock file missing or out of
  date") and E0154 (import cycles) do not describe these. The issue offers the alternative of
  reporting a dependency's diagnostics in its own files.
- **Fitting reuses:** an unreadable lock is E0920; an edited path package is E0922 ("package does
  not match its hash"); a bad `rev` or absolute `path` is E0940 ("a value of the wrong shape").
- **Transitive grant (LK-24):** `[grants] foreign` names root handles; the root grants a transitive
  package by declaring it directly (same location) and listing that handle.
- **Path dependency inside a git package (LK-25):** not in 0.1: E0924; `agl lock` refuses.
- **Two root handles for one location (LK-26):** allowed; one package, two qualifiers.

## Migrating existing cases (step 2a; C-7)

At 2a's base (after #563), 93 `check/` cases (18 accepting) and 4 `api/` cases declare
dependencies with nothing behind them. The TL-11 escaped-set cases (`*dependency-value-call*`,
`*dependency-escaped*`, `*foreign*dependency*`, `0121`–`0125`) pin the rule for a package that is
**not** loaded, so they take the fallback; a moved accepting case gets a new `1XXX` number by
`git mv`, and one `docs/decisions.md` row (C-8) maps each old name to its new one instead of
editing the rows that cite the old name.

- Dependency packages in a case live under `<case>/deps/<handle>/`, `path = "deps/<handle>"`; the
  harness's `read` is confined to the case directory. Step 3 adds `<case>/agl.lock` as input and
  `<case>/cache` as the cache root.
- Per case, one of: (a) **stub** — a `deps/<handle>/` package exporting what the case uses, when
  the case is about the root's own code; (b) **fallback** — the case pins the `Unknown` fallback
  (N-11, TL-11*, e.g. `check/0105`, `0107`, `0108`, `0117`, `0118`, `0119`): keep the missing
  package, bless its one E0924, and give an accepting case a `1XXX` number with the same name so
  everything else it pinned still shows in `diagnostics.json`. The builder lists each case's choice
  in its report. `api/` cases are unchanged: `agl api` reports no E092x.
- Git dependencies stay silent until step 3, which gives the 4 git cases a lock and `cache/`
  fixture, or blesses their E0920.

## Conformance plan

Numbers from `next-case.sh` at build time.

| Step | Case | A/R | Pins |
| --- | --- | --- | --- |
| 2a | `check/0XXX-path-dependency-items` | A | Types, variants, functions of `deps/billing`; handle ≠ package name |
| 2a | `check/0XXX-two-packages-named-utils` | A | `PackageId` keys (LK-12) |
| 2a | `check/1XXX-dependency-private-item`, `-dotted-dependency-use` | R | E0197; E0155 with a loaded package |
| 2a | `check/1XXX-dependency-of-dependency-not-visible` | R | E0198 |
| 2a | `check/1XXX-dependency-fails-check`, `-transitive-dependency-fails-check` | R | One E0923; B still loads (LK-23) |
| 2a | `check/0XXX-dependency-diamond` / `check/1XXX-path-dependency-missing` | A / R | One load per identity; E0924, no cascade |
| 2a | `check/1XXX-package-cycle-through-root` | R | E0924 (LK-7) |
| 2a | `check/1XXX-manifest-rev-not-hex`, `-path-absolute` | R | E0940 (LK-8, LK-9) |
| 2a | `check/1XXX-loaded-dependency-calls-back` | R | E0260 through a loaded body that calls its argument (LK-32) |
| 2a | `check/0XXX-loaded-dependency-no-call-back` | A | Same shape, loaded body never calls it: no E0260 (TL-11p would flag it) |
| 2a | `check/1XXX-unloaded-dependency-escaped-reach` | R | Same shape, package missing: E0924 and TL-11p's E0260 |
| 2a | `check/1XXX-loaded-dependency-foreign-reach` | R | E0263 through a loaded package, type-judged (LK-36) |
| 2a | `check/1447-loaded-dependency-foreign-in-body` | R | E0263 through a loaded body that calls foreign code, `Data` arguments only (LK-36) |
| 2a | `check/1XXX-loaded-dependency-impl-dispatch-cycle` / `0XXX-loaded-dependency-impl-dispatch` | R / A | Bound dispatch in a loaded body reaches a root impl (LK-33) |
| 2a | `check/1XXX-dependency-constant-on-cycle-path` | R | E0260 reported at the root constant when the hub joins a dependency constant (LK-33, CN-2) |
| 2a | `check/1XXX-loaded-body-reaches-unloaded` | R | TL-11p inside a loaded body: root → billing → ledger (git) (LK-32) |
| 2a | `check/1XXX-transitive-dependency-missing` | R | root → b → c, no `agl.toml` at c: one `package-manifest-missing`; b loads (LK-34) |
| 2a | `check/1XXX-cycle-among-dependencies` | R | b → c → b, root not on it: one `package-cycle-forbidden` (LK-34) |
| 2a | `check/0XXX-dependency-format-not-canonical` | A | A dependency's E0010 alone is no E0923 (LK-34) |
| 2a | `check/0137-loaded-dependency-pure-reach` | A | Loaded body never calls a handed foreign-reaching function: no E0263 (LK-36) |
| 2a | `check/1460-loaded-dependency-constant-traps` | R | E0261 from a loaded body run by the constant evaluator (LK-36) |
| 2a | `check/0XXX-two-handles-one-location` | A | LK-26 |
| 2b | `check/1473-two-revisions` / `0117-two-revisions-root-decides` / `0118-prefix-revisions-agree` | R / A / A | E0921 at the second requirement's entry; a root entry decides; a prefix agrees (LK-22, LK-50) |
| 2b | `check/1474-three-revisions-one-diagnostic` | R | Three disagreeing `rev`s: one E0921 for the package (LK-50) |
| 2b | `check/1475-dependency-foreign-without-grant` / `0119-dependency-foreign-granted` | R / A | E0900 at the entry; the handle grants it (LK-51) |
| 2b | `check/1476-transitive-foreign-without-grant` / `0123-transitive-foreign-granted-directly` | R / A | LK-24 |
| 2b | `check/1477-dependency-foreign-granted-by-package-name` | R | A dependency's package name in `[grants] foreign` grants nothing (LK-51) |
| 2b | `check/1478-two-root-entries-disagree` | R | Two root handles for one git location with disagreeing `rev`s: E0921 at the second (LK-50) |
| 2b | `check/0124-two-root-entries-agree` | A | Two root entries whose `rev`s agree: no E0921 (LK-50) |
| 2b | `check/1485-prefix-then-disagree` | R | `4f2a9c1`, `4f2a9c1e6d`, `9999999`: E0921 at the third's entry (LK-50) |
| 2b | `check/1482-transitive-revisions` | R | root → a (x@1), root → b → c (x@2): E0921 at `b`'s entry (LK-27, LK-50) |
| 2b | `check/1481-failing-dependency-revision-counts` | R | `a` fails its check and asks x@1, `b` asks x@2: E0923 at `a`, E0921 at `b` (LK-50) |
| 2b | `check/1479-root-entry-invalid-no-revision-duplicate` | R | Root entry for x with `rev = "main"`: E0940 alone (one root cause) |
| 2b | `check/1480-grants-malformed-no-dependency-foreign` | R | `foreign = "ledger"`: E0940 alone (SI-16) |
| 2b | `check/1483-failing-dependency-foreign-not-judged` | R | A dependency with foreign items and a type error: E0923 alone (LK-51) |
| 2b | `check/1484-dependency-foreign-resource-type-without-grant` | R | Only a `foreign resource type`: E0900 (SI-9, LK-51) |
| 2b | `check/1486-dependency-foreign-items-named-in-message` | R | Two foreign items in the dependency: one E0900, no related label (N-12, LK-51) |
| 2b | `test/0076-same-package-name` | A | Root and dependency both named `utils`, both with `helper`: each call runs its own (LK-12, LK-52) |
| 2b | `test/0077-dependency-foreign-stand-in` | A | A root test stands in for a dependency's `pub` foreign function (LK-53) |
| 2b | `test/1064-dependency-foreign-without-grant` | R | `agl test` reports the dependency's E0900 and runs nothing (LK-52) |
| 2b | `test/1065-dependency-private-foreign-no-stand-in` | R | A test reaching a dependency's private foreign function fails `no-stand-in` (LK-53) |
| 2b | `check/1488-foreign-behind-failing-dependency-not-judged` | R | root → a (E0923) → c (foreign, no grant): E0923 alone (LK-51) |
| 2b | `test/0079-dependency-resource-stand-in` / `1066-dependency-resource-root-binding-not-used` | A / R | Abandoning a dependency's resource runs the stand-in for its own package's binding; a root binding to the same symbol is not used (LK-53) |
| 2b | `test/0075-calls-dependency` | A | Lowered dependency code runs; root and dependency both have `src/main.agl` with a `fn helper` returning different values; the dependency's own failing test does not run; a root `impl` of a dependency's lawful interface runs its law test (LK-52) |
| 2b | `test/1063-dependency-fails-check` | R | `agl test` reports a dependency's E0923 and runs nothing (LK-52) |
| 3 | `check/1XXX-lock-missing`, `-lock-missing-entry`, `-lock-stale-entry`, `-lock-rev-differs`, `-lock-malformed` | R | Each E0920 form, one per cause |
| 3 | `check/1XXX-lock-missing-with-missing-package` | R | E0924 alone, no header E0920 |
| 3 | `check/0XXX-lock-current` | A | Path and cached git entries, abbreviated manifest `rev` |
| 3 | `check/1XXX-lock-hash-mismatch`, `-path-package-edited`, `-lock-not-in-cache` | R | E0922 ×2, E0920 |
| 3 | `check/1XXX-git-package-path-dependency` | R | E0924 (LK-25) |
| 3 | `check/1XXX-foreign-source-outside-package` / `-foreign-source-missing` | R | E0940, E0924 (LK-31); accepting side is `0XXX-lock-current` with a `[foreign] sources` file |
| 3 | `agl-check` `lock.rs` unit tests | | Golden SHA-256 vector; serializer round trip |
| 3 | `crates/agl/tests/cli.rs` | | `agl lock` writes the canonical file, twice is a no-op; writes nothing on E0921/E0924/a needed E0940, writes on E0923 (a dependency's other E0940 included); refuses git |
| 4 | `cli.rs`, `file://` repos built in the test | | Fetch, rev to 40 hex, reuse with no `git` call, E0921 by resolved hash, E0922 on a refetch, fetch failure exit 2 |
| 4 | `query/0XXX-package-git`, `0XXX-package-path`, `0XXX-package-json`, `1XXX-package-unknown-handle`, `1XXX-package-lock-stale` | A / R | LK-21 |

Rows amended by step 2a for a dependency that **loaded** (new rows; old ones stay, the file merges by
union): N-11, T-2, SI-10, SI-15, N-18, N-28, MB-6, MD-2, MF-3, TL-6 and CN-2 (LK-33), TL-11l–p for
E0260 (LK-32), and E0261–E0263, which judge a loaded call as a root-local one (LK-36). API-6 holds as written (no `agl api` loading
in 2a). For a dependency that did not load, all hold as written.

## Review

- spec-reviewer (design, cce036fd): fix-then-ship — 1 BLOCKER, 9 MAJOR fixed in 42b6ae37; ruling #554 opened
- spec-reviewer (design round 2, 42b6ae37): fix-then-ship — 2 MAJOR (`agl lock` vs a dependency's E0940; `[foreign] sources` paths, LK-31) fixed in the next commit; 3 MINOR folded in (E0155 case, `--json` key order, step 2 split)
- spec-reviewer (design round 3, step 2a amendment f6837266): fix-then-ship — 2 BLOCKER (CN-2 report in a dependency file; E0263 lost once loaded calls go `Owed`), 5 MAJOR fixed in d7f8638a (LK-32 to LK-36, C-8)
- spec-reviewer (design round 4, d7f8638a): fix-then-ship — 1 MAJOR (E0263 needs body edges and the hub; E0260 body edges only) fixed in LK-36 with `check/1447-loaded-dependency-foreign-in-body`
- spec-reviewer (review, bf3451d9): fix-then-ship — 5 MAJOR, 3 MINOR fixed in 3f541e6a..8c19195e (LK-37 to LK-49)
- rust-reviewer (review, bf3451d9): fix-then-ship — 3 MAJOR, 2 MINOR fixed in the same pass; 1 MINOR deferred (#574, symlink identity)
- spec-reviewer (review round 2, a2b93b23): fix-then-ship — 1 MAJOR (an accepting case blessed ungranted foreign code in a loaded package) fixed by dropping it; E0900 at the entry stays 2b (LK-41 gap)
- spec-reviewer (design, 2b amendment 11ae92d4): fix-then-ship — 6 MAJOR, 3 MINOR fixed in the next commit (one-root-cause rules for E0921/E0900, no related label in a dependency file, LK-12 at run time, LK-53 stand-ins with ruling #584, missing cases, LK-50 refines LK-22); `agl query overflow` left on single-package lowering
- spec-reviewer (review, e4961088): fix-then-ship — 2 MAJOR (dependency resource destructor chosen across the build; unrecorded choice for a package behind a failing one), 3 MINOR fixed in the fix pass
- rust-reviewer (review, e4961088): ship — 3 MINOR (root-manifest wholeness parsed twice, grant switches, clean check duplicated) fixed in the fix pass
- fix pass (ceec73f9): all findings fixed; no second round (the fix pass applied recorded decisions, changed no design). Deferred: #593 (E0901 for a dependency's resource type in a root foreign signature, found in the fix pass)
