#!/usr/bin/env bash
# The strict Go profile as one command.
#
#   g4/gate.sh [--base COMMIT [--signoffs FILE]] [--vuln] [DIR]
#
# DIR is the Go module to check, g4/go when it is left out. With --base, the
# check-integrity tool also compares it with the commit that the change starts
# from. --vuln adds govulncheck, which needs vuln.go.dev. Every step runs,
# whatever the others find, and
# the script prints rc= for each. It exits 0 only when all of them are 0.
set -uo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
base='' signoffs='' vuln='' dir="$here/go"
while [ $# -gt 0 ]; do
  case $1 in
    --base) base=${2:?--base needs a commit}; shift 2 ;;
    --signoffs) signoffs=${2:?--signoffs needs a file}; shift 2 ;;
    --vuln) vuln=1; shift ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) dir=$1; shift ;;
  esac
done
dir=$(cd "$dir" && pwd) || exit 2

# The version of each tool. golangci-lint is a program of its own.
golangci=2.14
cache=${XDG_CACHE_HOME:-$HOME/.cache}/go-profile
mkdir -p "$cache"
install() { # NAME PACKAGE@VERSION
  local bin="$cache/${2##*@}"
  [ -x "$bin/$1" ] || GOBIN="$bin" go install "$2" >&2 || exit 2
  ln -sf "$bin/$1" "$cache/$1"
}
install nilaway go.uber.org/nilaway/cmd/nilaway@v0.0.0-20261231181801-16dd99277211 || exit 2
install checklocks gvisor.dev/gvisor/tools/checklocks/cmd/checklocks@v0.0.0-20261230075105-b7ef2534a0ae || exit 2
install go-arch-lint github.com/fe3dback/go-arch-lint@v1.19.3 || exit 2
[ -z "$vuln" ] || install govulncheck golang.org/x/vuln/cmd/govulncheck@v1.11.0 || exit 2
(cd "$here/goprofile" && go build -o "$cache/goprofile" ./cmd/goprofile) || exit 2
case $(golangci-lint version 2>&1) in
  *"version $golangci."*) ;;
  *) echo "golangci-lint $golangci is needed: https://golangci-lint.run/docs/welcome/install/" >&2; exit 2 ;;
esac

cd "$dir" || exit 2
module=$(go list -m) || exit 2
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

steps=()
step() { # NAME COMMAND...
  local name=$1
  shift
  steps+=("$name")
  ("$@" >"$out/$name" 2>&1; echo $? >"$out/$name.rc") &
}
unformatted() { local files; files=$(gofmt -l .); [ -z "$files" ] || { echo "$files"; return 1; }; }
# NilAway can exit 0 with findings, so what it prints counts.
nilaway() { local text; text=$("$cache/nilaway" -include-pkgs="$module" -pretty-print=false ./... 2>&1); local rc=$?; echo "$text"; [ $rc = 0 ] && [ -z "$text" ]; }

step format unformatted
step tidy go mod tidy -diff
step lint golangci-lint run ./...
step nilaway nilaway
step checklocks go vet -vettool="$cache/checklocks" ./...
if [ -f .go-arch-lint.yml ]; then
  step imports "$cache/go-arch-lint" check --project-path .
fi
step goprofile "$cache/goprofile" check .
if [ -n "$base" ]; then
  step integrity "$cache/goprofile" integrity -base "$base" ${signoffs:+-signoffs "$signoffs"} .
fi
[ -z "$vuln" ] || step vuln "$cache/govulncheck" ./...
step test go test -race ./...
step contracts "$cache/goprofile" test ./...
wait

status=0
for name in "${steps[@]}"; do
  rc=$(cat "$out/$name.rc")
  if [ "$rc" != 0 ]; then
    status=1
    echo "== $name"
    cat "$out/$name"
  fi
done
for name in "${steps[@]}"; do
  echo "$name rc=$(cat "$out/$name.rc")"
done
exit $status
