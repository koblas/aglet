#!/bin/sh
# Runs the spike in a Linux container (README.md). Usage from the repo root:
#   spike/llvm-runtime/run-linux.sh arm64|amd64 [section]
#   spike/llvm-runtime/run-linux.sh arm64|amd64 musl [section]
# `musl` builds one static file against musl, with the IR's landing pads on
# Rust's own personality (AGL_PERSONALITY=rust), and runs that.
# Needs Docker (OrbStack on macOS). The image is built from the Dockerfile
# beside this script; the build cache lives in a named volume, so the macOS
# target/ directory is left alone.
set -eu
arch=${1:?arm64 or amd64}
shift
here=$(cd "$(dirname "$0")" && pwd)
docker build -q --platform "linux/$arch" -t "agl-spike:$arch" "$here" >/dev/null
note=""
if [ "$arch" = amd64 ] && [ "$(uname -m)" = arm64 ]; then
  note="x86-64 code run by Rosetta 2 inside OrbStack's arm64 VM: timings are emulated, not native"
fi
host_cpu=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || true)
if [ "${1:-}" = musl ]; then
  shift
  case $arch in arm64) triple=aarch64-unknown-linux-musl ;; *) triple=x86_64-unknown-linux-musl ;; esac
  exec docker run --rm --platform "linux/$arch" \
    -v "$here:/src:ro" -v "agl-spike-target-$arch:/target" \
    -e CARGO_TARGET_DIR=/target -e AGL_PERSONALITY=rust -e AGL_PLATFORM_NOTE="static musl build${note:+; $note}" -e AGL_HOST_CPU="$host_cpu" \
    -e AGL_RUNS -e AGL_WORKERS \
    "agl-spike:$arch" sh -c "cargo build -q --release --target $triple && file /target/$triple/release/agl-llvm-spike >&2 && /target/$triple/release/agl-llvm-spike $*"
fi
exec docker run --rm --platform "linux/$arch" \
  -v "$here:/src:ro" -v "agl-spike-target-$arch:/target" \
  -e CARGO_TARGET_DIR=/target -e AGL_PLATFORM_NOTE="$note" -e AGL_HOST_CPU="$host_cpu" \
  -e AGL_RUNS -e AGL_WORKERS \
  "agl-spike:$arch" cargo run -q --release -- "$@"
