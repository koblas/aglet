# 1004: Constant-time string positions

**Implements:** DOC-SPEC 4 (`String`), 10 (Copies, "Sharing between tasks", `@noalloc`), 13 (String), 15 (lowering of `String`, memory safety). **Pitfalls:** IMP-27, IMP-28. **Decisions:** SR-4, NA-14. **Status:** reviewed

## Scope

In built programs, `slice` on a `String` costs the same anywhere in the text, and so does `len`, but for text that is not all ASCII and has no index yet (point 2). Positions stay character positions (owner's choice, 26 Dec 2026). Results do not change. Not here: the interpreter's walk, a character type (#1005), an inline fast path in emitted code.

**Measured** (M-series Mac, load average 35 to 45, so read ratios). A throwaway prototype of this design ran the issue's loop, and the same loop with `s.slice(from: i, to: n).starts_with("{")`:

| Characters | Text | Today | Prototype, whole process |
| --- | --- | --- | --- |
| 80,000 | ASCII | 4.2 s; `starts_with` 5.7 s | 10 ms; 11 ms |
| 80,000 | mixed | 9.3 s | 19 ms |
| 10,000,000 | ASCII / mixed | not run | 0.59 s / 1.7 s |

## Design

**1. One word on long buffers.** A buffer with room for more than 256 bytes gets a `text` word before its count: `{ text, count, bytes… }`. Smaller ones keep `{ count, bytes… }`. `Str` still points at the bytes, with the count just before them. The word's low three bits are its state:

| State | Rest of the word | Next |
| --- | --- | --- |
| 0 unread | the buffer's length in bytes, which nothing stores today | 1 or 2 |
| 1 ASCII | the length | final |
| 2 mixed: some byte is not ASCII | the length | 3 |
| 3 table | the table's address | final |
| 7 table of a literal | the table's distance from this word | final |

- *Finding the block.* Blocks are 16-aligned, so a long buffer's count sits at 8 mod 16 and every other object's at 0. `ledger::block` rounds down to 16 before it takes off the head, in both builds, so `named`, `leave`, `to_program` and `size` all find the block; `size` takes off the object's real distance from it. `agl_rt_str_release` alone frees a long buffer, through `free_text`, and its table with it when the state is 3. No other free tests for either; `free_obj` stops a debug build that gives it a long buffer.
- *Freed blocks.* The pool keeps `next` in a freed block's second word, which is a long buffer's count: a late retain would take it for a live count and corrupt the list. `next` is stored with both top bits set, as the poison has, and `take` clears them.
- *For #997.* A string buffer freed from another worker must go through `free_text`, or its table leaks and the wrong address goes back to the pool. The list of blocks freed by other workers must store its `next` with both top bits set too.
- *Rejected: the word on every buffer.* Peak memory rose 21% on `word-count` and 6% on `jsonl`, against 5% and 1% for long buffers only.

**2. Who marks, who builds.** All of this is for views of more than 256 bytes.

| Call | Unread | Mixed | ASCII or table |
| --- | --- | --- | --- |
| `len` | marks the buffer, then answers | counts its own view | constant time |
| `slice` | marks the buffer; mixed text is walked | builds the table | same time anywhere |
| `find` | counts up to the match | counts up to the match | uses it |

- `len` is `@noalloc` (NA-14), so it never builds. It takes constant time on ASCII text, and on mixed text once a table exists. The first `slice` after a `len` makes one, or else the second `slice`. A loop that asks `len` of mixed text and never slices stays quadratic, at 32 µs a megabyte a call.
- *The whole buffer is judged, not the view.* An ASCII piece (`split`, `lines`, `trim`, `Bytes.to_string`) of a buffer that holds other characters counts as mixed: each `len` counts it again until a `slice` builds the table.
- `find` neither marks nor builds, since either would read past its match. The count adds little to a search that has just read the same bytes.
- *Marking* checks 1 MiB in 13 µs, stops at the first byte that is not ASCII and allocates nothing. Strings never asked pay one store.
- *Rejected: an ASCII flag set at creation.* It charges every string made, and needs a rule in each of about 20 makers. `jsonl` makes up to 37.7M; at 1.3 to 3 ns each that is 3 to 6% of its 1.8 s at the most.
- *Appending.* No string is appended to in place: `concat`, f-strings, `join`, `replace` and JSON fill a new buffer, which starts unread. `read_into` replaces the buffer. `Gathered` (`stream.rs`) does append, but before anything can see the buffer. It allocates more than it fills, so `done()` stores the real length, only when the capacity is over 256, since otherwise there is no word. Rule for a later in-place writer: with one owner, free any table and set the word to unread.

**3. How a view answers.** `Str` keeps its three words.

| View | `len` | byte of character `n` |
| --- | --- | --- |
| up to 256 bytes | count its bytes, at most 9 ns | walk 8 bytes at a time, at most 25 ns |
| ASCII buffer | its byte length | `n`, clamped |
| table | characters before its end less those before its start: two lookups, 15 to 40 ns each | 14 to 22 ns in order, 40 to 130 ns at random |

A view of a view has the same buffer and its own `off`, so it needs nothing more. The 256-byte rule means a short view never reads the word, which it could not find in a short buffer. When `to - from` is at most 64, `slice` walks on from the start it found.
- *Rejected: the count in `Str`.* Every string value grows from 24 to 32 bytes, in every list and record, and each `split` piece must be counted.

**4. The table.** A counted object of its own: `{ count, characters, blocks, before[blocks], block_of[…] }`, all 8-byte words. `before[k]` is the characters before byte `256k`; at byte `256 × blocks`, where there is no such entry, the answer is `characters`. `block_of[j]` is the block that holds character `256j`.
- *A lookup* adds the characters before the view to the one asked for, without overflow, and compares that with the characters before the view's end. At or past it, the answer is the view's end and no array is read. Otherwise it starts at `block_of[n / 256]`, or at the view's own first block if later, steps over at most 4 blocks and walks inside one.
- *Bytes outside the view* need not be UTF-8 (`Bytes.to_string`). Counting bytes that start a character still adds up; starting no earlier than the view bounds the steps.
- *Size:* at most 6.25% of the text plus 40 bytes (4 to 5.4% on four samples). A 257-byte text takes at most 56 bytes.
- *Built* in one pass: 37 µs a megabyte, against 32 µs for one count.
- *Freed* in `free_text` with its buffer, so only when `agl_rt_str_release` drops the last owner. `new_table` makes it the program's in the debug ledger, so it may outlive the task that built it. It is no copy, so `copies` is unchanged. Built programs have no heap limit (BK-24).
- *What counts see.* `live` includes it, so `live 0` catches a leak. `allocs` does not: a new `AGL_RT_STATS` line, `tables`, counts the ones published. DOC-SPEC 12 calls `allocs` and `bytes` budgets exact. With tables in them, a bench's first pass over a text would cost more than its later ones, and a table lost to another thread would make the figure depend on timing. So `agl bench`, when built, leaves tables out, as DOC-SPEC 9 leaves out traces.
- *Rejected:* `before` alone with a binary search. Half the size, but 47 against 14 ns in order at 64 MB, and slower as text grows. 4-byte entries: half the size, but a second format past 4 GiB.

**5. Two threads at once (#997).** Readers do one acquiring load, with no lock. A builder fills its table privately, then publishes it with a `compare_exchange` from the exact word it read: `Release` on success, `Acquire` on failure, since the loser goes on to read the winner's table. It frees its own. States 1 and 2 are set the same way: a plain late store of "mixed" would overwrite a table and leak it. Whoever loses a swap acts on the state it finds. The last owner's acquiring read of the count (GT-7) orders the free after every use. The load and the swap go through `races::atomic`, or the thread sanitizer sees no order between them.

**6. Literals.** The compiler knows the bytes, so a `String` or `Bytes` literal of more than 256 bytes is emitted in a final state, 1 or 7, and nothing at run time writes to it. `text_at` must use the literal's length to find its bytes. State 7 holds a distance, not an address: `table - literal` assembles for Mach-O and ELF on arm64 and x86-64, stays in read-only data and leaves no relocation for load time. It ran on arm64 macOS; Linux was only assembled. Heap tables keep an address, which a leak checker can follow. *Rejected:* an address in literals, which on Linux moves them to `.data.rel.ro`, relocated in every process; and literals in writable data.

**7. No repeated UTF-8 check.** `text()` checks the whole view on every `find`, `contains`, `starts_with`, `ends_with`, `trim`, `split`, `lines`, `replace` and `scalars`. That alone keeps `s.slice(from: i, to: n).starts_with(x)` quadratic. A `String` is always UTF-8, so it becomes `from_utf8_unchecked`, with the check kept in debug builds. `scalars()` is still one pass. Split, matching and the codecs use bytes, not positions; refinements on `len` and JSON's length checks call `agl_rt_str_len` and gain on ASCII text.

## Errors and recovery

No diagnostic, trap or signature changes.

## The 3% bar

15 rounds in turn, unchanged against prototype; `word-count` timed again at 3M words, 40 rounds:

| Program | CPU, lowest round | Instructions | Peak memory |
| --- | --- | --- | --- |
| `strings` | 0.48 → 0.47 s | −1.4% | −1% |
| `jsonl` | 1.70 → 1.69 s | −1.0% | +1% |
| `exprs` | 0.51 → 0.50 s | +0.2% | same |
| `word-count` | 0.655 → 0.655 s | +0.2% | +5% (0.6 MiB) |

The prototype had no debug ledger, compare-and-swap, literal tables or marked `next`, and its `len` could build a table. So the PR repeats it: `bench/run.py --agl OLD --agl-b NEW --only strings,jsonl,exprs,word-count --runs 15`, comparing the lowest `cpu_s` in `rounds`, plus `/usr/bin/time -l` instructions. Over 3% on either blocks the PR. `compare.py` fails only at 15%, so its pass is not enough.

## Spec gaps

| Row for `docs/decisions.md` (next free `BK-`) | Reading |
| --- | --- |
| May `len` build the index, being `@noalloc` (NA-14, #839) | No, never: the owner's choice, 26 December 2026. `len` is constant on ASCII text, and on other text once a `slice` has built the table |
| Do `allocs` and `bytes` budgets count the table (DOC-SPEC 12) | No (point 4) |
| Where the mark and the table live, when they are made, how large they get | Points 1, 2 and 4 |
| Does the table break "`compact()` … storage is exactly its own size" (DOC-SPEC 10) | No. The buffer is exact; the table is an index made later, and only by a `slice` |

**The cost sentences in DOC-SPEC 13**, as the owner settled them on 26 December 2026: "In a built program, `slice` takes the same time wherever in the text its bounds fall. `len` takes constant time on ASCII text, and on other text once slicing has indexed it. The first calls may each read once the whole text that a view is taken from. `find` reads the text only as far as its match." Text here is what the buffer holds, as point 2 says.

No invariant is weakened. The table is a function of immutable bytes, and no program can observe it (INV-5, INV-6, INV-10).

## Conformance plan

`run/` cases are compared under `agl run`, the always-copy mode and `agl build`. All accept: there is no new rule to reject. Texts are made at run time (`string.concat`, `list.repeat`), since a literal starts in its final state, and pass 256 bytes; each case slices at least three times to reach the table. Results do not change, so these are green before the change; the unit tests, the counts and the benchmark are what is red.

| Case | Pins |
| --- | --- |
| `run/string-positions-multibyte` | `len`, `slice`, `find` at the start, middle and end of 1- to 4-byte text; texts of 255 to 258 bytes; a text that ends on a 256-byte block; `slice` widths 64 and 65 |
| `run/string-positions-views` | Views of views; an ASCII view of mixed text; views of 255 to 258 bytes that start mid-block; pieces of `split`, `lines`, `trim` |
| `run/string-positions-clamped` | Negative, reversed, largest and smallest `Int` bounds on a view with an offset, its buffer tabled; `v = s.slice(from: 100, to: 390)`, then `v.slice(from: 288, to: 300)` |
| `run/string-append-after-table` | `s = f"{s}é"` and `concat` after `s` has a table; old and new both right |
| `run/string-positions-shared` | Tasks ask one string; a view outlives the task that built the table. Until #997's PR 5 tasks take turns, so the two-thread unit test is what pins the race |
| `run/string-positions-literal` | Long literals, ASCII and not |
| `run/bytes-to-string-inside-other-bytes` | A valid slice through `to_string` of `Bytes` that are not UTF-8: made at run time, and a constant of over 256 bytes |
| `agl-run/build-string-table-counts` | `build-stats`: `tables` is one for a string sliced often and one for a string sliced once after a `len`; none for one only sliced once, for ASCII or short text; `live 0` |
| `agl-run/build-len-allocates-nothing` | A `@noalloc` function asks `len` many times of long mixed text: `tables 0`, `allocs` only what made the text |
| `agl-run/build-long-string-crosses-task` | A 300-byte string sent to a task, under the debug ledger, which unit tests leave out |

**Unit tests** (`agl-rt`): lookups equal a plain walk at every position of random text, valid and not; a test-only count of bytes read stays under one fixed bound at the start and end of 1 MB; `find` reads nothing past its match; two threads build at once and one table is left; long, short and tabled buffers freed; a late retain of a freed long buffer is a count error; `done()` keeps the real length, at capacities either side of 256. `sanitize.sh address` and `thread` over the new cases.

**Benchmark:** `bench/suite/scan`, with its Go twin: both loops above over a 4,000-character ASCII and mixed text, 2,000 passes. A walk coming back makes it several times slower, past `compare.py`'s 15%, and still lets it finish. It is reported and does not count towards BK-125's fourteen.

## Build order

One PR, `perf(rt): make string len and slice cost the same anywhere`, since the layout should change once. In order: (a) cases, unit tests, benchmark; (b) unchecked `text()` and the 8-byte walk; (c) the `text` word, `ledger::block`, the pool's `next`, marks, literals; (d) the table; (e) the 3% check, sanitizers, decision rows. If review finds it too large, (b) can go first alone.

**Files:** new `crates/agl-rt/src/positions.rs` (word, table, lookups); `text.rs`; `count.rs` (`text_buf`, `free_obj`, `size`, `ledger::block`, `tables`); `pool.rs` (`next`); `lib.rs` (stats line); `stream.rs` (`done`); `crates/agl-llvm/src/emit.rs` (literals, `text_at`); `bench/suite/scan/`, `bench/suite/README.md`; `docs/decisions.md`.

## Open risks

- `count.rs` and `pool.rs` change here and in #997. Whichever lands second merges by hand and reruns both sets of thread tests.
- The table layout is written in two crates, the runtime and the emitter. `string-positions-literal` pins that they agree.
- Only `agl_rt_str_release` tests whether a buffer is long. A free of a string by any other way leaks its table in a release build, and only a debug build stops it.
- Every pooled block's `next` is masked, freed by this worker or, with #997, by another.
- A short mixed text sliced often holds a table of up to a fifth of its size.

## Review

- spec-reviewer (design, round 1): fix-then-ship. The design holds; `@noalloc` on `len`, `find`'s reach, budgets and cases revised
- general design review of layout and threads (round 1): fix-then-ship. The design holds; freed blocks, `ledger::block`, swap orderings, table bounds and literal form revised
- spec-reviewer (review, c477a0d5): fix-then-ship. Fixed: `len`'s cost for an ASCII piece of a mixed buffer recorded (BK-136), when the index is made reworded and pinned by `agl-run/0288`, the owner's choice for `len` recorded, views of exactly 255 to 258 bytes in `run/0117`
- rust-reviewer (review, c477a0d5): fix-then-ship. Fixed: a unit test for `free_obj`'s stop on a long buffer, and this note's account of who frees a buffer and its table
