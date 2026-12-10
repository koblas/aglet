# LLVM task-runtime spike (#696)

A standalone prototype that answers DOC-SPEC 15 "Questions for the spike". It is its own Cargo
workspace, so the aglet gate (`verify.sh`) never builds it. The write-up is
[`docs/design/696-llvm-task-runtime-spike.md`](../../docs/design/696-llvm-task-runtime-spike.md).

Reproduce every number in `results.md` with one command from the repository root:

```bash
devenv shell -- cargo run --release --manifest-path spike/llvm-runtime/Cargo.toml
```

`devenv shell` supplies clang 21 (pinned in `devenv.nix`), which `build.rs` uses to compile the
`.ll` workloads. Only aarch64 is supported (the context switch is hand-written arm64); it was run
on macOS. Knobs: `AGL_RUNS` (repeats, median reported; default 5), `AGL_WORKERS` (N; default the
performance cores), `AGL_STACK_KIB` (stack reserve; 256), `AGL_SLICE_US` (time slice; 1000),
`AGL_SPIN_US` (idle spin before sleeping; 50).

| Path | What it is |
| --- | --- |
| `src/rt/arch.rs` | Context switch, initial frame, the stack switch around a C call |
| `src/rt/stack.rs` | mmap'd stacks: reserved, committed lazily, guard page |
| `src/rt/sched.rs` | M:N scheduler: per-worker queues, `runnext`, stealing, the preemption monitor |
| `src/rt/chan.rs` | Channels with direct hand-off; receive-only `select` locking in address order |
| `src/rt/timer.rs` | Timer thread; a timer is a one-slot channel |
| `src/rt/trap.rs` | Traps (panic + landing pads), counted values, resources, the overflow handler |
| `src/rt/mod.rs` | The C ABI the IR calls (`rt_*`) |
| `workloads/*.ll` | Hand-written IR the compiler would plausibly emit; `.ll.tmpl` files are built twice, with and without the back-edge check |
| `src/main.rs` | The measurements |
