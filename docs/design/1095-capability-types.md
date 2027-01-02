# 1095: Capability types

**Implements:** DOC-SPEC 2 (`CapabilityDecl`), 3 ("Entry point", interface file), 8 ("Capability types"), 11, 13 (`net.serve`, `http.serve`), 14 (`reaches`). **Status:** built

## Scope
`capability type`, `TaskScope`, `Group<C>`, the std functions over `C`, and `main` with a capability type, in the checker, the interpreter and both native builds; docs and `agl guide`.
Later: `Foreign` (#1096); `query reaches`; the `oracle-diff` row. Known gap of the spec: a program function generic over `C`.

## Design
**Syntax.** `capability` is a contextual keyword: it starts a declaration only before `type`, after an optional `pub`, and is a plain name elsewhere. It parses to a `TypeDecl` with a `capability` flag and a record body, so every pass that walks type declarations sees one. No type parameters, no `opaque`, `requires` or `ensures`. It may be `@deprecated`, as any type may.

**Types.** A capability type is a named record whose definition carries the flag. The one test for "second-class" (`capture.rs`) answers yes for a prelude capability, `Task`, and a flagged type, and every rule that asks it holds for one: storage, capture, `var`, purity, never `Data`. Its own fields are the exception to the storage rule. Construction, field reads, patterns and record update are a record's.

**`C`.** The `.agli` listings say what the spec says: `fn C.group<T>(self, body: fn(Group<C>) -> T) -> T`, `fn Group<C>.spawn<T>(self, body: fn(C) -> T) -> Task<T>`, `pub fn channel<T>(io: C; …)`. In a std listing `C` is a type parameter that no call writes: it is left out of the explicit list, and it is bound to `Io`, `TaskScope` or a capability type. The owner `C` holds the methods of those three. `now`, `elapsed` and the accessors stay `Io`'s; `scope` is an accessor of all three. The checks keyed on ("Io", "group" | "within" | "shielded" | "isolate") and ("Group", "spawn") key on `C`.

**`Group<C>`** is the one place a capability type is a type argument. Bare `Group` is a missing argument. Another argument, a type parameter included, is `type-bound-not-satisfied`.

**IR.** A capability type lowers to an ordinary record: its parts, each `ValTy::Io`, then a hidden last field, the scope token. `io.scope` reads that field; on an `Io` or a `TaskScope` it is the value itself, and both of these, `Group<Io>` and `Group<TaskScope>` stay one token. `Group<X>` for a capability type `X` is `X`'s record too: the opener's own parts, not rebound, and the group's token as its scope. So what a spawned task captures belongs to the opener, whose frame outlives the group's wait. `g.io` rebinds the parts to the group's scope at each read, and `spawn` rebinds them in the new task.
Lowering rewrites a std call over `C` at a capability type, `select`'s arms included: the call gets the scope token, and each body that takes a `C` gets `X(part₁ in s, …, s)` for the scope `s` it is called with. Neither backend learns of capability types. The new std operations are two. `scope(parts…)` gives the scope of the first part, and makes the check for two worlds. `part in s` gives a token with the same limits in scope `s`: an unnarrowed part gives `s` itself, and a narrowed one a view under `s` that sees what the part sees.
- A body that is a literal is rewritten in place: it takes `s` and starts with a `let` for its own parameter. Its captures and what it takes stay its own, and there is no second closure.
- Any other body is evaluated once, where the argument stands, and called from a small literal. That literal is no frame of the program: a trace, and the site of a failed `requires`, read as they do for the same call on an `Io`.
- The literal holds the opener's parts. `within`, `shielded`, `isolate`, `task.each`, the servers and `group` all return after every body that they run, so those views outlive each use; a task on another worker only reads them.
- `part in s` makes a view (`narrows`), and so does `g.io`. Everywhere the emitter asks whether a value is a capability, so that its views stay with the caller (`makes_views`, `ret_value`), a record that holds one counts.

**The constructor** takes the scope of its first part. Under `agl test`, parts of two worlds are a misuse, as a task in a second world is (TS-R1). A record update is checked as a construction is.

**`main`.** With a capability type, lowering makes the entry a function of an `Io` that builds the value, each part by its accessor and narrowing call, and calls `main`.

**`reaches`** writes a capability type as `ImportIo(FsAdd, FsRead, Log)`: its parts' types, sorted, each once. `Group<X>` counts as `X`, and `Group<Io>` as `Io`, since that is what `g.io` gives (amends API-5, and `api/0003-reaches`).

## Errors and recovery
- `capability-part-invalid` (new), at a part's type: anything but a capability of DOC-SPEC 8's table, and `Io`, `Group`, `TaskScope` and a capability type. Once per part; the part then has an error type, so nothing else reports it. An unknown name is only that.
- `type-method-duplicate`, at a part or a method named `scope`, `group`, `within`, `shielded`, `isolate` or `checkpoint`.
- `type-value-mismatch` where a `C` is expected and another type is given: the message names the three.
- `type-main-signature-invalid` for another package's capability type, and for `TaskScope`. A private one is `name-private-type-exposed` and nothing else. One of any module of the package is accepted.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| CT-1 | Patterns and record update on a capability type | As on a record. Neither gives more than the holder had |
| CT-2 | Which scope does a constructed value have? | That of its first part. All parts share it (rule 2) |
| CT-3 | Parts of two simulated worlds | A misuse that ends the test, at the constructor or the update |
| CT-4 | Is `TaskScope` on a `reaches` line? | Yes, as every capability is |
| CT-5 | `Group` with no argument; `Group<Fs>`; `Group<C>` for a parameter | The missing-argument error of any generic type; `type-bound-not-satisfied` |
| CT-6 | May a program declare methods on a capability type? | Yes, with other names than the built-in ones |
| CT-8 | What a program over a capability type prints | What the same program over `Io` prints, traces included |
| CT-9 | `Group` on a `reaches` line | What it holds: `Group<Io>` is `Io`. Amends API-5 |
| CT-10 | May a capability type be `@deprecated`? | Yes: DOC-SPEC 5 allows it on a type, and the grammar now does too |
| CT-7 | A capability type in a foreign signature | `foreign-signature-type-invalid`, and so is `TaskScope` |

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0061`, `fmt/0042`, `parse/1198` | both | the form, its layout, `capability` as a name, a wrong body |
| `check/0198-capability-types` | accepts | declaring, building, parts, `scope`, every function over `C`, methods, CT-1, CT-6 |
| `check/1701-capability-part-invalid` | rejects | each wrong part, the reserved names |
| `check/1702-capability-type-second-class` | rejects | storage, capture, `==`, a pure function's call |
| `check/1703-capability-type-misused` | rejects | a missing part's use, a wrong `C`, CT-5, `now` on one, writing `C` at a call |
| `check/0199-main-capability-type`, `check/1704-main-capability-private`, `check/1705-main-task-scope`, `check/1706-main-dependency-capability` | both | `main` |
| `check/0200-capability-type-tasks`, `check/1707-capability-type-locks` | both | resources and tasks in a body's literal, `lines`, `chunks`, `select`, `serve_streams`; the locked-cell rules |
| `api/0051-reaches-capability-type` | accepts | `reaches`, CT-4, the declaration in the interface file |
| `test/0114-capability-types` | accepts | limits kept in tasks, deadlines and cancellation by the child's scope, a server |
| `test/1091-parts-of-two-worlds` | rejects | CT-3 |
| `run/0142-sim-capability-types` | accepts | the same in a seeded build; views counted |
| `run/0143-main-capability-type`, `agl-run/0404-main-capability-type-real` | accepts | `main` in each build |
| `check/1708-capability-part-test`, `check/1709-capability-type-late-mismatch`, `check/1710-deprecated-capability-type`, `parse/1199-capability-type-attribute`, `run/0146-capability-type-streams` | both | the review's findings |
| `run/0144-capability-type-bodies` | accepts | unjoined tasks with narrowed parts, a body evaluated once, a task joined under a deadline |
| `agl-run/0405-capability-type-unjoined-real` | accepts | the same under the real `Io` |
| `run/1009`, `run/1019`, `run/1030`, `run/1031` | rejects | traces: a literal body, a named one whose `requires` fails, and `main` that traps or returns `Err` |

## Review
- spec-reviewer (design, fb222b26): fix-then-ship. 1 BLOCKER, a group's views freed before its unjoined tasks end, and 6 MAJOR: all taken into the note and the cases
- spec-reviewer (review, cdbf11e4): fix-then-ship. 2 MAJOR, `@deprecated` unsettled (CT-10) and lowered calls that only `check/0200` held, and 1 MINOR: fixed in the fix pass
- rust-reviewer (review, cdbf11e4): fix-then-ship. 3 MAJOR, a `Test` part in a test file, two reports for one wrong part, an unpinned report, and 1 MINOR: fixed in the fix pass

## Seen, not filed
- A record with two fields of one name has no report: `type T = { a: Int, a: Int }`.
- A mismatched call of a std function over `C` shows that parameter as `_`.
