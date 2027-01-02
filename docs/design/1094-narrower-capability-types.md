# 1094: Narrower capability types

**Implements:** DOC-SPEC 8 "Narrowing", 13 (`std.fs`, `std.net`, `std.http`, `Console`, `Proc`), 3, 14 (`reaches`). **Status:** built

## Scope
`FsRead`, `FsAdd`, `NetConnect`, `NetListen`, `ConsolePrint`; the five calls that make them; `proc.only`; `http` client functions on `NetConnect`; `http.serve` and `serve_streams` with a `NetListen` beside `io: Io`. Checker, interpreter, both native builds, docs, `agl guide`.
Later: `C` in place of `Io`, `TaskScope` and capability types (#1095), `Foreign` (#1096), the `oracle-diff` rows (after #1092). `agl query reaches` is in the spec and has never been built; it waits for #1095, which needs to count parts.

## Design
**Types.** The five names join `Fs` in every list that names a capability: `PRELUDE_TYPES`, `NOT_DATA_PRELUDE`, `CAPABILITY_OWNERS`, `PRELUDE_OWNERS`, `SECOND_CLASS`, `CAPABILITIES`. Six lists of one thing drift, so they become one table in `types/env.rs` (or where all can reach it), and each list adds only what is its own. Each new type lowers to `ValTy::Io`, as `Fs` does.

**Methods.** The `.agli` listings spell out each narrower type's methods, with the spec's names and results. `FsRead.write_string` is then `name-member-unknown` with no new code.

**Run time.** What a type already refuses needs no run-time check. `read_only`, `connect_only`, `listen_only` and `print_only` return their receiver; lowering names the wide owner for every method of a narrower type (`FsRead.dir` lowers as `Fs.dir`), so the interpreter, `narrows` and both native builds see the owners they know, and a view made through a narrower type is freed as today. The narrowing calls are the only new entries. The `read_only` flag of `Lens`, `Cap`, `View` and the host file code goes away. `add_only` takes its place as a flag, `add_only: bool`, since `write_string` on an `FsAdd` does something else than on an `Fs`. So `add_only` makes a view in a native build, and `read_only` no longer does (`view.rs` `narrows`).

An add-only view, in this order: above the root is `Denied(path)`; the root, and any path where something exists, a directory and a dangling link included, is `Exists(path)`; then the checks `Fs` makes (a missing parent is `NotFound`). `write_string`, `write_bytes` and `create` publish without replacing: the real builds link the temporary file to its name, which fails when the name is taken, then remove the temporary name. So two tasks that add one path cannot both succeed. An add does not follow a link at the end of its path: a link there, dangling or leaving the view, is a path that exists. `dir` keeps the flag. `create` checks when it is called, and `finish` again: a path taken in between is `Err(stream.File(Exists(path)))`. `make_dir` behaves as on `Fs`.

**`proc.only`** makes a view as `net.only` does: a list, intersected when nested, looked up on the exact pointer. Names are compared exactly, unlike hosts. `run` checks: the io point, then the list (`Denied(program)`), then the lookup. The simulated and real paths share the check.

**HTTP.** Client functions take a `NetConnect`, and their checks do not change (NH-2). `http.serve(io, net; …)` binds through `net`: a host its `only` leaves out is `Err(Connect(net.Denied(host)))`, at the point where `net.listen` gives `Denied`. Its tasks and its wait belong to `io`.

**The fix.** In `mismatch`, when the two types are a pair of the narrowing table (`Fs`→`FsRead`, `FsAdd`; `Net`→`NetConnect`, `NetListen`; `Console`→`ConsolePrint`) and the value is a name, a field, a call or a method call, the diagnostic gets a safe fix that inserts the call after it. The value checked is a branch's own value, so `if c { io.fs } else { f }` gets two fixes. A value of any other form gets none; a block around one is such a form only when it reaches `mismatch` whole.

## Errors and recovery
No new code. `type-value-mismatch` gains the fix. A package type named `FsRead` is the same error as one named `Fs`.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| NC-1 | The order of an add-only view's checks | As above: `Denied` above the root, `Exists`, then `Fs`'s own checks. "A path that exists is `Exists`" wins over `Failed("is a directory")`. `make_dir(".")` of a real view above its root stays `Exists`, as on `Fs` (AR-28), where the simulated one gives `Denied` |
| NC-2 | A path taken between `create` and `finish` | `finish` gives `stream.File(Exists(path))`, and the file that took it stays |
| NC-3 | A file system without hard links, for an add | `Failed(reason)`, also where the host says `EPERM`, which is `Denied` elsewhere (AR-29). A copy in place would show a half-written file. When only removing the temporary name fails, the add has succeeded: `Ok` |
| NC-4 | `proc.only` in a nested call, and an empty list | Both lists must allow the name; an empty list allows none |
| NC-5 | `http.serve` on a `NetListen` that leaves `host` out | `Connect(Denied(host))`, in `net.listen`'s order |
| NC-6 | Does `FsRead` keep `Denied` for a write? | No, the type refuses it. Replaces the `read_only` parts of SM-9, SM-17, ST-13, SIM-33 and AR-28, and adds the link to AR-30's publish |
| NC-7 | `http.serve` given capabilities of two worlds | The server runs in the world of `io`, its first capability (SI-8); `net` gives only its host list |

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0197-narrower-types` | accepts | every narrowing call, `dir` and `only` keep the type |
| `check/1699-narrower-type-members` | rejects | each missing member; storing one |
| `check/1700-narrower-type-mismatch` | rejects | wide to narrow with the fix, narrow to wide and narrow to narrow without |
| `fix/0033-narrowing-calls` | accepts | the fix checks clean |
| `api/0050-reaches-narrower` | accepts | `reaches` names them |
| `test/0111-add-only-files` | accepts | NC-1, NC-2 under simulation, a race of two tasks |
| `test/0112-narrowed-programs-and-servers` | accepts | NC-4, NC-5 |
| `run/0139-sim-narrower-types` | accepts | the same in a seeded native build |
| `run/0140-sim-serve-off-the-list`, `agl-run/0403-serve-off-the-list-real` | accepts | NC-5 in both native builds |
| `run/0141-sim-narrower-views-freed` | accepts | `dir` on an `FsRead` and an `FsAdd` in a loop frees its views |
| `run/1008-sim-add-exists` | rejects | `Err(Exists)` from `main` with its trace |
| `agl-run/0401-fs-add-only-real`, `agl-run/0402-proc-only-real` | accepts | the real `Io` |
| `agl-run/1181-proc-only-denied-real` | rejects | `Denied` from `main` |
| unit tests in both hosts | | a dangling link and one out of the view are `Exists`; a link error is `Failed` (NC-3) |

Cases that pass a `Net` to `http` or write through `read_only` move to the new forms. A case whose only point was the run-time refusal of a write (`run/0038`, `agl-run/1260`) turns to `add_only`, or goes when another holds it.

## Review
- spec-reviewer (design, 9f2b67cd): fix-then-ship. 8 MAJOR and 3 MINOR, all taken into the note and the cases
- spec-reviewer (review, f9e8ede9): fix-then-ship. 1 MAJOR, `run/0141` did not count its views, and 3 MINOR: fixed, or stated in NC-1
- rust-reviewer (review, f9e8ede9): fix-then-ship. 1 MAJOR, an empty `only` list had no compiled case: fixed
