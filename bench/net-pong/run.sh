#!/usr/bin/env bash
# Throughput of a built AGL server (#911): redis-benchmark PING against
# src/main.agl, at 1 client, 50 clients, and 50 clients pipelining 16.
#
#   bench/net-pong/run.sh AGL [AGL_B]
#
# AGL builds the server; a second binary AGL_B builds a second one, and the
# two are run in turn, round by round, so load on the machine hits both
# alike. Prints one row per server and load: the median over RUNS rounds of
# requests per second, p50 and p99 latency in ms, and with COUNT=1 the host
# calls per request from syscalls.c (macOS) or syscalls_linux.c (Linux).
#
#   RUNS=n     rounds (default 3)
#   COUNT=1    count poller polls, blocks, changes, recv and send per request
#   TSV=path   also write the table to path, tab-separated, for compare.py
#   REDIS=1    add redis-server as a baseline row
#   INTERP=1   add `agl run` (the interpreter) with AGL, at a tenth the requests
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
[ $# -ge 1 ] || { echo "usage: $0 AGL [AGL_B]" >&2; exit 2; }
command -v redis-benchmark >/dev/null || { echo "$0: redis-benchmark not found (brew install redis, or apt install redis-tools)" >&2; exit 2; }
runs=${RUNS:-3}
out=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null || true; rm -rf "$out"' EXIT

agl_a=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
servers=(a)
(cd "$here" && "$agl_a" build -o "$out/a" >/dev/null)
if [ $# -ge 2 ]; then
  agl_b=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
  (cd "$here" && "$agl_b" build -o "$out/b" >/dev/null)
  servers+=(b)
fi
if [ "${REDIS:-}" = 1 ]; then
  command -v redis-server >/dev/null || { echo "$0: redis-server not found" >&2; exit 2; }
  servers+=(redis)
fi
[ "${INTERP:-}" = 1 ] && servers+=(interp)
preload=
if [ "${COUNT:-}" = 1 ]; then
  if [ "$(uname)" = Darwin ]; then
    clang -dynamiclib -O2 -o "$out/syscalls.dylib" "$here/syscalls.c"
  else
    clang -shared -fPIC -O2 -o "$out/syscalls.dylib" "$here/syscalls_linux.c" -ldl
  fi
  preload=$out/syscalls.dylib
fi

free_port() {
  python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'
}

# Starts server $1 on port $2, its stderr to $3; sets `pid`.
start() {
  case $1 in
    a | b) DYLD_INSERT_LIBRARIES=$preload LD_PRELOAD=$preload "$out/$1" "$2" 2>"$3" & ;;
    redis) redis-server --port "$2" --save '' --appendonly no >/dev/null 2>"$3" & ;;
    interp) (cd "$here" && exec "$agl_a" run -- "$2") 2>"$3" & ;;
  esac
  pid=$!
  for _ in $(seq 100); do
    (exec 3<>"/dev/tcp/127.0.0.1/$2") 2>/dev/null && return
    sleep 0.05
  done
  echo "$0: server $1 did not listen on $2" >&2
  exit 1
}

# One redis-benchmark run of server $1 at $2 clients, $3 requests, pipeline
# $4; appends "server clients pipeline rps p50 p99 [calls]" to results.
bench() {
  local port err n=$3
  [ "$1" = interp ] && n=$((n / 10))
  port=$(free_port)
  err=$out/err.$1
  start "$1" "$port" "$err"
  local row
  row=$(timeout 300 redis-benchmark -p "$port" -t ping_mbulk -c "$2" -n "$n" -P "$4" --csv 2>/dev/null |
    tail -n +2 | tr -d '"' | awk -F, '{print $2, $5, $7}')
  local calls=-
  if [ -n "$preload" ] && [ "$1" != redis ] && [ "$1" != interp ]; then
    kill -USR1 "$pid"
    sleep 0.2
    calls=$(awk -v n="$n" '/^polls=/ {
      for (i = 1; i <= NF; i++) { split($i, kv, "="); v[kv[1]] = kv[2] }
      printf "poll=%.2f(%.1fus) block=%.2f change=%.2f recv=%.2f send=%.2f",
        v["polls"] / n, v["polls"] ? v["poll_ns"] / v["polls"] / 1000 : 0,
        v["blocks"] / n, v["changes"] / n, v["recvs"] / n, v["sends"] / n }' "$err")
    calls="$calls total=$(awk -v n="$n" '/^polls=/ {
      for (i = 1; i <= NF; i++) { split($i, kv, "="); v[kv[1]] = kv[2] }
      printf "%.2f", (v["polls"] + v["blocks"] + v["changes"] + v["recvs"] + v["sends"]) / n }' "$err")"
  fi
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  [ -n "$row" ] || row="0 - -"
  echo "$1 $2 $4 $row $calls" >>"$out/results"
}

echo "load: $(uptime | sed 's/.*load average[s]*: //')"
for _ in $(seq "$runs"); do
  for cfg in "1 20000 1" "50 100000 1" "50 400000 16"; do
    for s in "${servers[@]}"; do
      bench "$s" $cfg
    done
  done
done
echo "load: $(uptime | sed 's/.*load average[s]*: //')"

printf '%-7s %7s %8s %10s %8s %8s  %s\n' server clients pipeline rps p50_ms p99_ms "calls per request (last round)"
table() {
for s in "${servers[@]}"; do
  for cfg in "1 1" "50 1" "50 16"; do
    set -- $cfg
    awk -v s="$s" -v c="$1" -v p="$2" '$1 == s && $2 == c && $3 == p' "$out/results" |
      sort -k4,4n | awk -v runs="$runs" '
        { rows[NR] = $0; calls = "" ; for (i = 7; i <= NF; i++) calls = calls " " $i; last = calls }
        END {
          split(rows[int((NR + 1) / 2)], m, " ")
          printf "%-7s %7s %8s %10.0f %8s %8s %s\n", m[1], m[2], m[3], m[4], m[5], m[6], last
        }'
  done
done
}
table | tee "$out/table"
# server clients pipeline rps p50_ms p99_ms calls, calls the total host calls
# per request or - without COUNT=1.
if [ -n "${TSV:-}" ]; then
  printf 'server\tclients\tpipeline\trps\tp50_ms\tp99_ms\tcalls\n' >"$TSV"
  awk -v OFS='\t' '{ c = "-"; for (i = 7; i <= NF; i++) if ($i ~ /^total=/) c = substr($i, 7)
    print $1, $2, $3, $4, $5, $6, c }' "$out/table" >>"$TSV"
fi
