# 62: packages and the lock (`agl.lock`, `agl lock`, E0920–E0922, `agl query package`)

**Implements:** DOC-SPEC 3 "Where an import comes from", "Handles", "Pinned packages" and the
manifest; DOC-SPEC 8 rule 1 (grants come from the root); DOC-SPEC 14 (`agl lock`,
`query package`, E0920–E0922). **Invariants:** INV-8, INV-10, INV-11, INV-12. **Decisions:** D-37,
U-41; LK-1 to LK-31 and C-7 (this note). **Issues:** #62; ruling #554. **Status:** reviewed

Read at DOC-SPEC rev 533, DOC-NOTES rev 130. The user's rulings of 2026-12-08 on #62 are final and
are LK-1 to LK-6.

## Scope

| Step | Issue | Delivers | Codes |
| --- | --- | --- | --- |
| 1 | #62 | This note, the LK rows, ruling #554 | none |
| 2a | #556 | Load **path** dependencies, check them, resolve `handle.module.item` to real items; migrate the 63 cases | E0923, E0924, E0940 (`rev`, `path` shape) |
| 2b | #556 (second PR) | E0921 among manifests reachable by path; E0900 for a dependency; lowering, so `agl test` and `agl run` call dependency code | E0921, E0900 |
| 3 | #557 | The lock model (parse, serialize, hash), `agl lock` **without git**, lock checks in `check`/`test`/`run`; git packages read from the cache | E0920, E0922, E0921 through cached packages |
| 4 | #558 | `agl lock` fetches git packages and resolves `rev`; `agl query package <handle>` | E0921 by resolved hash, E0922 on refetch |

Step 3 takes path-only `agl lock` from #62's step 4: once step 3 lands every case with a dependency
needs an `agl.lock`, and its hash function is step 3's anyway. Out of all four: `agl api` reading a
dependency (#84), E0260/E0263 through dependency bodies (#541), `agl build` and `[foreign]`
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
- **Reach stays over-approximated (LK-11, INV-11).** For E0260/E0263 (TL-11l to TL-11o) and for
  `agl api`'s `traps`/`foreign` lines (API-6), an item of another package counts exactly as an
  unchecked dependency member does today: `Reach::Dependency` and `dep_callees`
  (`types/infer.rs` ~3918) key on "item of another package", not on `Target::Dependency`. #541 and
  #84 replace this with walks of the real bodies. So `fn step() -> Int { billing.apply(step) }` keeps
  its E0260 (as `check/1304`), and `api/0021` keeps its `foreign` line.
- A handle whose package did not load (E0923, E0924, E0921, E0940, or git before step 3) keeps
  today's `Unknown` fallback (N-11, T-2, TL-11*), so the root gets no cascade. These codes are
  manifest and lock diagnostics, not name or type pass errors: they do not close TL-11m's gate.
- Item and module keys carry a `PackageId`: two packages both named `utils` never collide.
- `agl fmt` and `agl fix` never edit a dependency's files.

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

Rows LK-1 to LK-31 and C-7, in `docs/decisions.md` § "Packages and the lock (design 62)".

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

63 cases declare dependencies with nothing behind them: 60 `check/` (13 accepting), 3 `api/`
(accepting); 58 path-only, 4 path and git, 1 dotted form.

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
| 2a | `check/1XXX-loaded-dependency-reach` | R | E0260 through a loaded package (LK-11) |
| 2a | `check/0XXX-two-handles-one-location` | A | LK-26 |
| 2b | `check/1XXX-two-revisions` / `0XXX-two-revisions-root-decides` / `0XXX-prefix-revisions-agree` | R / A / A | E0921, LK-22 |
| 2b | `check/1XXX-dependency-foreign-without-grant` / `0XXX-dependency-foreign-granted` | R / A | E0900 at the entry |
| 2b | `check/1XXX-transitive-foreign-without-grant` / `0XXX-transitive-foreign-granted-directly` | R / A | LK-24 |
| 2b | `test/0XXX-calls-dependency` | A | Lowered dependency code runs |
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
union): N-11, T-2, SI-10, SI-15, N-18, N-28, MB-6, MD-2, MF-3. TL-11l–o and API-6 hold as written
for loaded packages too (LK-11). For a dependency that did not load, all hold as written.

## Review

- spec-reviewer (design, cce036fd): fix-then-ship — 1 BLOCKER, 9 MAJOR fixed in 42b6ae37; ruling #554 opened
- spec-reviewer (design round 2, 42b6ae37): fix-then-ship — 2 MAJOR (`agl lock` vs a dependency's E0940; `[foreign] sources` paths, LK-31) fixed in the next commit; 3 MINOR folded in (E0155 case, `--json` key order, step 2 split)
