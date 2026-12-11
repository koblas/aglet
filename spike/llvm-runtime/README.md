# LLVM task-runtime and lowering spikes (#696, #699)

A standalone prototype that answers DOC-SPEC 15 "Questions for the spike" (#696) and proves the
remaining LLVM lowerings, the counting cost and the Linux port (#699). It is its own Cargo
workspace, so the aglet gate (`verify.sh`) never builds it. The write-ups are
[`docs/design/696-llvm-task-runtime-spike.md`](../../docs/design/696-llvm-task-runtime-spike.md)
and [`docs/design/699-llvm-lowering-spike.md`](../../docs/design/699-llvm-lowering-spike.md).

Reproduce every number with one command per platform, from the repository root.

macOS (arm64); its output is `results.md`:

```bash
devenv shell -- cargo run --release --manifest-path spike/llvm-runtime/Cargo.toml
```

Linux arm64 and Linux x86-64, in a container (Docker; on macOS, OrbStack); their outputs are
`results-linux-arm64.md` and `results-linux-amd64.md`:

```bash
spike/llvm-runtime/run-linux.sh arm64
```

```bash
spike/llvm-runtime/run-linux.sh amd64
```

`run-linux.sh <arch> musl [section]` builds the same program as one static file against musl and
runs it (`results-linux-arm64-musl.md` is `run-linux.sh arm64 musl`). Rust's musl target supplies no `__gcc_personality_v0`, so that build points the IR's
landing pads at Rust's own personality (`AGL_PERSONALITY=rust`, applied by `build.rs`).

`devenv shell` supplies clang 21 (pinned in `devenv.nix`), which `build.rs` uses to compile the
`.ll` and `.c` workloads; the `Dockerfile` installs the same clang and Rust for Linux. The context
switch is hand-written for arm64 (macOS and Linux) and x86-64 (Linux). On an Apple-silicon Mac the
amd64 container runs under Rosetta 2, so its timings are emulated; the script says so in the
table's header. An argument picks one section: `runtime` (#696's table), `lower` (#699's
lowering proofs and counting cost), `risks` (#699's open risks). Knobs: `AGL_RUNS` (repeats, median reported; default 5), `AGL_WORKERS` (N; default the
performance cores), `AGL_STACK_KIB` (stack reserve; 256), `AGL_SLICE_US` (time slice; 1000),
`AGL_SPIN_US` (idle spin before sleeping; 50).

| Path | What it is |
| --- | --- |
| `src/rt/arch.rs` | Context switch, initial frame, the stack switch around a C call (arm64 and x86-64) |
| `src/rt/stack.rs` | mmap'd stacks: reserved, committed lazily, guard page |
| `src/rt/sched.rs` | M:N scheduler: per-worker queues, `runnext`, stealing, the preemption monitor |
| `src/rt/chan.rs` | Channels with direct hand-off; receive-only `select` locking in address order |
| `src/rt/timer.rs` | Timer thread; a timer is a one-slot channel |
| `src/rt/trap.rs` | Traps (panic + landing pads), counted values, resources, the overflow handler (reports, then ends the process: GT-6) |
| `src/rt/heap.rs` | Counted buffers for the lowering proofs: allocation, and counters of copies and marks |
| `src/rt/mod.rs` | The C ABI the IR calls (`rt_*`) |
| `workloads/*.ll` | Hand-written IR the compiler would plausibly emit; `.ll.tmpl` files are built twice, with and without the back-edge check |
| `src/main.rs` | The measurements (#696's table) and the section switch |
| `src/lower.rs` | #699: copy on write, values crossing tasks, `defer`, return traces, the counting cost |
| `src/risks.rs` | #699: stack probes, the entry check, no switch while unwinding, `vm.max_map_count` |
| `workloads/counts.ll` | Counted buffers: the SHARED bit, retain and release, `List` copy on write, marking on crossing |
| `workloads/defer.ll`, `trace.ll`, `risks.ll` | `defer` with `?` and a trap; inline return traces through `sret`; probes and a bad landing pad |
| `workloads/rcbench.c` | The counting-cost workload, compiled to IR once per variant |
| `Dockerfile`, `run-linux.sh` | The Linux toolchain and the one command per Linux platform |
