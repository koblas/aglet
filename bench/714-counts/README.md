# 714-counts

The cost of counting under `agl build` (design note 714, the 699 workload). Not a conformance case.

`src/main.agl` builds a `Map<Int, Int>` of 16384 keys through a `mut` parameter, looks every key up
through a read parameter, sums the values, and releases the map, 40 times over.

Run it from the repository root:

```
cargo build -p agl
bench/714-counts/run.sh "$PWD/target/debug/agl"
```

`run.sh` builds the program twice: once as `agl build` does, with the ownership pass, and once with
`AGL_BUILD_NAIVE_COUNTS=1`, which turns the pass off so every place read is retained and released
after its statement. It runs each build 11 times (`RUNS=n` changes that) and prints the median,
minimum and maximum wall time. Both builds go through clang at `-O0` (BK-1). Which `agl` binary
builds them does not matter: it only emits the IR.
