#!/usr/bin/env bash
# Builds the workload with the ownership pass and with AGL_BUILD_NAIVE_COUNTS=1,
# runs each RUNS times (default 11) and prints the median, minimum and maximum
# wall time in milliseconds. Usage: bench/714-counts/run.sh [agl binary]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
agl=${1:-$here/../../target/release/agl}
runs=${RUNS:-11}
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
(cd "$here" && "$agl" build -o "$out/pass" >/dev/null)
(cd "$here" && AGL_BUILD_NAIVE_COUNTS=1 "$agl" build -o "$out/naive" >/dev/null)
for v in pass naive; do
  times=()
  for _ in $(seq "$runs"); do
    t0=$(perl -MTime::HiRes=time -e 'print time')
    "$out/$v" >/dev/null
    t1=$(perl -MTime::HiRes=time -e 'print time')
    times+=("$(perl -e "printf '%.1f', ($t1 - $t0) * 1000")")
  done
  sorted=$(printf '%s\n' "${times[@]}" | sort -n)
  median=$(echo "$sorted" | sed -n "$(((runs + 1) / 2))p")
  printf '%-6s median %s ms  min %s  max %s  (%s runs)\n' "$v" "$median" \
    "$(echo "$sorted" | head -1)" "$(echo "$sorted" | tail -1)" "$runs"
done
