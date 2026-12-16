# 800: `agl check` type-checks a file

**Implements:** DOC-SPEC 14 (`agl check [path]`: "Parses and checks. Reports every diagnostic it
can"; exit 1 "when diagnostics or failures were reported"), ruling on #800 (2026-12-16).
**Replaces:** design 006's choice that a path with no `agl.toml` gets only the per-file syntax and
layout checks. **Status:** built

## Scope

`agl check <path>` where `<path>` is a file, or a directory with no `agl.toml` of its own (also
`agl check` with no path run in such a directory). Today each `.agl` file there gets the lexer,
the parser and the layout check, and nothing else, so `let x: Int = "s"` exits 0 (#800). After
this slice every such file gets the full package check:

- **In a package.** The nearest ancestor directory of the file that holds an `agl.toml` is its
  package, when the file is one of its source files (`src/**/*.agl`, `spec/**/*.agl`). That
  package is checked once, with its path dependencies, as `agl check <package>` checks it; only
  the diagnostics of the files named are printed.
- **Alone.** Any other file is checked as a package of one module against std.

`agl check <dir-with-agl.toml>` is unchanged. `agl fmt`, `agl fix`, `agl run`, `agl build` and
`agl test` are unchanged: the last four still need a package.

## Design

All in `crates/agl/src/main.rs` (`check`), with the path work in `driver.rs`.

1. **Collect.** The path's files: the path itself when it is a file, else `agl_files(path)`
   (hidden directories and `target` skipped, as now). None: the usage error, as now.
2. **Group.** For each file, `driver::enclosing_package(file)`: the nearest ancestor (of the path
   made absolute against the current directory) holding `agl.toml`, and the file's path
   relative to it, kept only when `is_source_path` holds. Files that share a package form one
   group, in first-seen order; each other file is alone (CKF-5). A file belongs to its nearest
   package.
3. **Package group.** `read_package` + `check_with_dependencies` once, as `check_package` does.
   - When the package root lies at or under the path (`agl check dir` over a tree of packages),
     the whole report prints, manifest included, each file under the package root as reached
     joined to its package-relative path (`app/agl.toml`), so two packages never print the same
     name (CKF-3, CKF-4).
   - Otherwise (the path is a file, or a directory inside the package) only the `FileReport`s of
     the group's files print, in package order, each renamed to the path the file was reached by.
     The exit status is still the package check's: 1 if any file of the package, its manifest or
     a dependency has a diagnostic. A file's own check can be cut short by a sibling (types wait
     until every file parses; constants wait for a clean package, TL-5), so it never passes
     while the package fails. When diagnostics were hidden, one line on stderr says so, in text
     and `--json` mode alike: `agl: <root>: N diagnostic(s) in other files; agl check <root>
     lists them` (CKF-1).
4. **Alone.** Parse the file. Its `module` line names the package and the place: `module a`
   goes to `src/<file name>` in package `a`; `module a.b.c` to `src/b/c/<file name>`; `module
   a.spec[.x…]` to `spec/[x…/]<file name>`, so the module line always matches. The file name is
   kept, so `foo_test.agl` is a unit-test file and a file with no `.agl` extension is checked
   anyway, as package mode would treat them. The manifest is synthetic: `name = "a"`, `version =
   "0.1.0"`, `edition = "2027"`. Its diagnostics (only a reserved name such as `module std`
   reaches one) are moved onto the span of the module line's first segment, same code and
   message, so nothing is silenced. The exit status is the synthetic package's. A file with no
   readable `module` line (a decoding error, a syntax error before or inside it, no line at all)
   keeps today's `fmt::check_file` path, so what it prints is unchanged (CKF-2).
5. **Output order.** Groups and lone files print in the order their first file was collected.

The CLI keeps one optional `PATH`: several files at once are a directory. Widening `check` to
several paths is a CLI change of its own.

## Errors and recovery

No new diagnostic code. Syntax and layout diagnostics (E0001 to E0010, `format-*`) come from the
same passes as before: the package check runs the lexer, the parser and the layout check per file
and reports E0010 only on files with no syntax error (F-2), as `fmt::check_file` does. A file
whose module line cannot be read never reaches the package check. A read error is the usage
error (exit 2), as now. A dependency that cannot be read stops the group with the usage error,
as `check_package` does. Never panics: the synthetic package is built only from a parsed module
path.

## Spec gaps

DOC-SPEC 14 does not say what `agl check` does on a file. Ruling #800 settles it; the choices
below it go into decisions as CKF-1 to CKF-5:

| ID | Question | Choice |
| --- | --- | --- |
| CKF-1 | A source file, or a directory, inside a package | Its package is checked; only the named files' diagnostics print; the exit status is the package's, with a stderr line counting the hidden ones |
| CKF-2 | A file in no package | A package of one module named by its `module` line, at the path that line implies; the synthetic manifest's diagnostics move to the module line; the exit status is that package's. No readable line: the syntax and layout check, as before |
| CKF-3 | A directory with no `agl.toml` | Each file by CKF-1, CKF-2 or CKF-5, each package checked once; a package whose root is under the directory prints its whole report |
| CKF-4 | Where the diagnostics say they are | The path the file was reached by, as the old single-file check printed it, in text and JSON |
| CKF-5 | A `.agl` file under a package that the package's read does not include (`examples/e.agl`, `src/.hid/h.agl`, a file through a directory symlink) | Checked alone (CKF-2), decided from what `read_package` returned, so a named file is never dropped. Its imports of the package's modules do not resolve, so it is a false reject there, which is safe |

## Conformance plan

The suite under `conformance/check` runs the checker library on package directories; what this
slice changes is how the CLI finds a package for a path, so the cases are CLI tests in
`crates/agl/tests/cli.rs`.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check_types_a_lone_file` | rejects | #800's example: `type-value-mismatch`, exit 1, text and JSON, same lines as package mode but for the path (CKF-2, CKF-4) |
| `check_passes_a_clean_lone_file` | accepts | exit 0, no output (CKF-2) |
| `check_proves_refinements_in_a_lone_file` | rejects | `http.text(700, "x")`: `contract-refinement-not-proved` (CKF-2) |
| `check_lone_file_in_a_nested_module` | accepts | `module app.a.b` and `module app.spec` check clean, no `name-module-line-mismatch` (CKF-2) |
| `check_lone_file_named_std` | rejects | `module std`: the manifest's diagnostic on the module line, exit 1 (CKF-2) |
| `check_a_file_in_a_package_shows_only_that_file` | rejects | a type error in `src/main.agl` caused by a sibling's signature prints; the sibling's own diagnostic does not; stderr counts it (CKF-1) |
| `check_a_clean_file_in_a_package` | accepts | clean package: exit 0, no output (CKF-1) |
| `check_a_clean_file_with_a_broken_sibling` | rejects | no stdout, exit 1, stderr count, also under `--json` (CKF-1) |
| `check_a_file_whose_error_a_sibling_hides` | rejects | the named file's type error is never computed behind a sibling's syntax error: exit 1, stderr count (CKF-1) |
| `check_a_directory_of_lone_files` | rejects | two files, one with a type error: only it is reported (CKF-3) |
| `check_a_directory_inside_a_package` | rejects | `agl check src/b` prints only that directory's files (CKF-1, CKF-3) |
| `check_a_directory_holding_a_package` | rejects | `agl check dir` over `dir/app/`: the manifest diagnostic prints (CKF-3) |
| `check_a_non_source_file_in_a_package` | rejects | `examples/e.agl` with a type error is checked alone (CKF-5) |
| `check_reports_e0010_and_passes_a_canonical_file` (kept) | both | layout unchanged on a lone file |
| `check_lone_file_syntax_unchanged` | rejects | a syntax error and a file with no `module` line print what they printed before (CKF-2 fallback) |

## Seen, not filed

- A file under `outer/src/inner/` with its own `agl.toml` is grouped with `inner`, while
  `agl check outer` checks it as module `outer.inner`. Nested packages inside `src/` are not a
  layout anyone uses.

## Review

- spec-reviewer (design): fix-then-ship — BLOCKER (lone `module std` silenced) and 3 MAJOR (CKF-5 unrecorded, package under a directory path, missing cases) fixed in this revision; MINOR file-name and check.md line 6 taken
- spec-reviewer (review, 7ddbc709): fix-then-ship — BLOCKER (file through a directory symlink in `src/` accepted unchecked) and MAJOR (CKF-5 wording) fixed in 2b50701a and this commit; 2 MINOR case gaps added
- rust-reviewer (review, 7ddbc709): fix-then-ship — 2 MAJOR (same symlink accept; grouping untested) and 3 MINOR (`skipped_dir`, dead arms in `check_lone`, hint quoting) fixed in 2b50701a
