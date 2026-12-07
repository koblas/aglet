# 024: Imports and packages: one-token qualifiers, handles, aliases

**Implements:** DOC-SPEC (rev 288) 1 (reserved word `as`), 2 (`ImportDecl = "import" ModPath
[ "as" lower ]`), 3 (imports, where an import comes from, handles, aliases), 14 (labels of E0030,
E0153, E0155, E0157–E0159, E0198). Issue #56. **Status:** built

## Scope

| In | Out |
| --- | --- |
| `as` is a reserved word; `import p as q` parses; `agl fmt` keeps the alias and sorts by path only | `agl lock`, `agl.lock`, E0920–E0922 and `agl query package`: they need dependency fetching, and the lock format is not specified (#62) |
| E0155: a dotted qualifier at a use, in expressions (checker, with a fix) and in type, bound, constructor-pattern, `is`-pattern and `deprecated use` paths (parser) | Loading a dependency's own modules, so "a dependency's dependencies are not visible" holds only because none are loaded (N-11 stands) |
| E0157: a handle that is `std`, the package's own name, a repeat, or not a lower-case module name. Not fatal | |
| E0198 for an unknown first segment lists the declared handles | |
| E0153 reworded to point at an alias, and for one module imported twice; E0158; E0159 | |
| Every fix that writes `m.` or adds an import uses the file's qualifier for the module, which may be an alias | |

## Design

- *Lexer* (`token.rs`). `Keyword::As = "as"`. Any `as` that was an identifier is now E0050.
- *Parser* (`items.rs`). `path_decl` for `ImportDecl` parses `ModPath`, then an optional `as` and
  one `lower`, as direct children of `ImportDecl`, outside `ModPath`. `as` with no name, `as Upper`,
  `as _`, `as a.b`, and `module x as y` are E0050. The `idioms.rs` arm that made `as` after
  `import` E0030 goes; E0030 keeps `from x import y` and `use x::*` (rev 286 table).
- *Parser: dotted qualifiers in paths* (`types::qualifier`). Where `TypePath`, `Bound`, `PatPath`
  or `FnPath` allows one `lower "."`, a run `lower "." lower "." … name` is consumed into the same
  node and reported once as **E0155** at the qualifier `a.b`, with a review fix that keeps the last
  segment: review, because the file may bind that module under an alias. The type recogniser
  accepts the same run, so `f<a.b.T>(x)` still splits as type arguments. The file then has a parse
  diagnostic, so the names pass does not run on it: no cascade.
- *Checker: dotted qualifiers in expressions* (`Walk::dotted_qualifier`). Runs at the top of a
  `FieldExpr` chain whose base is a lower `NameExpr` `a` that is not a local or an item. When the
  file binds `a`, it stands for its import's whole path; otherwise `a` must be a root (`std`, the
  package name, a handle). The qualifier is the longest lower prefix of two or more segments, with
  a member after it, whose path is an import of the file, else a package or std module. Only for an
  unbound handle, whose modules are not loaded, is the prefix every lower segment before the last
  member. One E0155 at the prefix, no E0199 on `a`; the prefix's nodes go into `Resolved::dotted`
  so neither the walk nor the type pass looks at them. When an import of the file with that path
  binds, the fix (safe) writes its qualifier and the import counts as used, so no E0162 follows.
  Otherwise there is no fix, and the message says to import the module and write `q.item`.
- *Imports* (`imports.rs`). `Import.name` is the bound qualifier (alias, else last segment);
  `last`, `alias` and `alias_cut` (` as q`) are new. In `resolve`, per import: E0198 / E0801 /
  E0160-item (unchanged), then E0153 for a path already imported in the file (safe fix only for an
  exact repeat), then E0153 for a bound name already bound (the message suggests an alias), then
  E0160 for a bound name that is a module item. In `finish`, per import that binds a known module:
  E0162 when unused, else E0158, else the alias joins the package's E0159 tally. So an import gets
  at most one of these.
  - *E0158* (`needless_alias`) when the alias equals the last segment, or when no other import of
    the file binds the last segment. When every import ending in one segment is aliased, only the
    first is reported: once its alias goes, each of the others clashes with it. Fix: delete ` as q`
    and rename every use `q.` (a `q` token followed by `.`, not after `.`, outside the imports) to
    the last segment. Safe; no fix when that name is already a module item or a lower-case token
    of the file.
  - *E0159* (`report_second_aliases`) after E0158: the surviving aliases, grouped by module path.
    The first by (unit path, offset) is the module's alias; every other distinct alias gets E0159,
    with a safe fix that writes the first alias in its place and renames its uses, and no fix when
    that name is already a token of the file. An alias whose module has none yet but whose name
    already names another module gets E0159 with no fix, naming the first (#63). An import gets
    one form at most, the second-alias form first, and a reported alias claims neither its module
    nor its name.
- *Manifest* (`manifest.rs`). `read` returns `(Option<Manifest>, Vec<Diagnostic>)`. Keys are
  `toml::Spanned<String>`, so E0157 points at the key. Before parsing, a line scan of the
  `[dependencies]` table finds a repeated handle (bare or quoted key, `[dependencies.k]` table;
  `k.path` and `k.rev` lines are pieces of one declaration): E0157 at the repeat, which is blanked
  to the same length so the TOML parses; the first stays. A handle that is `std`, the package
  name, or not a module name is E0157 and dropped. E0157 does not stop the names pass. The
  manifest's diagnostics are sorted.
- *E0198* for an unknown root lists the handles: "agl.toml declares `a`, `b`" or "declares none".
- *Qualifier-writing fixes*: N-25 and N-29 already went through `by_name`, now the bound name;
  the type pass's `def_name` and its `R.f` fix use `Env::qualifier_in`.
- *Explanations and docs*: codes.rs for E0030, E0153, E0155, E0157, E0158, E0159, E0198; the
  diagnostics page; the omissions page row for E0030.

## Errors and recovery

| Code | Where | After it |
| --- | --- | --- |
| E0155 | `a.b.f()` in an expression (checker); `a.b.T` in a type, bound, pattern or `deprecated use` path (parser) | Expression: `Unknown`, import used, no E0199/E0162. Parser: node complete, names pass skipped as for any parse error |
| E0153 | Second import of one path, or binding a taken qualifier | Binds nothing (unchanged) |
| E0157 | Bad or repeated handle in agl.toml | Handle dropped; names pass runs |
| E0158 | Alias where the plain import would not clash | Alias still binds, so uses resolve |
| E0159 | Second alias of one module, or an alias already naming another module, in the package | Alias still binds |
| E0198 | Unknown root, listing handles | Binds, target `Unknown` (unchanged) |

## Spec gaps

- **PK-1** E0158's "the plain import would clash": another import of the file binds the alias's
  last segment. An alias equal to its own last segment is always E0158. When every import ending
  in one segment is aliased, only the first is E0158, so the fixes never combine into E0153
  (`check/1115`). A clash with a module item or a local is no reason for an alias (E0160 says
  rename the item).
- **PK-2** E0158's "safe fix removes it" also renames the uses; no fix when the plain name is
  already used in the file (`check/1115`, file `d`).
- **PK-3** E0159's "existing" alias is the first by (unit path, offset) (`check/1116`). One module
  twice in one file is E0153, not E0159 (`check/1117`). One alias for two modules is E0159 with
  no fix, ruled by the user (#63, DOC-SPEC rev 288; `check/1120`, `check/0040`).
- **PK-4** E0155's reach: expressions (checker, fix when the file imports the module), and every
  path with a qualifier slot (parser, review fix): types, bounds, `impl` headers, type arguments,
  constructor and `is` patterns, `deprecated use` (`check/1112`, `parse/1080`–`1084`).
  `import app` then `app.quotes.f()` is E0155, not E0199. `q.constant.field` and a local's
  `a.b.c` are not (`check/0039`).
- **PK-5** E0157 covers a handle that is not a lower-case module name, and a repeat, which TOML
  alone would reject as E0999 (now E0940, ruling #439) (`check/1113`). Supersedes N-3's silent drop.
- **PK-6** Fixes that write a qualifier use the file's alias for the module (`check/1118`,
  `check/1119`).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0045-import-alias` (from `1019`) | accepts | grammar |
| `parse/1079-import-alias-malformed`, `1085-as-is-reserved` | rejects | E0050 for `as` forms, `as` as a name |
| `parse/1080`–`1084` | rejects | E0155 in type, bound, pattern, `deprecated use`, `impl`, type arguments, `is` |
| `parse/1071-fn-path-malformed` | rejects | still E0050 for a malformed `FnPath` |
| `fmt/0027-import-alias`, `fmt/1052-import-alias-sorted` | accepts / rejects | sort by path, alias kept |
| `check/0039-imports-and-aliases` | accepts | one-token use, `item.Money.usd`, dependency roots, alias at a real clash, the spec's `ledger_client`, same alias in two files, alias in type and pattern, no E0155 on `q.const.field` or a local's chain |
| `check/1112-dotted-qualifier` | rejects | E0155 with and without import, through std, an unbound handle, `import app` |
| `check/1113-handles`, `1114-unknown-root-no-handles` | rejects | E0157 (std, own name, shape, reserved word, repeats); E0198 listing, and "none" |
| `check/1115-alias-without-clash` | rejects | E0158: no clash, repeats last segment, all-aliased group, no-fix |
| `check/1116-second-alias` | rejects | E0159 with and without fix |
| `check/0040-one-alias-one-module`, `check/1120-one-alias-two-modules` | accepts / rejects | one alias, one module across files (#63) |
| `check/1117-alias-clashes` | rejects | alias = item (E0160), alias = bound name (E0153), one path twice (E0153) |
| `check/1118`, `1119` | rejects | N-25 and N-29 fixes through an alias |
| `check/1004`, `1005`, `1010` | rejects | E0153 and E0198 messages |

## Review

- spec-reviewer (design): fix-then-ship. BLOCKER (PK-1 accepted needless aliases) fixed: strict
  reading. MAJORs fixed: bound qualifier resolved through its import's path, fallback kept only for
  an unbound handle; E0155 in `deprecated use`; cases added; N-3 superseded; #62 opened. MAJOR on
  PK-3's purpose clause: ruling #63. MINORs fixed: precedence spelled out, one path twice is
  E0153, E0162 before E0158, manifest scan reads quoted keys, tables and dotted keys.
- spec-reviewer (review, 7e7f2d1): fix-then-ship — 1 MAJOR fixed (an item of the bound module
  before a submodule's name, `quotes.sub.v`, is a member, not a dotted qualifier; a bound
  qualifier written at the base counts as used); 5 MINOR fixed: parser E0155 only at a name the
  path allows (no fix before `Self`), messages for a prefix whose import binds nothing and for an
  unbound handle, the `_` handle message, cases for `as` forms, `module m as n`, `a.b.c` and
  `a.b.Self` types, and `import app` used only as a base.
- rust-reviewer (review, 7e7f2d1): fix-then-ship — 3 MAJOR fixed: the dotted-qualifier search
  stops at the deepest module path (a 32,000-member chain went from ~80 s to under 1 s; unit test
  `a_long_chain_on_an_import_checks_in_linear_time`), E0159's fix is withheld when the name is a
  module item or bound by another import, and a module imported twice in a file is E0153's alone
  (no E0158 or E0159). MINOR fixed: manifest scan follows multi-line values and one-line strings,
  `needless_alias` is one pass by index, the file's words are read once per file for the alias
  fixes, the parser's E0155 message mentions an alias.
- rust-reviewer (review, 9c60897, E0159 for one alias naming two modules, #63): ship — 3 MINOR
  fixed: `check/1120` now pins the import that is both forms (second-alias wins, with its fix)
  and that a reported alias claims no module; closure parameter renamed.
