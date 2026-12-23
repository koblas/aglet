#!/bin/sh
# The memory checks of compiled programs (DOC-SPEC 15, "Memory safety is a
# property of the runtime", requirement 1; design 940). Builds the runtime with
# the address sanitizer and runs, against it, the unit tests of agl-rt and the
# compiled programs of conformance/run (sim_suite) and conformance/agl-run
# (build_suite). First come the controls: seeded faults that must be reported.
#
# Prints one "<step> rc=<n>" line per step and exits 1 if any failed. A report
# the sanitizer wrote fails it, whatever a suite's exit status. Everything goes
# to a directory of this run's own under target/sanitize, kept on failure.
#
# usage: .claude/scripts/sanitize.sh address
set -u

if [ $# -ne 1 ] || [ "$1" != address ]; then
	echo "usage: sanitize.sh address (no other sanitizer is supported yet)" >&2
	exit 2
fi
root=$(cd "$(dirname "$0")/../.." && pwd) || exit 2
cd "$root" || exit 2
# As verify.sh: inside the devenv shell where there is one, else plain cargo.
if [ -z "${DEVENV_ROOT:-}" ] && command -v devenv >/dev/null 2>&1; then
	exec devenv shell -- "$root/.claude/scripts/sanitize.sh" "$@"
fi
# UPDATE_EXPECT would bless; the others would change what is built or reported.
unset UPDATE_EXPECT AGL_SANITIZE_BUG ASAN_OPTIONS RUSTFLAGS CARGO_ENCODED_RUSTFLAGS

target=${CARGO_TARGET_DIR:-$root/target}
mkdir -p "$target/sanitize" || exit 2
target=$(cd "$target" && pwd) || exit 2
run=$(mktemp -d "$target/sanitize/run.XXXXXX") || exit 2
mkdir "$run/log" "$run/control" "$run/cwd" || exit 2

clang=$(command -v "${AGL_CLANG:-clang}") || {
	echo "sanitize.sh: no clang" >&2
	exit 2
}
unset AGL_CLANG
host=$(rustc -vV | sed -n 's/^host: //p')
# The sanitizer's runtime comes with rustc, on both systems: clang's own hangs
# on macOS.
lib=$(rustc --print sysroot)/lib/rustlib/$host/lib
if [ -f "$lib/librustc-stable_rt.asan.dylib" ]; then
	link="$lib/librustc-stable_rt.asan.dylib -Wl,-rpath,$lib"
elif [ -f "$lib/librustc-stable_rt.asan.a" ]; then
	link="-Wl,--whole-archive $lib/librustc-stable_rt.asan.a -Wl,--no-whole-archive"
	link="$link -Wl,--export-dynamic -lpthread -lm -ldl -lrt -lresolv"
else
	echo "sanitize.sh: $(rustc --version) has no address sanitizer runtime for $host" >&2
	exit 2
fi
symbolizer=$("$clang" -print-prog-name=llvm-symbolizer)
[ -x "$symbolizer" ] || symbolizer=$(command -v llvm-symbolizer || command -v atos || command -v addr2line)

failed=0

# step <name> <command...>: runs it into its own log and prints its rc line.
step() {
	name=$1
	shift
	began=$(date +%s)
	"$@" >"$run/$name.log" 2>&1
	rc=$?
	if [ "$rc" -ne 0 ]; then
		grep -E '^(error|warning|test .* FAILED|thread .* panicked|[0-9]{4}-[^ ]*.*:)' "$run/$name.log" | cut -c1-300 | head -40
		echo "--- the end of $run/$name.log"
		tail -40 "$run/$name.log" | cut -c1-300
	fi
	echo "$name rc=$rc ($(($(date +%s) - began))s, log: $run/$name.log)"
	return "$rc"
}

# options <directory for reports>: the sanitizer's options, for every program.
# exitcode: a status no case expects. use_sigaltstack: the runtime has its own
# signal stack, which the sanitizer would unmap. detect_stack_use_after_return:
# it moves frames to a side stack that ending a task frees under the running
# frame. The leak check runs where the runtime's `main` asks for it, not at each
# exit; macOS has none.
options() {
	case $host in
	*linux*) leaks=detect_leaks=1:leak_check_at_exit=0 ;;
	*) leaks=detect_leaks=0 ;;
	esac
	echo "exitcode=86:abort_on_error=0:use_sigaltstack=0:detect_stack_use_after_return=0:$leaks:log_exe_name=1:log_path='$1/r':external_symbolizer_path='$symbolizer'"
}

# Stable rustc takes -Z only with RUSTC_BOOTSTRAP. The flags are those of
# crates/agl-llvm/build.rs, in a debug build, and the sanitizer's.
# runtime <archive> <directory for reports> [flag...]
runtime() {
	out=$1
	reports=$2
	shift 2
	RUSTC_BOOTSTRAP=1 AGL_SANITIZE_OPTIONS=$(options "$reports") \
		rustc -Zsanitizer=address --cfg agl_sanitize --cfg agl_audit "$@" \
		--crate-type staticlib --crate-name agl_rt --edition 2024 \
		-C panic=abort -C opt-level=2 -C debuginfo=line-tables-only \
		--target "$host" -o "$out" crates/agl-rt/src/lib.rs
}

# unit <directory for reports> <extra rustc flags> [cargo test argument...]
unit() {
	reports=$1
	flags=$2
	shift 2
	RUSTC_BOOTSTRAP=1 RUSTFLAGS="-Zsanitizer=address --cfg agl_sanitize $flags" \
		CARGO_TARGET_DIR=$target/sanitize/unit ASAN_OPTIONS=$(options "$reports") \
		cargo test --locked -p agl-rt --lib --target "$host" "$@"
}

# wrapper <file> <runtime archive>: a clang for `agl build`. It compiles the
# module with the sanitizer and links that runtime instead of the one given.
# LLVM checks only the functions that have the attribute, so it refuses a
# module where any would lack it, and an object or a runtime with no checks.
# The suites clear the environment, so all it needs is written into it.
wrapper() {
	cat >"$1" <<END
#!/bin/sh
PATH='$PATH'
clang='$clang'
runtime='$2'
link='$link'
END
	cat >>"$1" <<'END'
fail() {
	echo "sanitize.sh: $1" >&2
	exit 1
}
checks() {
	LC_ALL=C grep -Eaq '__asan_(report_)?load' "$1"
}
case " $* " in
*".ll "*) ;;
*) exec "$clang" "$@" ;;
esac
swapped=
for a; do
	shift
	case $a in
	*.ll)
		grep '^define ' "$a" | grep -v ' #0 ' >&2 && fail "a function lacks the module's attributes, #0"
		[ "$(grep -c '^attributes #' "$a")" = 1 ] || fail "not one attribute set"
		sed 's/^attributes #0 = {/& sanitize_address/' "$a" >"$a.san.ll" || exit 1
		"$clang" -w -O0 -c -fsanitize=address "$a.san.ll" -o "$a.san.o" || exit 1
		checks "$a.san.o" || fail "the compiled module has no checks"
		a=$a.san.o
		;;
	*/libagl_rt.a)
		checks "$runtime" || fail "the runtime has no checks"
		swapped=1
		a=$runtime
		;;
	esac
	set -- "$@" "$a"
done
[ -n "$swapped" ] || fail "no runtime to replace"
"$clang" "$@" $link || exit 1
echo linked >>"$0.linked"
END
	chmod +x "$1"
}

# control <name> <pattern> <command...>: a seeded fault. The command must leave
# a report that has the pattern, or none and rc 0 when the pattern is `none`.
control() {
	name=$1
	want=$2
	shift 2
	command="$*"
	rm -rf "$run/control"
	mkdir "$run/control" || exit 2
	(cd "$run/cwd" && "$@") >"$run/control-$name.log" 2>&1
	rc=$?
	cat "$run/control"/* >>"$run/control-$name.log" 2>/dev/null
	bad=0
	if [ "$want" = none ]; then
		[ "$rc" -eq 0 ] && [ -z "$(command ls -A "$run/control")" ] || bad=1
	else
		[ "$rc" -ne 0 ] || [ "$want" = 'detected memory leaks' ] || bad=1
		cat "$run/control"/* 2>/dev/null | grep -Eq "(Address|Leak)Sanitizer: $want" || bad=1
	fi
	# The runtime's own handler must not take a wild access for its overflow.
	grep -q 'ran out of native stack' "$run/control-$name.log" && bad=1
	echo "control-$name rc=$bad (wanted: $want, log: $run/control-$name.log)"
	if [ "$bad" -ne 0 ]; then
		failed=1
		echo "--- $command gave rc=$rc and:"
		head -40 "$run/control-$name.log" | cut -c1-300
	fi
}

# The runtimes go to their own directories: the controls leave reports.
echo "$(rustc --version), $("$clang" --version | head -1), $host"
wrapper "$run/cc-control" "$run/bug.a"
wrapper "$run/cc-sim" "$run/runtime.a"
wrapper "$run/cc-build" "$run/runtime.a"
step build cargo test --locked --no-run -p agl --test sim_suite --test build_suite &
suites=$!
step runtime runtime "$run/runtime.a" "$run/log" &
good=$!
step runtime-with-bugs runtime "$run/bug.a" "$run/control" --cfg agl_sanitize_bug &
bugs=$!
step unit-build-with-bugs unit "$run/control" '--cfg agl_sanitize_bug' --no-run &
units=$!
for job in $suites $good $bugs $units; do
	wait "$job" || failed=1
done
[ "$failed" -eq 0 ] || exit 1

# 1. A load from a freed block, in a module: the attribute is what finds it.
cat >"$run/module.ll" <<'END'
declare ptr @malloc(i64)
declare void @free(ptr)
define i32 @main() #0 {
entry:
  %p = call ptr @malloc(i64 32)
  store i64 7, ptr %p
  call void @free(ptr %p)
  %v = load volatile i64, ptr %p
  ret i32 0
}
attributes #0 = { uwtable }
END
module() {
	ASAN_OPTIONS=$(options "$run/control") "$1"
}
"$run/cc-control" -O0 -w "$run/module.ll" "$run/libagl_rt.a" -o "$run/module" >"$run/module.log" 2>&1 || cat "$run/module.log"
control module 'heap-use-after-free' module "$run/module"
# shellcheck disable=SC2086 # the link flags are words
"$clang" -w -O0 -c -fsanitize=address "$run/module.ll" -o "$run/bare.o" && "$clang" "$run/bare.o" $link -o "$run/bare"
control module-without-attribute none module "$run/bare"

# 2, 3, 5 and 6. Faults of the runtime, in a program of the suites. The stats
# are on, as the suites have them, so that a freed object must really be freed.
(cd conformance/run/0059-view-outlives-its-source &&
	AGL_CLANG=$run/cc-control "$target/debug/agl" build -o "$run/program") || failed=1
seeded() {
	AGL_SANITIZE_BUG=$1 AGL_RT_STATS=$run/stats "$run/program"
}
control no-bug none seeded none
control retain-after-free 'heap-use-after-free' seeded retain-after-free
control string-retain 'heap-use-after-free' seeded string-retain
control double-free 'attempting double-free' seeded double-free
# These two are read by rustc's prebuilt `core` alone, which has no checks.
control utf8-after-free 'heap-use-after-free' seeded utf8-after-free
control has-past-end 'heap-buffer-overflow' seeded has-past-end
control wild-load 'SEGV on unknown address 0x0*10 ' seeded wild-load
case $host in
*linux*) control raw-leak 'detected memory leaks' seeded raw-leak ;;
esac

# 4. The unit tests read freed blocks too.
seeded_unit() {
	cd "$root" && unit "$run/control" '--cfg agl_sanitize_bug' "$1"
}
control unit-freed 'heap-use-after-free' seeded_unit seeded_load_of_a_freed_block
control unit-grown 'heap-use-after-free' seeded_unit seeded_load_of_a_block_that_grew
control unit-bytes 'heap-use-after-free' seeded_unit seeded_bytes_of_a_freed_string
# A slot of a channel's ring with no message, inside a live block.
control unit-taken 'use-after-poison' seeded_unit seeded_load_of_a_taken_message
control unit-dropped 'use-after-poison' seeded_unit seeded_load_of_a_dropped_message
if [ "$failed" -ne 0 ]; then
	echo "sanitize.sh: a control did not do what it should, so the suites would prove nothing"
	exit 1
fi

step unit-tests unit "$run/log" '' &
units=$!
AGL_CLANG=$run/cc-sim step sim_suite cargo test --locked -p agl --test sim_suite &
sim=$!
AGL_CLANG=$run/cc-build step build_suite cargo test --locked -p agl --test build_suite &
build=$!
for job in $units $sim $build; do
	wait "$job" || failed=1
done

# A suite that did not use its wrapper checked nothing.
for part in sim build; do
	n=$(cat "$run/cc-$part.linked" 2>/dev/null | wc -l | tr -d ' ')
	[ "$n" -gt 0 ]
	rc=$?
	echo "${part}_suite-programs rc=$rc ($n linked with the sanitizer)"
	[ "$rc" -eq 0 ] || failed=1
done

n=$(command ls -A "$run/log" | wc -l | tr -d ' ')
for report in "$run/log"/*; do
	[ -f "$report" ] || continue
	echo "--- $report"
	head -60 "$report"
done | head -400
[ "$n" -eq 0 ]
rc=$?
echo "reports rc=$rc ($n in $run/log)"
[ "$rc" -eq 0 ] || failed=1

[ "$failed" -ne 0 ] || rm -rf "$run"
exit "$failed"
