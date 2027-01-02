# 1101: Listing widened access

**Implements:** DOC-SPEC 3, "Loosened safeguards" (the rows access of a function, capability type, narrowing, trust in C). **Status:** built

## Scope
Four more entries in `oracle::ROWS` (design 1092), in `oracle/access.rs`, with their data in `Summary`. `Row` gains `Access`, `CapabilityType`, `Narrowing` and `Trust`, in the order of the spec's table.

## Design
- **What a type grants** is a set of grants. Each of `NetConnect`, `NetListen`, `FsRead`, `FsAdd`, `Rand`, `Env`, `Proc`, `ConsolePrint`, `Foreign` is one of its own. `Net` is both of its narrow types and nothing more. `Fs` is `FsRead`, `FsAdd` and a grant of its own (replace, rename, remove). `Console` is `ConsolePrint` and a grant of its own (standard input). `Io` is all of them. `rand.Secure` grants what `Rand` does. `Clock`, `Log` and `TaskScope` grant nothing that counts. A capability type and `Group<C>` are the union of what they hold; a dependency's capability type is opened too. The table sits beside the shared table of capability types in `std_lib.rs`.
- **Access of a function.** What its parameters grant, the receiver included. A matched function whose set gains a grant is listed at the first parameter that brings one: `access widened`, with the old and the new capability parameter types as text (`before: FsRead`, `after:  Fs`, `none` for no parameter). A capability type of this package that both versions have counts as what the old and the new one both grant, so its growth is its own line. Where the text names two capability types, a line for each gives its parts. A function type parameter grants nothing: its caller supplies the capability.
- **Capability type.** A matched one is listed once when it gains a part, whatever the part grants, or when a part's set gains a grant. Parts match by name, and a part left over on each side with an equal set is a renamed one. Each part is judged alone, since each has limits of its own: `{ input: FsRead, output: Fs }` with `input` made an `Fs` is listed. The line says `gains access`, before and after the parts, and one more line, `taken by:`, with the functions of the new version that take it, directly or in a `Group`, by name in order, at most ten and then a count.
- **Narrowing.** Each call in the table of section 8 (`read_only`, `add_only`, `connect_only`, `listen_only`, `print_only`, `dir`, `net.only`, `proc.only`, resolved by type, not by name) in a function or method, closures in it included. They match as clauses do: equal text with equal constants first, then the same call with other arguments (`narrowing changed`), and the rest are `narrowing removed`. The text of a call is the call alone, without its receiver, so `io.fs.dir("a").read_only()` becoming `io.fs.read_only()` lists one line, for `dir`. An item that is gone lists its calls too, except one that is new with equal text in another item.
- **Trust in C.** A `foreign fn` that has `@trusted_pure`, where the one it matches has not, or that matches none: `trusted pure`, with both declarations as text, or the new one's alone. Test files count here. A new one is listed although it is new.
- Test files take no part in the other three rows: `t.io` holds everything.

## Errors and recovery
None new. Both packages check before `diff` runs.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| OA-1 | A function that swaps one grant for another, `NetConnect` for `FsRead` | Listed: it gained one |
| OA-2 | `Clock` or `Log` as a new part of a capability type | Listed: the spec says "gains a part". As a new parameter of a function it is not |
| OA-3 | A call moved from one function to another | Listed as removed in the first. The new place may not guard the same value |
| OA-4 | A function that is new and takes `Io` | Not listed, by the spec. Its callers are, when they had to widen |
| OA-5 | `Io` to a capability type with the same grants, and back | Not listed |
| OA-6 | `main` | A function like the others |
| OA-7 | `files.read_only()` is gone because the function now takes an `FsRead` | Listed, by the spec's wording. The reader sees the narrower parameter beside it |
| OA-9 | `a(c: NetConnect, l: NetListen)` becomes `a(c: Net)` | Not listed: together they granted the same |
| OA-10 | `let root = "data"` inside the function, used in `dir(root)`, changes | Not listed. A package constant is |
| OA-8 | An interface method's own parameters | Not compared. Each `impl` is |

## Review
- spec-reviewer (design, 343746d0): fix-then-ship; 6 MAJOR and 2 MINOR applied before the build
- spec-reviewer (review, 162cd0e5): fix-then-ship; 4 MAJOR and 1 MINOR fixed, 1 recorded
- rust-reviewer (review, 162cd0e5): fix-then-ship; 1 MAJOR, 1 MINOR fixed

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `oracle/0012-clean-access-narrowed` | accepts | narrower parameters and parts, `Clock`, `Log`, `TaskScope` added, renames, a new function, OA-2, OA-4, OA-5, tests |
| `oracle/1035-access-widened` | rejects | each pair of the order, a receiver, `Group`, OA-1, OA-6, a dependency's type |
| `oracle/1036-capability-type-widened` | rejects | a new part, a wider part, listed once with its functions, a `Group` of one |
| `oracle/1037-narrowing-removed` | rejects | each call of the table, changed and removed, OA-3, a method of the same name on another type is not one |
| `oracle/1038-trusted-pure-added` | rejects | gained, and new |
| `oracle/1039-access-json` | rejects | `--json` for the four rows |
