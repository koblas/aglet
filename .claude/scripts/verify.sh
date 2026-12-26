#!/bin/sh
# The aglet gate: fmt (applied, not only checked), clippy, the test
# suite but for gen_suite, and the conformance case count.
# Prints one "<step> rc=<n>" line per step and exits 1 if any step failed.
# Output from each step goes to a log under $TMPDIR, named in its rc line;
# read that log on failure rather than re-running.
#
# usage: .claude/scripts/verify.sh
# Runs cargo directly inside the devenv shell (direnv), otherwise through
# `devenv shell --`.
set -u

root=$(git rev-parse --show-toplevel) || exit 2
cd "$root" || exit 2
dir=$(mktemp -d "${TMPDIR:?TMPDIR must be set}/verify.XXXXXX") || exit 2

if [ -n "${DEVENV_ROOT:-}" ] && command -v cargo >/dev/null 2>&1; then
	run() { "$@"; }
else
	run() { devenv shell -- "$@"; }
fi

step() {
	name=$1
	shift
	log="$dir/$name.log"
	run "$@" >"$log" 2>&1
	rc=$?
	if [ "$rc" -ne 0 ]; then
		grep -E '^(error|warning|test .* FAILED|---- |thread .* panicked|Diff in| +FAIL )' "$log" | head -40
	fi
	echo "$name rc=$rc (log: $log)"
	return "$rc"
}

failed=0
step rustc rustc --version || failed=1
echo "rustc: $(grep '^rustc ' "$dir/rustc.log" | tail -1); pinned: $(grep -o 'version = "[0-9.]*"' devenv.nix | head -1)"
# fmt rewrites instead of checking: a formatting slip is fixed here, not
# reported for another round. CI still runs --check, so commit what it changed.
unformatted=$(run cargo fmt --all -- --check -l 2>/dev/null | grep '\.rs$' | sed "s|^$root/||" | sort -u)
step fmt cargo fmt --all || failed=1
if [ -n "$unformatted" ]; then
	echo "fmt: reformatted $(echo "$unformatted" | wc -l | tr -d ' ') file(s); commit them: $(echo "$unformatted" | tr '\n' ' ')"
fi
# --locked, as in CI: a Cargo.lock that is out of date fails here, not on the PR.
step clippy cargo clippy --workspace --all-targets --locked -- -D warnings || failed=1
# nextest runs each test in its own process, in parallel. It does not run
# doctests; the workspace has none.
# A native case whose emitted module, runtime and clang are unchanged is
# compared by what it printed before, not built and run again
# (crates/agl/tests/common/reuse.rs). All checkouts share the runs. CI builds
# and runs every case; so does AGL_TEST_REUSE= here.
reuse=${AGL_TEST_REUSE-$(git rev-parse --path-format=absolute --git-common-dir)/aglet-native-runs}
if [ -n "$reuse" ]; then
	mkdir -p "$reuse" || exit 2
	find "$reuse" -maxdepth 1 -type f \( -name '*.run' -o -name '*.tmp' \) -mtime +14 -delete
fi
# Generated programs (gen_suite) are CI's: about 200 CPU seconds here, and CI
# runs them in `test` and, with many more seeds, in both sanitizer jobs. After a
# change to the backend or the runtime, run them by hand first:
# cargo nextest run -p agl --test gen_suite
step test env AGL_TEST_REUSE="$reuse" AGL_TEST_REUSE_LOG="$dir/reuse" \
	cargo nextest run --workspace --locked --no-fail-fast -E 'not binary(gen_suite)' || failed=1

if [ -f "$dir/test.log" ]; then
	grep -E '^ +Summary ' "$dir/test.log" | tail -1 | sed 's/^ *Summary \[[^]]*\] */tests: /'
fi
if [ -f "$dir/reuse" ]; then
	echo "native cases: $(grep -c reused "$dir/reuse") reused, $(grep -c built "$dir/reuse") built"
fi
echo "not run here: gen_suite (CI runs it)"
accept=$(find conformance -mindepth 2 -maxdepth 2 -type d -name '0*' | wc -l | tr -d ' ')
reject=$(find conformance -mindepth 2 -maxdepth 2 -type d -name '1*' | wc -l | tr -d ' ')
echo "conformance: $accept accepting, $reject rejecting"

# Record the tree the gate passed on. .claude/scripts/guard.py lets
# `gh pr create` through only when HEAD's tree is this one, so a pull request
# is opened for what was checked. The tree is the working tree as it would be
# committed (git add -A), built in a scratch index.
stamp="$(git rev-parse --absolute-git-dir)/aglet-verify-ok"
if [ "$failed" -eq 0 ]; then
	tree=$(GIT_INDEX_FILE="$dir/index" sh -c 'git read-tree HEAD && git add -A && git write-tree')
	echo "$tree" >"$stamp"
else
	rm -f "$stamp"
fi

exit "$failed"
