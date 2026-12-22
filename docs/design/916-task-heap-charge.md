# 916: tasks charged against the heap limit, no count

**Implements:** ruling on #916 (2026-12-21), amending decision TK-13; DOC-SPEC 11 "Groups",
DOC-SPEC 15 "Task group" row (a spawn that cannot start raises `OutOfMemory` in the spawning
task). **Pitfalls:** none specific. **Status:** draft

## Scope

Replace TK-13's cap of 1,024 live spawned tasks with a fixed per-task charge against the heap
limit, in `agl run`/`agl test` (`agl-interp`) and in built programs (`agl-rt`). Not in scope:
what `net.serve` does when a spawn traps (#914; its "raise the limit" row is settled by this
ruling), per-decision kevent polls (#911), interpreter tasks as OS threads.

## Design

**The charge.** `TASK_CHARGE = 20 KiB` (20,480 bytes) per live spawned task: a 4 KiB allowance
for the task's record plus a 16 KiB stack floor. The test's or `main`'s own task is not charged.
The number is the runtime's, not what the host allocates, so the task count at which a spawn
traps depends only on the heap limit and the program. At the default 512 MiB that is 26,213 (the headroom rule below)
live tasks with nothing else on the heap. The figure is picked so a built program at the default
stays under Linux's default `vm.max_map_count` of 65,530: each task's stack is two mappings (guard
and stack), 52,428 in all.

**Interpreter (`agl-interp`).** `MAX_TASKS` goes. The fixed part is derived, never accumulated:
`live_spawned × TASK_CHARGE`, from `sched.live` (the test's task excluded), so a task killed
before it runs, or whose thread the host refused, cannot leak a charge. It is added in
`Budget::check` with `stacks`. `start_task` checks before it pushes any record.

**The admission rule, both runtimes.** With `k` live spawned tasks counting the new one, a spawn
traps when `used + k × TASK_CHARGE + TASK_CHARGE > limit`: it starts only if room for one more
task's charge remains after it. `used` is the interpreter's live heap plus stack past the floor;
in a built program it is 0. The trap is `OutOfMemory`, "the heap passed its limit of N" (the
interpreter's existing `out_of_memory` text, `show_bytes`), at the spawn's `loc`. The spare
charge is headroom: after a spawn that starts, at least 20 KiB is free, so the per-step heap check
(`Budget::step`) does not trip between spawns of a loop whose body allocates less than that; the
next spawn traps first. Cases keep their spawn loops that small.

**Stack past the floor.** Stack depth past the 16 KiB floor stays charged per call as TK-13 says:
a task's `stack_peak` starts at the floor, `check_calls` adds `depth − stack_peak`, and the task's
end subtracts `stack_peak − floor` (not `stack_peak`, sched.rs:901), so nothing is freed twice. A host that refuses a thread still traps `OutOfMemory`
(TK-13). Interpreter tasks are OS threads, so at the default limit a host's thread cap
(macOS: 8,192 per process) can refuse one before the heap charge traps: under `agl run` at the
default limit, about 8,000 live tasks trap "could not start a task" on macOS and run on Linux.
TK-13's count of 1,024 kept that out of reach; it is now the interpreter's practical limit, and TK-13a records
it. Built programs have no such cap (green threads). The cases that trap set a small `heap_mib`,
so the charge trips first, and accepting cases stay under 5,000 threads.

**Built programs (`agl-rt`).** BK-24 gave built programs no heap limit. That stays for values:
only tasks are charged. The emitter writes `@agl_heap_bytes` (the package's `heap_mib`, default
512 MiB) beside `@agl_calls_limit` and `@agl_stack_bytes`. `admit(live, len)` traps when
the admission rule above fails, with the same text as the interpreter's, before it maps a
stack; a failed `mmap` stays "could not start a task" (BK-34, D-75). Values allocated by
a built program are still not counted, so a built program and `agl run` can trap at different
counts. No case prints a count, and no `agl-run` trap case recurses once per spawn (a trace
would print the count): 1067 and 1084 become loops. A case whose output depends on how many
bodies started before the trap (1081: each `index(n)` draw is over the bodies started) cannot
match in both modes: it logs one identical line per body instead, and the order check is #917.

## Errors and recovery

No new diagnostic. One runtime trap: `OutOfMemory`, "the heap passed its limit of N", at the
spawn (`g.spawn`, `task.each`'s bodies, `g.lines`/`g.chunks` readers). The message
"more than 1024 tasks at once" goes from both runtimes. Recovery is unchanged: the spawning task
raises; a resource the literal took is abandoned there (BK-46); `each` cancels and waits (BK-42).

## Spec gaps

1. **The charge's size** (spec silent; TK-13 decision). 20 KiB, above. New row TK-13a.
2. **A heap limit for tasks in built programs** (amends BK-24, BK-32, BK-34 for tasks only).
   The ruling needs a limit to charge against and the same trap on every host; built programs
   get `heap_mib` for task charges, nothing else. This reverses the wording of #722 for tasks
   only; the new row cites #722 and #916, and the PR body says so. `docs/toolchain/build.md`
   "Memory" and its "Not built yet: a heap limit for compiled programs" line both change.
3. **The headroom of one charge** at admission (above): the ruling fixes a charge, not where the
   trap lands; one spare charge keeps it at the spawn. Row TK-13a.
4. **The interpreter's thread cap** at the default limit (above). Ruled 2026-12-22: accepted as an interpreter-only host departure from INV-10, recorded in TK-13a; the fix is #920.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0184-five-thousand-tasks` | accepts | 3,000 live spawned tasks plus 2,000 `g.lines` readers in one group, default limit, both modes |
| `test/1069-tasks-past-the-heap` (`heap_mib = 4`) | rejects | `spawn` past the heap traps at the spawn; a `lines` reader and a `chunks` reader likewise |
| `test/0091-task-charges-released` (`heap_mib = 4`) | accepts | 100 waves of 20 tasks joined, waves cancelled before they start, and waves of `lines` readers: 4,000 tasks over a limit that holds about 200; margin measured in debug and release, and under the built test mode |
| `agl-run/0185-task-charge-waves` (`heap_mib = 4`) | accepts | waves of joined, cancelled and `lines` tasks give their charge back, both modes |
| `agl-run/0186-task-charge-after-a-trapped-burst` (`heap_mib = 4`) | accepts | bursts that trap at the spawn, then tasks start again |
| `agl-run/1099-build-group-chunks-past-the-heap` (`heap_mib = 4`) | rejects | `g.chunks` past the heap, both modes |
| `run/0051-task-charge-given-back-while-blocked` (`heap_mib = 4`) | accepts | a task blocked while others end sees their charge given back on resume |
| `test/1019-task-failures` | — | `more_than_1024_tasks` removed; `deep_tasks_count_with_the_heap` re-blessed |
| `test/1020-select-failures` | — | `more_than_1024_readers` removed |
| `agl-run/1067-build-task-limit` (`heap_mib = 4`) | rejects | a loop (not recursion) of spawns traps at the spawn, both modes |
| `agl-run/1084-build-spawn-resource-out-of-memory` (`heap_mib = 4`) | rejects | a loop; each spawn takes a fresh resource; the one that cannot start abandons it |
| `agl-run/1079`, `1095` (`heap_mib = 4`) | rejects | `each` cannot start; `g.lines` past the heap |
| `agl-run/1081-build-each-cannot-start-order` (`heap_mib = 4`) | rejects | both modes: one identical line per early body, so the output does not depend on the count; the order of distinct lines is #917 |

## Seen, not filed

- `docs/toolchain/build.md` "Not built yet" still lists tasks, which are built.

## Review

- spec-reviewer (design, 9941eb3e): fix-then-ship — 6 MAJOR fixed in e90e9526
- spec-reviewer (review, b394053c): fix-then-ship — 1 BLOCKER (INV-10, interpreter thread cap) ruled by the user 2026-12-22 as a documented departure (TK-13a, #920); 1 MAJOR fixed in 581f0a17/7e8799a8; 3 MINOR fixed in 581f0a17 or by rows TK-13a/BK-24a
- rust-reviewer (review, b394053c): fix-then-ship — 1 MAJOR fixed in 581f0a17; 1 MINOR fixed in 581f0a17, 1 MINOR deferred (#918)
