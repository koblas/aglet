# 998: What checks and counts cost

**Implements:** ranked fixes 1 and 4 of #998 ("Built", below); the rest is its measuring half. **Status:** measured at 318e1a98, before any fix

Checks are not why AGL is slower than Go. In the fourteen programs bounds checks cost at most 4% of the time and overflow checks at most 2%, `par-map` on arm64 apart. Counts cost 33% in `word-count` and up to 17% elsewhere. The rest of the gap is how the library does its work.

## Method

Each program was built from its emitted LLVM IR and a runtime library, both changed in a scratch copy, through a wrapper named in `AGL_CLANG`. An unchanged control ran the same number of instructions. Runs alternated, 3 to 7 each, with `AGL_WORKERS=1`, and every printed result matched the unchanged build's. The variants:

- **Bounds:** every `List` index test in emitted code taken as true. Tests inside the runtime stay.
- **Overflow:** the overflow branch never taken, so the test goes.
- **Counts:** every retain, release and uniqueness test done twice, the second on a spare object. The increase is their cost without the free and with a warm cache, so a low estimate.
- **Frames:** no call site pushed for `Trap.trace` (BK-6).

Machine: Apple M1 Max. **Nothing was timed on x86-64**, GitHub's machine. An overflow test is one jump there; on arm64 a multiply needs a second multiply and a compare, so `par-map`'s 28% will be far smaller.

## Share of run time

Percent of the unchanged build's cycles, with instructions in brackets. Cycles vary by ±3% (±5% in `word-count` and `dijkstra`), instructions by ±0.2%: a cycle figure of 3 or less with no instructions behind it is noise. AGL/Go is wall time.

| Program | Bounds | Overflow | Counts | Frames | AGL/Go here | GitHub |
| --- | --- | --- | --- | --- | --- | --- |
| word-count | 4 (2) | 3 (0) | **33 (39)** | 3 (0) | 1.94 | 2.16 |
| dijkstra | 0 (9) | 0 (0) | 8 (8) | 1 (13) | 1.63 | 2.08 |
| sort | 2 (0) | 0 (0) | 0 (1) | 0 (0) | 2.05 | 1.96 |
| file-io | 0 (0) | 0 (0) | 8 (10) | 0 (0) | 1.17 | 1.58 |
| lru | 4 (12) | 0 (0) | 11 (15) | 8 (30) | 1.49 | 1.54 |
| strings | 0 (0) | 1 (1) | 7 (11) | 0 (0) | 1.60 | 1.46 |
| jsonl | 0 (0) | 0 (0) | 13 (10) | 0 (1) | 0.86 | 0.68 |
| exprs | 0 (0) | 2 (2) | 6 (18) | 5 (20) | 1.06 | 1.01 |
| inventory | not measured | 0 (1) | 17 (27) | 4 (12) | 0.77 | 0.79 |
| tasks | 0 (0) | 2 (0) | 3 (1) | 0 (1) | 0.95 | 0.95 |
| select-fan-in | 0 (2) | 1 (1) | 0 (1) | 2 (2) | 0.44 | 0.50 |
| pipeline | 0 (0) | 1 (4) | 0 (1) | not measured | 5.8 | 3.36 |
| par-map | 0 (0) | 28 (0) | 0 (0) | not measured | 10.2 | 3.12 |
| net-pong | (0) | (0) | (0) | (0) | 0.67 | 0.91 |
| scan | 0 (0) | 0 (0) | 10 (15) | 0 (1) | 22 | 40 |
| nbody | **45 (44)** | 0 (0) | 16 (13) | **50 (49)** | 6.0 | 5.9 |
| sieve | 8 (20) | 2 (1) | **32 (32)** | 0 (0) | 2.6 | 3.4 |
| fib | 1 (0) | 0 (2) | 0 (0) | 21 (54) | 1.43 | 1.1 |

`inventory` asks for an index past the end on purpose, so its test cannot be forced. `net-pong` is 50 clients of `redis-benchmark`, compared by requests a second; its cycles vary by 8%, so only instructions count. Go ran `pipeline` and `par-map` on every core. No loop gained a vector form in any variant.

## Where the rest goes

- **word-count.** `f"{word}{syl}"` starts from an empty text and joins one part at a time: two allocations and two copies a syllable. Go's `word + s` makes one, and none while `word` is empty. Each retain and release around them is a call into the runtime (26% in `str_release`, the free included).
- **dijkstra, time.** The heap takes 59%. `collections.Heap` is an AVL tree of 64-byte nodes; Go's is an array of 16-byte items. Go with 64-bit fields is only 7% slower than with 32.
- **dijkstra, memory.** By arithmetic, in MiB: three pushed lists at doubled capacity, 96; two `list.repeat` lists, 61; the list of pairs that `for (e, source) in sources.enumerate()` builds, 61; `first` and `free`, 12. That is 230, against 229 seen and Go's 93.
- **sort.** 88% is the merge, which calls `cmp` through a pointer and copies each element with `memcpy`. Go's sort is compiled for `int`.
- **file-io.** Every blocking read or write of a file starts a new thread: 9,220 in one run. That may cost more on Linux and explain GitHub's 1.58; not measured.
- **lru.** 36% is map lookup. It runs 2.2 times Go's instructions at 4.2 a cycle, so cache misses are not the cause. The rest was not found.
- **strings.** `upper` makes one copy call a character, twice over the text; `split` searches twice with a general searcher for one byte.

## Ranked fixes

Trial figures are wall time here. "On GitHub" applies that ratio to GitHub's figure: a **projection**. The mean over the fourteen is 1.36 now.

| | Fix | Where | Trial | On GitHub | Mean |
| --- | --- | --- | --- | --- | --- |
| 1 | Join an f-string once: measure, allocate, copy | `Expr::Format` in `agl-llvm/src/emit.rs`; a new runtime call | word-count -31%, jsonl -12%, file-io -9% | word-count 1.5 | -4% |
| 2 | Sort built-in integers without `cmp` | `sort_buf` in `emit/list.rs`, `agl_rt_list_sort` | sort -86% | sort 0.3 | -13% |
| 3 | ASCII and one-byte paths in `upper`, `lower`, `split`, `scalars` | `agl-rt/src/lib.rs`, `text.rs` | strings -46% | strings 0.8 | -4% |
| 4 | Reuse helper threads for file calls | `Job::start` in `agl-rt/src/poll.rs` | file-io -18% | file-io 1.3 | -1% |
| 5 | `Heap` as an array, each entry with its push number | `agl-rt/src/tree.rs` | dijkstra -24% | dijkstra 1.6 | -2% |
| 6 | Emit the common case of retain, release and the uniqueness test inline | `agl-llvm` | word-count -19%, lru -7%, sieve -21% | lru 1.4 | -3% |

All six project to a mean of about 1.03, or 1.14 if `sort` and `strings` only draw level with Go. Fixes 1 and 5 bring the two programs over 2.0 under it. The trials were checked by program output only, not by the conformance suite.

Risks:

- **1:** exact `allocs` budgets go down. One `String` alone is still copied (CH-9).
- **2:** equal integers cannot be told apart, so DI-4's stable order holds. `Float`, records and `sort_by` keep the merge. The gain depends on the data, random here.
- **4:** a helper stuck in a call that was given up (AR-31) must not count as free.
- **5 needs a decision.** Push order holds (LNK-12), but the entries `cmp` sees change (BK-116), `Heap.seq` (LNK-39) can no longer walk in order without copying, and a write to a shared heap copies all of it. The trial had one unshared heap with no counted items: an upper limit.
- **6:** a static, shared or last count still goes to the runtime, and so must every release in a drop function and in a thread-sanitizer build. Growth in code was not measured.

Smaller, tried:

- `for (i, x) in xs.enumerate()` without the list of pairs: no time, but 61 MiB less in `dijkstra`. With fix 5 it still holds 256 MiB here against Go's 97.
- No frame for a call that cannot trap: `nbody` -48%, `lru` -5%. Whether it counts towards the depth limit needs a decision.
- One unsigned compare for a bounds test, not two signed: `nbody` -29%, `lru` -3%.
- A faster hash tail and direct compare for text keys: word-count -5%. The interpreter shares the hash, so it must not change.

## Built

**Fix 1, an f-string joined once** (BK-154). `Fn::format` in `emit.rs` evaluates the parts in order, each into its place in one array, and `agl_rt_str_parts` measures them, allocates once and copies once. A part read from a variable, field or constant is borrowed: the trial did so only when nothing but literals and variables came after it, but `call-arguments-overlapping` already keeps any other part from changing it. A text made for a part is held in its place in the array, so a trap or a `?` in a later part releases it.

Medians of 7 alternating runs, one worker, the machine above:

| Program | Before, s | After, s | Wall time | Instructions |
| --- | --- | --- | --- | --- |
| word-count | 0.777 | 0.566 | -27% | -30% |
| jsonl | 1.507 | 1.288 | -15% | -13% |
| file-io | 0.535 | 0.496 | -7% | -10% |
| strings | 0.603 | 0.604 | 0% | 0% |
| exprs | 0.538 | 0.536 | 0% | 0% |

Peak memory did not change. A literal of `k` parts makes `k - 1` allocations fewer, which lowered four `allocs` budgets.

**Fix 4, helper threads kept for the next file call** (BK-160, #1058). With the default number of workers `file-io` at 8,000,000 lines makes 1 thread, from 20,483, and takes 0.87 s, from 1.06 (-18%), on the machine above, and 0.73 s, from 1.22 (-40%), in a Linux VM on it.

Not built:

- **Copies of up to 16 bytes without a call**, as in the trial: `jsonl` -3%, `word-count` within noise, for 25 lines of unsafe code.
- **`s = f"{s}{x}"` appended in place** when `s` has one owner. `word-count` with each word joined by one literal, which is more than appending could save, takes 18% fewer cycles. A text buffer does not store its capacity, so this needs a new layout or a query of the block's size.
