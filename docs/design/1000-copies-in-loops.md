# 1000: list the copies a loop makes on every pass

**Implements:** DOC-SPEC 10 (Memory rules 1 to 3, the copy tools), 14 (`agl query`). **Invariants:** INV-9, INV-11. **Status:** reviewed. The spec text is in the spec at rev 934. The section "Settled at review" wins over the text above it.

**Scope.** `agl query copies`, with no function name, lists each write that copies a whole collection on every pass of a loop. It covers the package's own files, not its tests or dependencies. Left out: `agl query copies <fn>`, in the spec but unbuilt (#669), and removing any copy.

## 1. A query, not a check

- **An error is wrong.** `history.push(state)` then `state.push(x)` must copy when every state is kept. AGL has no warnings and no way to silence a diagnostic (DOC-SPEC 14, INV-11), so that correct program could never check clean.
- **A `note` is wrong too.** Nothing emits one today, and it would stay on correct programs for good.
- **The cost of a query:** a model writing cold runs it only when told. So the guide says to, once the tests pass. #999's check covers the one shape that always has a better form.

**The spec and the issue differ.** DOC-SPEC 10 lets `query copies <fn>` list sites that never copy, but it must miss none. That lists nearly every write through a `mut` parameter. The issue wants silence on a copy the compiler removes. So the form with no name lists only what it can prove, and `<fn>` keeps its contract.

## 2. What decides that a write copies

A write copies when the value has a second owner at that moment. Counts are from `agl build`, 1,000 passes:

| Second owner | Example | Copies | The report's `instead:` |
| --- | --- | --- | --- |
| A parameter not `mut` | `var out = xs`, `out.push(x)`, called in a loop | 1,000 | Take it as `mut` (0), if the caller does not need the old value |
| A name used after the write | `let old = xs`, `xs.push(i)`, `old.len()` | 1,000 | Read what you need first (0) |
| A name used only before it | The compiler ends `old` early | **0** | Not listed |
| What stored it | `state.push(i)`, `history.push(state)` | 999 | Nothing, if both are kept |
| What it was read from | `guard let Some(x) = m.get(k)`, `var g = x`, `g.push(i)` | 1,000 | `update`, if it is put back |
| A pattern's name | The same with `m.remove(k)` | 1,000 | `update`; or `m.remove(k).ok_or(e)?` (0) |
| A closure used later | `let f = fn(k) { xs.len() + k }`, `xs.push(i)` | 1,000 | Capture only the part it uses |
| A value from before the loop | `var free = first`, above the loop | 1 | Not listed |

**The rule.** A write is listed when all of these hold:

1. It changes a List, Map, Set, Deque, Slots or Lru, itself or through a call that writes a `mut` argument. Field paths count: after `let old = s`, writing `s.n` copies no buffer, and `s.items.push(i)` copies one.
2. The first time a pass reaches it, by **every** path, the value has a second owner gained inside that loop: on this pass, or late in the one before.
3. That owner is alive at the write.
4. The loop can go round again after it, so a write followed by `return` is not listed. The loop may be in a caller. A function literal that a List or `Seq` method runs for each item counts as a loop body.

**The stage is the IR.** Generic functions have real types there, and every write is an `Arg::Mut` place. The checker cannot see which names end early.

**`agl run` and `agl build` differ.** The interpreter keeps a name until its block ends, so the third row copies there: 20,000 passes took 1.35 s, against 0.01 s without the `let`. The query describes `agl build`, which the gate measures, and shares its last-use pass so the two cannot drift. The 24 December ruling allows such differences.

## 3. The report

```
src/main.agl:5:3 push copies `out` each time the loop at 11:3 reaches it
  also held by: `xs`, the parameter at 3:8
  instead: take `xs` as `mut`, if the caller does not need the old value
```

One entry per written line, by position; `--json` has the same fields. The exit status is 0 with or without entries, as for `overflow`.

**Where it meets #999.** `agl check` reports a get, change, put back at the line of the **get**. The query skips the **change** lines of a shape that #999 reports. It still judges the put, which writes another collection. So:

- A check between get and put, a change under an `if`, or no put at all: #999 is silent, and the query lists the change.
- Nested changes: #999 reports the inner get, and the query lists the inner put, which copies the outer item. Two lines, two copies.

## 4. What it cannot see

- **Text or lists rebuilt in a loop:** `s = f"{s}{x}"` took 6.8 s for 200,000 passes. Nothing shared is written (question 2).
- Sharing on some passes only, such as a `log.push(acc)` under an `if`.
- Owners behind a stored function value, a channel, a `Locked` cell, a task or a recursive call, or kept by `let _ = m.remove(k)`.
- Items that began as one value, as `list.repeat(item, count: n)` makes them. Each copies once.
- Size and effect: three items look like a million, and an `insert` that changes nothing copies nothing but is listed.

## 5. Showing a program clean

It prints nothing. By reading the writes in each source:

- **`bench/suite`, the fourteen and the kernels:** no lines. `dijkstra`'s `var free = first` copies once, before its loop.
- **`g1/tasks`:** no lines from the query. `08` line 18 (`group.push`) and `28` line 20 (`changed.replace`) copy on every pass, and both are #999's. Its third PR names only `08`, so `28` would start to fail `agl check`.

A test runs the query over both folders and expects no output.

## 6. Questions for the owner

1. **May `copies` with no name list only proved copies, while `<fn>` still lists every possible one?** Default: yes.
2. **Should text rebuilt in a loop be listed too?** Default: not here, but as its own issue soon, since it is the slowest shape measured. Its fix differs (collect parts, then `string.concat`), and it would list `word-count` line 39, where the text is a few syllables.
3. **Is one guide line enough of a signal?** Default: yes, then measure (DOC-BRIEF open question 10). If cold programs keep these copies, `agl test` could end with a line that counts them.

**Seen, not filed:** the pattern's-name row above. `guard let Some(x) = m.remove(k)` is a natural way to take a value out, and it copies because a pattern's name never ends early (BK-18). It is worth an issue.

## 7. Proposed spec text (not applied)

**DOC-SPEC 10**, "Three tools make copies visible" becomes "These tools make copies visible", with a new row above `agl query copies <fn>`, whose row stays as it is:

| Tool | Reports |
| --- | --- |
| `agl query copies` | Writes in the package, outside its tests, found to copy a whole collection when a loop reaches them, with the other owner |

**DOC-SPEC 10**, after that table:

> **Copies in loops.** `agl query copies` with no function lists a write to a `List`, `Map`, `Set`, `Deque`, `Slots` or `Lru` when, after the loop's first pass, the collection has a second owner whenever the loop reaches the write. After `m.get(k).or(d)` this holds only for a key that is present. It leaves out a write whose other owner the compiled program has already released, and a change that is part of a shape `format-element-copy-redundant` reports. It describes `agl build`; `agl run` may hold a value longer and copy at more lines. It can miss a copy, so an empty list is not a proof. A listed line is not an error: a program that keeps both values needs the copy.

**DOC-SPEC 14**, "Queries and refactors", the row `query copies <fn>` becomes:

| Command | Answers or does |
| --- | --- |
| `query copies [fn]` | With a function, every site in it where a buffer can be copied, with the cause. Without one, the copies found in loops (section 10) |

**DOC-SPEC 16**, item 13: "three tools" becomes "tools".

## 8. Conformance cases

A listing exits 0, so by QY-5 it is a `0NNN` case. Numbers come from `next-case.sh`.

| Case | Kind | Goes red when |
| --- | --- | --- |
| `query/…-copies-owners` | lists | A second owner of section 2 is missed, or its line or `instead:` is wrong |
| `query/…-copies-silent` | silent | An early-ended name, `remove(k).ok_or(e)?`, a copy made once, a write before `return`, a number field, or a write outside the `if` that shares, is listed |
| `query/…-copies-nested-loops` | lists | `var r = base` outside and `r.push` inside is listed twice, or names the inner loop |
| `query/…-copies-update-shape` | lists | A change line #999 reports is listed, or the outer half of a nested change is not |
| `query/…-copies-calls` | lists | A callee that copies its parameter is missed, or one that never writes its `mut` parameter is listed |
| `query/…-copies-literals` | lists | A body given to `map` or `fold` is missed, or one given to `Option.map` is listed |
| `query/…-copies-json` | lists | A field is missing |
| `query/1…-copies-with-fn`, `1…-copies-check-error` | rejects | `copies <fn>`, or a package with errors, does not stop with its message |
| `agl-run/…-build-copies-stats` | accepts, exact `copies` | The programs of the first two cases stop copying, or start to |

## 9. Code, PRs, guide

- **Last uses:** move `agl-llvm/src/own.rs` to `agl-ir/src/own.rs`; it reads only the IR. The backend runs it on function bodies and not on closures, so the query does the same.
- **Names and lines:** the IR lacks them. Slots have no names, and `while` and range loops no position. `lower/body.rs` adds both.
- **The rule:** new `agl-ir/src/query/copies.rs`. It keeps the proved second owners of each place. Paths that meet keep what both have. Each loop is judged by itself. Its body starts from its back edges only (the body's end and each `continue`), walked until nothing changes, because the way in from above has no second owner yet and would hide `history.push(state)`. A write in an inner loop is also judged for the outer one, at the first time an outer pass reaches it, before its own copy has made the value unique.
- **The skip:** `lower_package` drops `format` reports, so #999's detector must also hand its change lines to the program.
- **Command:** `agl/src/main.rs`, `docs/toolchain/query.md`.

| PR | Holds |
| --- | --- |
| 1. `feat(cli): list copies made on every pass of a loop` | All of this within one function. Starts after #999's third PR; if that slips, #999 adds the skip and its case |
| 2. `feat(cli): follow calls in agl query copies` | Two facts per function ("copies parameter k", "writes `mut` parameter k"), bodies given to list and `Seq` methods, the clean-program test (it needs #999's third PR, or `08` and `28` are listed), the guide. `Fixes #1000` |

**Guide**, 115 bytes after the paragraph on `agl query`:

> Once the tests pass, run `agl query copies`: it lists lines that copy a whole collection on every pass of a loop.

Cut 116 bytes, each said nearby: "`agl test` checks the package first: a package with diagnostics runs no tests."; "; `args` reach `main`"; and the example line `agl --json test`. The guide then prints 39,997 of 40,000 bytes. #999 plans none of these cuts, but it is itself now 57 bytes short, since the guide grew by 72.

## Settled at review

- **`.or(D)`:** a write after `m.get(k).or(d)` is listed, marked "when the key is present". It is the commonest group-by.
- **Not owners:** what `Set.insert`, a `Map` key or `List.replace` may not have stored.
- **The walk:** a back edge starts as not yet visited, and the meet ignores it until it is. "Late in the one before" in rule 2 reads "in any earlier pass".
- **What ends an owner:** a pop from the container, a new value for it, or passing it as `mut` to a function that may empty it.
- **Cut from the first version:** the `instead:` line, calls and function-literal bodies. Section 4 gains them, with `ensures xs != old(xs)`, a helper that stores its argument, and a method that copies on each call.
- **PRs:** 1, a refactor: `own.rs` moves to `agl-ir`, slots get names and loops positions. 2, `feat(cli): list copies made in a loop`: the query within one function, the cases, `docs/decisions.md` rows, the guide line; `Fixes #1000`. Calls follow as an issue of their own.
- **Cases:** `copies-silent` gains `d_stack_pop`, `e_stack_reset`, `o_callclear`, `c_seen_set` and `l_replace_missing` from the review; `copies-owners` gains `f_continue` and `s_groupby_real`. `copies-calls` and `copies-literals` wait with the calls.
- **Guide:** "Once the tests pass, run `agl query copies`: it lists lines that copy a whole collection when a loop reaches them."

## Left for later

Each of these is a copy that `agl query copies` does not list. An empty list is not a proof, so none makes it wrong.

- **Calls:** a write through a `mut` parameter of a function that a loop calls, a helper that stores its argument, and a method that copies on each call.
- **Function literals:** the body of a closure is not read, so neither is one given to `each`, `fold` or `update`.
- **A `defer`:** a write inside one is never listed, though it runs on each pass. `defer out.push(i)` after `var out = xs` copies 1,000 times in 1,000 passes, and so do `defer add(mut out, x: i)` and a `defer state.push(i)` before `history.push(state)`. The query knows only that a deferred call may change its place.
- **A pattern that leaves a field out:** `let Bag(items: _, n: k) = s` holds the whole record to the end of the pass, so `s.items.push(i)` after it copies. No name holds the list, so by LC-5 no line could say what does. With `items` named, the line is there.
- **A tuple pattern:** `let (old, k) = (a, i)`, then `a.push(i)` and a read of `old`, copies 1,000 times in 1,000 passes. `let old = a` has its line.
- **Contracts:** `ensures xs != old(xs)` keeps the old value, which makes the write copy.
- **A generic function with no instance**, and a constant as the other owner.
- **The `instead:` line** of section 3.
- **`agl query copies <fn>`** (#669).

## Measured

Release `agl`, seconds of the whole command and its peak memory. `agl check` runs first in both.

| Input | N | `check` | `query copies` |
| --- | --- | --- | --- |
| One loop with N `defer a.push(i)` and N `if c { continue }` | 500 | 0.13 s, 22 MB | 0.13 s, 20 MB |
| | 1,000 | 0.47 s, 32 MB | 0.46 s, 26 MB |
| | 2,000 | 1.84 s, 46 MB | 1.79 s, 39 MB |
| `history.push(stack)` in a loop, then an inner loop whose `match` has N arms that each `stack.push(..)` | 500 | 0.01 s, 18 MB | 0.15 s, 17 MB |
| | 1,000 | 0.03 s, 23 MB | 0.29 s, 21 MB |
| | 2,000 | 0.06 s, 34 MB | 0.60 s, 29 MB |
| One loop of N `if`s that push to 8 lists and store them in 16 histories | 1,000 | 0.06 s, 40 MB | 0.05 s, 31 MB |
| | 2,000 | 0.11 s, 64 MB | 0.10 s, 50 MB |
| | 4,000 | 0.21 s, 118 MB | 0.21 s, 97 MB |

- **The first grows with the square of N in `check` itself.** The query adds nothing that shows. Before a jump ended each changed place once, N = 2,000 took it 2.41 s and 380 MB.
- **The second is stopped by the budget (LC-9).** A plain copying loop above it in the same function has its line at N = 450 and loses it at N = 500: loops are judged from the last to the first, and the steps are gone. That is a miss, not a wrong line, and other functions keep theirs.
- **N `defer`s of N different lists** with N `continue`s still make N × N events: 98 MB at N = 1,000, against 36 MB for `check`, in the same time.

**The copies are real.** `kinds` of `query/0058`, a type at a time, 1,000 passes: the `Deque` and `Slots` writes made 1,000 copies each, and the `Lru` write 4,994, as it copies nodes of its index too. `Map.pop`, `Set.pop` and `update_all` came to `main` meanwhile. They count as writes, and as letting items go: `query/0061`, with the counts in `agl-run/0383`.

## Review

- spec-reviewer (design): fix-then-ship. 6 MAJOR and 3 MINOR settled above
- spec-reviewer (review, 041c5419): ship
- spec-reviewer (db30c942, 4,200 generated loops built and counted): ship. No false line in 118,534 writes that a line covers; the tuple pattern was missing under "Left for later"
- rust-reviewer (review, 041c5419): fix-then-ship. 1 MAJOR and 5 MINOR, all fixed:
  - no case with a `defer`, a `select` or a tree as owner: f888bdf0. `query/0060` goes red when `continue` skips the deferred calls, and when the end of a block does
  - N × N events for N `defer`s and N `continue`s: a43b68c8
  - a meet that cost more than it charged: d3e11fb0
  - a write that changes nothing, in `docs/toolchain/query.md`: 6a73b67c
  - a name bound by a record's pattern: 9bd07981, `query/0063`
  - cases that did not pin LC-5 and LC-6: d0fe9aec, `query/0062` and `query/0060`
  - `let f = fn(k: Int) { xs.len() + k }` then `xs.push(f(i))` was thought to have no line. It has one, which names `f`
