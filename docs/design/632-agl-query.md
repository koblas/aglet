# 632: agl query members, find, def, refs, callers and impls

**Implements:** DOC-SPEC 14 ("Finding things with `agl query`"), decision D-55 (notes rev 196),
DOC-SPEC 16 (ranking gap). **Status:** built

## Scope

Six `agl query` kinds beside `overflow`: `members <type>`, `find "<shape>" [--in <module>]`,
`def <name>`, `refs <name>`, `callers <fn>`, `impls <name>`, each with text and `--json` output.
`interval` is D-54 (another slice) and only shares the `QueryKind` enum. One PR, two builders:
**part A** the index plus `members`, `def`, `refs`, `callers`, `impls`; **part B** `find`.

Deferred (#640, QD-6): `refs` of types, interfaces, fields and variants. `refs Point` is a usage
error, exit 2, `agl: refs of a type is not supported yet (#640)`. Calls dispatched through a bound
(`x.show()` with `T: Show`) count as calls of the interface method `Show.show`, not of each impl.

## Design

**Index, in agl-check.** The IR has no types, impls or use targets, so answers come from the
checker's own tables. New `agl_check::query` module, one public entry
`query_index(Build) -> (Report, Option<Index>)`, run through the dependency-loading path
(`load_with_dependencies`), so rule 6 sees each dependency.

- A new `Want::Query`: units whose file fails to decode or parse are dropped before the names
  pass instead of setting `broken` ("answers from every file that parses"). Names and type
  passes run on the rest; their diagnostics do not stop the index. `None` only when the
  manifest does not load; the CLI then prints the report and exits 1, as `overflow` does.
- `Index { items: Vec<Entry>, uses: Vec<Use>, impls: Vec<ImplRow> }`.
  `Entry { kind: Fn | Method | AssocFn | Field | Const | Type | Interface, owner: Option<String>,
  module, name, sig, text /* api.agli notation */, loc: Option<Loc>, doc: Vec<String>, origin:
  Prelude | Std | Package | Dep, order: usize /* declaration order */ }`. Std and prelude entries
  from `StdSigs` (no span, no doc); package entries from `ItemTable` and `Env`; a dependency
  contributes its `pub` items only. Doc comments reuse the token reader of `api/mod.rs` (~l.651).
- `Use { target, loc, from: Option<EntryId>, call: bool }`. Module-level functions from
  `Resolved.fn_uses`, which already resolves past a shadowing local and through an import alias.
  Constants: the scope walk records each use of a module-level constant where it resolves it,
  beside `fn_uses`. Methods and associated functions: the type pass records `node -> (owner,
  name)` in a side table on `Typed` at the one place it resolves a member (`Env::member` /
  `StdSigs::member`). No second resolution, no matching by text.
- `ImplRow { ty, iface, loc }` from `Env.impls` and `StdSigs::implements`. Entries with
  `inert_op` or `over_base` take no part in lookup, so neither is a row; the refinement is judged
  by its base. `Data` and `Json` are implemented by the compiler: their rows are the prelude,
  package and dependency types the checker's own `Data`/`Json` judgment accepts.
- `members` of a refinement lists its own members, then the inherent members of each level of
  its base chain (DOC-SPEC 6), each level under its own owner header.

**Names on the command line.** QY-2's suffix match at `.` (`find`, `String.find`,
`app.parse`). No match, or a name of the wrong kind (`callers Point`): usage error, exit 2.
Several: usage error listing them, as 1003 does. `impls <name>` takes an interface (its types)
or a type (its interfaces); DOC-SPEC 14 has both readings (ruling #641).

**Shapes (`find`).** Grammar: `[types] -> result`, types split on top-level commas. The split is
at the leftmost top-level `->` (outside `<>`, `()`) whose two sides both parse; so
`Int -> fn(Int) -> Int` is one `Int` parameter returning a function. `-> Bytes` has no
parameters. Empty text, no `->`, or `...` anywhere but the whole result: usage error, exit 2.

Each side is parsed by wrapping (`fn __q<T, U>(_0: A, _1: B) -> R`, every single-capital name a
type parameter, `...` replaced by a parameter marked "any") with `parse_file`, and lowered by the
checker's type lowering in a synthetic root-module file that imports only the modules the
shape's qualifiers name (a qualifier naming both a std and a package module, or a bare name in
two modules, is a usage error saying "ambiguous"). So `fs.File`, `geo.Point` and prelude names resolve to the same
`Def`s the candidates use; an unqualified name also finds a package type by QY-2 when unique. A
name that does not lower: usage error, exit 2. A candidate whose types are `Unknown` (from a
dropped file) never matches.

Matching (rules 1 to 4):
1. Receiver and parameters form one multiset, matched against the shape's types by bounded
   backtracking; labels and order ignored (`T, List<T> -> Bool` finds `List.contains`).
2. Shape letters and candidate type parameters are unification variables. One letter binds one
   type throughout; two letters may bind the same type. A candidate's bounds are checked with
   the checker's own judgment after binding: `List<fn(Int) -> Int>` does not find a method
   whose `T: Data`.
3. A refinement in the candidate matches its base in the shape at any depth and through any
   chain (`Int` finds `Natural`, `Option<Int>` finds `Option<Natural>`); not the reverse.
4. Capabilities are ordinary named types; `...` matches any result.

`--in <module>` keeps candidates whose owner is in that module: `prelude`, `std.<m>`, a package
module path, or a dependency handle. Unknown module: usage error, exit 2.

**Closest (rule 5).** Only when nothing matches. Fixed tiers, first fitting tier per candidate:
(1) the parameters match and the result is `Option<R>` or `Result<R, _>`: note `returns Option,
not R`; (2) the parameters match, the result differs: `returns X, not R`; (3) the result matches
and one parameter is extra or missing: `takes one more parameter: X` / `lacks a parameter: X`.
Within a tier: owner order, then declaration order. At most 10. None in any tier: `No match.`,
exit 1. Any answer printed: exit 0.

**Order and text.** Owners: prelude (in `prelude.agli` order), std modules by name, package
modules by name, dependencies by handle. Within an owner, declaration order. Exact `find` and
`members`: owner header at column 0 (`Option<T>`, `std.fs`, `app`), members at 2 spaces, in
api.agli notation. Closest: line `No exact match. Closest:`, owner at 2, members at 4, then
` // <note>` after one space, not aligned. `members`: fields, methods, associated functions,
then `impl <I>` lines. `def`: `<loc>` (`path:line:col`, or `prelude` / `std.<m>`), the
signature, then doc lines. `refs`/`callers`: `<path>:<line>:<col>` per use, sorted by path,
line, col; `callers` adds ` in <fn>` or ` at top level`. `impls`: `<Name>  <loc>`.
`--json` (QY-6): one object per result, keys sorted, location as QY-1's flat `path`, `line`,
`col` (all `null` for std items); plus `kind`, `name`, `owner`, `module`, `signature`, and
`note`, `from`, `doc` where they apply.

`crates/agl/src/query.rs` holds dispatch and printing; `main.rs` gains only `QueryKind`
variants and match arms (D-54 edits the same enum).

## Errors and recovery

No diagnostics. Usage errors exit 2 (QY-3). Files that do not parse are skipped silently; type
errors do not suppress answers.

## Spec gaps and choices

- QD-1 closest tiers, cap, text layout. The spec's example is abridged (#641).
- QD-2 rules 2 and 3: letter binding, bounds checked, refinement depth and chain, direction.
- QD-3 std location `prelude`/`std.<m>`, JSON nulls. QD-4 `find` exit status. QD-5 `impls`
  takes interface or type (#641); `Data`/`Json` rows; inert and over-base impls left out.
  QD-6 `refs` scope (#640). QD-7 shape grammar and `--in`.

## Conformance cases

Part A: 0012-members-user-type, 0013-members-std-type, 0014-members-refinement-chain,
0015-def-user-doc, 0016-def-std, 0017-refs-shadowed (local, comment, string, import alias),
0018-refs-method-and-const, 0019-callers-user-std-top-level, 0020-impls-interface,
0021-impls-type-and-data, 0022-query-other-file-errors (parse error and type error elsewhere),
0023-query-json-kinds, 0024-query-dependency (pub item listed, private left out);
1005-members-unknown-type, 1006-def-ambiguous, 1007-refs-type-not-supported,
1008-callers-not-a-function, 0036-callers-std-method, 0037-impls-std-type.
Part B: 0025-find-generic-std, 0026-find-receiver-multiset, 0027-find-letters (T, U finds
(Int, Int); T, T misses (Int, String)), 0028-find-refinement-depth, 0029-find-capability-any,
0030-find-closest-option, 0031-find-closest-result-and-arity, 0032-find-cap-ten,
0033-find-in-module, 0034-find-json, 0035-find-bound-checked; 1009-find-no-match,
1010-find-bad-shape, 1011-find-unknown-module.

## Seen, not filed

## Review

- spec-reviewer (design, draft): fix-then-ship — 11 MAJOR fixed in this revision (scope, Data/Json rows, refinement chain, shape grammar, multiset receiver, bounds, --in, constants, deferral #640, cases); 2 spec defects to ruling #641
- spec-reviewer (review, b73d2939): fix-then-ship — 5 MAJOR + coverage fixed in 8247ffcf..8ef49d05; generic impl rows deferred (#648)
- rust-reviewer (review, b73d2939): fix-then-ship — 4 MAJOR, 3 MINOR fixed in 8247ffcf..8ef49d05
- spec-reviewer (review round 2, 986bb7ca): ship
- rust-reviewer (review round 2, 986bb7ca): 1 MAJOR (wall-clock ratio test) and 1 gap (dependency cycle note) deferred (#649)
