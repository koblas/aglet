#!/bin/sh
# The memory checks of compiled programs (DOC-SPEC 15, "Memory safety is a
# property of the runtime", requirements 1 and 3; design 940). Builds the runtime
# with the address or the thread sanitizer and runs, against it, the compiled
# programs of conformance/run (sim_suite) and conformance/agl-run (build_suite),
# generated ones (gen_suite), and the unit tests of agl-rt, which start no task:
# all of them with the address one; with the thread one those of the pool, the
# counts, the constants, the containers, the lock, the helper threads and
# `par_map`, whose workers are threads of the test. First come the controls: seeded faults that must be
# reported. `generated` runs the generated programs alone: a seed, a range
# `FROM..TO`, or the fixed set.
#
# With the thread sanitizer those programs have one worker, whatever
# AGL_WORKERS says, so that nothing but a hand-off orders two tasks (design 940).
# The par-map cases then run again on the workers they ask for, and the agl-run
# cases that start tasks on four (`tasks`), with a runtime that lets the
# sanitizer see what orders them (design 997). With the address one build_suite
# runs those on four workers itself.
#
# Prints one "<step> rc=<n>" line per step and exits 1 if any failed. A report
# the sanitizer wrote fails it, whatever a suite's exit status. Everything goes
# to a directory of this run's own under target/sanitize, kept on failure.
#
# usage: .claude/scripts/sanitize.sh address|thread [generated [SEEDS]]
set -u

usage() {
	echo "usage: sanitize.sh address|thread [generated [SEEDS]]" >&2
	exit 2
}

kind=${1:-}
# rt: rustc's name for the sanitizer's runtime. cfg: what the runtime is built
# with. module_checks, runtime_checks: what only the sanitizer's pass puts in an
# object; races.rs itself names __tsan_read8.
case $kind in
address)
	rt=asan
	cfg='--cfg agl_sanitize'
	header='(Address|Leak)Sanitizer: '
	module_checks='__asan_(report_)?load'
	runtime_checks=$module_checks
	;;
thread)
	rt=tsan
	# rustc's prebuilt `core` is not instrumented.
	cfg='-Cunsafe-allow-abi-mismatch=sanitizer --cfg agl_sanitize_thread'
	header='ThreadSanitizer: '
	module_checks='__tsan_(read|write)[0-9]'
	runtime_checks=__tsan_func_entry
	;;
*) usage ;;
esac
case $#${2:-} in
1) seeds=full generated= ;;
2generated | 3generated) seeds=${3:-full} generated=1 ;;
*) usage ;;
esac
root=$(cd "$(dirname "$0")/../.." && pwd) || exit 2
cd "$root" || exit 2
# As verify.sh: inside the devenv shell where there is one, else plain cargo.
if [ -z "${DEVENV_ROOT:-}" ] && command -v devenv >/dev/null 2>&1; then
	exec devenv shell -- "$root/.claude/scripts/sanitize.sh" "$@"
fi
# UPDATE_EXPECT would bless; the others would change what is built or reported.
unset UPDATE_EXPECT AGL_SANITIZE_BUG ASAN_OPTIONS TSAN_OPTIONS RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
unset AGL_WORKERS AGL_RT_STRESS AGL_STRESS_SEEDS AGL_SUITE_ONLY_TASKS
unset AGL_TEST_REUSE AGL_TEST_REUSE_LOG AGL_GEN_SEEDS AGL_GEN_WANT AGL_GEN_REPEAT AGL_GEN_REPORTS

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
if [ -f "$lib/librustc-stable_rt.$rt.dylib" ]; then
	link="$lib/librustc-stable_rt.$rt.dylib -Wl,-rpath,$lib"
elif [ -f "$lib/librustc-stable_rt.$rt.a" ]; then
	link="-Wl,--whole-archive $lib/librustc-stable_rt.$rt.a -Wl,--no-whole-archive"
	link="$link -Wl,--export-dynamic -lpthread -lm -ldl -lrt -lresolv"
else
	echo "sanitize.sh: $(rustc --version) has no $kind sanitizer runtime for $host" >&2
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
		grep -E '^(error|warning|=== |repeat: |test .* FAILED|thread .* panicked|[0-9]{4}-[^ ]*.*:)' "$run/$name.log" | cut -c1-300 | head -40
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
# exit; macOS has none. atexit_sleep_ms: each program would wait a second for
# other threads to race with its end. history_size: the most there is of what a
# task did, without which a race with it is lost. ignore_*: by default macOS
# checks nothing that a memcpy reads or writes.
options() {
	case $kind$host in
	thread*) only=atexit_sleep_ms=0:history_size=7:ignore_interceptors_accesses=0:ignore_noninstrumented_modules=0 ;;
	*linux*) only=use_sigaltstack=0:detect_stack_use_after_return=0:detect_leaks=1:leak_check_at_exit=0 ;;
	*) only=use_sigaltstack=0:detect_stack_use_after_return=0:detect_leaks=0 ;;
	esac
	echo "exitcode=86:abort_on_error=0:$only:log_exe_name=1:log_path='$1/r':external_symbolizer_path='$symbolizer'"
}

# Stable rustc takes -Z only with RUSTC_BOOTSTRAP. The flags are those of
# crates/agl-llvm/runtime.rs, the cfgs of a debug `agl`'s plain builds, and the
# sanitizer's.
# runtime <archive> <directory for reports> [flag...]
runtime() {
	out=$1
	reports=$2
	shift 2
	# shellcheck disable=SC2086 # the flags are words
	RUSTC_BOOTSTRAP=1 AGL_SANITIZE_OPTIONS=$(options "$reports") \
		rustc -Zsanitizer="$kind" $cfg --cfg agl_audit --cfg agl_counts "$@" \
		--crate-type staticlib --crate-name agl_rt --edition 2024 \
		-C panic=abort -C opt-level=2 -C debuginfo=line-tables-only \
		--target "$host" -o "$out" crates/agl-rt/src/lib.rs
}

# unit <directory for reports> <extra rustc flags> [cargo test argument...]
# With the thread sanitizer the tests start threads of their own, with no task,
# so the cfg by which a runtime speaks for its tasks is left out. `std` is not
# built with the sanitizer, which then takes what the test harness does with
# its locks and channels for races: those are left out of its reports. So is
# `set_errno`: a new thread can get the `errno` address of one that ended, and
# nothing the sanitizer sees orders the two.
unit() {
	reports=$1
	flags=$2
	shift 2
	case $kind in
	address) flags="$cfg $flags" ;;
	thread) flags="-Cunsafe-allow-abi-mismatch=sanitizer $flags" ;;
	esac
	printf 'race:%s\n' 'std*sync*mutex' 'std*sync*mpmc' set_errno >"$run/unit.supp"
	RUSTC_BOOTSTRAP=1 RUSTFLAGS="-Zsanitizer=$kind $flags" \
		CARGO_TARGET_DIR=$target/sanitize/unit-$kind \
		ASAN_OPTIONS=$(options "$reports") TSAN_OPTIONS=$(options "$reports"):suppressions=$run/unit.supp \
		cargo test --locked -p agl-rt --lib --target "$host" "$@"
}

# wrapper <file> <runtime archive>: a clang for `agl build`. It compiles the
# module with the sanitizer and links that runtime instead of the one given.
# LLVM checks only the functions that have the attribute, so it refuses a
# module where any would lack it, and an object or a runtime with no checks.
# The suites clear the environment, so all it needs is written into it. With the
# thread sanitizer it also names, in the module, the file that a program adds a
# line to when it starts its first task.
wrapper() {
	: >"$1.tasks"
	cat >"$1" <<END
#!/bin/sh
PATH='$PATH'
clang='$clang'
runtime='$2'
link='$link'
kind='$kind'
module_checks='$module_checks'
runtime_checks='$runtime_checks'
END
	cat >>"$1" <<'END'
fail() {
	echo "sanitize.sh: $1" >&2
	exit 1
}
checks() {
	LC_ALL=C grep -Eaq "$1" "$2"
}
# A program in several units (design 1074) comes as one `-c` call for each,
# then a link of the objects.
unit=
case " $* " in
*" -c "*".ll "*) unit=1 ;;
*".ll "* | */libagl_rt.a*) ;;
*) exec "$clang" "$@" ;;
esac
swapped=
for a; do
	shift
	case $a in
	*.ll)
		grep '^define ' "$a" | grep -v ' #0 ' >&2 && fail "a function lacks the module's attributes, #0"
		[ "$(grep -c '^attributes #' "$a")" = 1 ] || fail "not one attribute set"
		sed "s/^attributes #0 = {/& sanitize_$kind/" "$a" >"$a.san.ll" || exit 1
		if [ "$kind" = thread ]; then
			tasks=$0.tasks
			# A closure is private: with no symbol, a report gives it the
			# name of the function before it.
			sed 's/^define private /define internal /' "$a.san.ll" >"$a.named.ll" && mv "$a.named.ll" "$a.san.ll" || exit 1
			# A task ignores ordering, that of the flag of a module constant
			# too. So an acquiring load of one says so to the runtime, which
			# stores it; one with a weaker order says nothing.
			awk '
				{ print }
				/^  %f[0-9]* = load atomic i8, ptr @(cd[0-9]+|u[0-9a-f]+[.][0-9]+) acquire,/ { print "  call void @agl_rt_race_take(ptr " $7 ")" }
				END { print "declare void @agl_rt_race_take(ptr)" }
			' "$a.san.ll" >"$a.flags.ll" && mv "$a.flags.ll" "$a.san.ll" || exit 1
			# Once in the program, beside a table that is.
			grep -q '^@agl_locs = ' "$a" && printf '@agl_sanitize_tasks = constant [%d x i8] c"%s\\00"\n' $((${#tasks} + 1)) "$tasks" >>"$a.san.ll"
		fi
		"$clang" -w -O0 -c "-fsanitize=$kind" "$a.san.ll" -o "$a.san.o" || exit 1
		# What is left is `-o` and its file. A unit may load nothing, so its
		# object is not asked for checks.
		if [ -n "$unit" ]; then
			[ "$1" = -o ] || fail "a unit is compiled in a way not known here"
			exec cp "$a.san.o" "$2"
		fi
		checks "$module_checks" "$a.san.o" || fail "the compiled module has no checks"
		a=$a.san.o
		;;
	*/libagl_rt.a)
		checks "$runtime_checks" "$runtime" || fail "the runtime has no checks"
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

# reported <pattern>[ & <pattern>...]: whether one report of the control has the
# first pattern as what it is of, and every other one somewhere.
reported() {
	cat "$run/control"/* 2>/dev/null | awk -v want="$header$1" '
		BEGIN { n = split(want, pattern, " & ") }
		function judge(  i) {
			for (i = 1; i <= n && report ~ pattern[i]; i++);
			if (i > n) found = 1
			report = ""
		}
		/^=+$/ { judge() }
		{ report = report $0 "\n" }
		END { judge(); exit !found }'
}

# control <name> <patterns> <command...>: a seeded fault. The command must leave
# a report that has the patterns, or none and rc 0 when they are `none`.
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
		reported "$want" || bad=1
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
wrapper "$run/cc-gen" "$run/runtime.a"
wrapper "$run/cc-planted" "$run/bug.a"
wrapper "$run/cc-par" "$run/workers.a"
wrapper "$run/cc-par-control" "$run/workers-bug.a"
wrapper "$run/cc-tasks" "$run/workers.a"
others=
[ -n "$generated" ] || others='--test sim_suite --test build_suite'
# shellcheck disable=SC2086 # the suites are words
step build cargo test --locked --no-run -p agl --test gen_suite $others &
suites=$!
step runtime runtime "$run/runtime.a" "$run/log" &
good=$!
bugs=
units=
workers=
if [ -z "$generated" ]; then
	step runtime-with-bugs runtime "$run/bug.a" "$run/control" --cfg agl_sanitize_bug &
	bugs=$!
	step unit-build-with-bugs unit "$run/control" '--cfg agl_sanitize_bug' --no-run &
	units=$!
	step runtime-workers runtime "$run/workers.a" "$run/log" --cfg agl_sanitize_workers &
	workers=$!
	step runtime-workers-with-bugs runtime "$run/workers-bug.a" "$run/control" --cfg agl_sanitize_workers --cfg agl_sanitize_bug &
	workers="$workers $!"
fi
for job in $suites $good $bugs $units $workers; do
	wait "$job" || failed=1
done
[ "$failed" -eq 0 ] || exit 1

# module_control <patterns>: the fault that $run/module.ll holds, which needs no
# runtime of ours: reported through the wrapper, and not without the attribute,
# which is what finds it.
module() {
	ASAN_OPTIONS=$(options "$run/control") TSAN_OPTIONS=$(options "$run/control") "$1"
}
module_control() {
	"$run/cc-control" -O0 -w "$run/module.ll" "$run/libagl_rt.a" -o "$run/module" >"$run/module.log" 2>&1 || cat "$run/module.log"
	control module "$1" module "$run/module"
	# shellcheck disable=SC2086 # the link flags are words
	"$clang" -w -O0 -c "-fsanitize=$kind" "$run/module.ll" -o "$run/bare.o" && "$clang" "$run/bare.o" $link -o "$run/bare"
	control module-without-attribute none module "$run/bare"
}

# compiled <case> <name> [wrapper]: the case's program, with the runtime that
# has faults. As one module, however long it is: the controls look for its
# functions by the names they have there (design 1074).
compiled() {
	(cd "conformance/$1" && AGL_BUILD_SPLIT_FROM=999999999 AGL_CLANG=$run/${3:-cc-control} "$target/debug/agl" build -o "$run/$2") || failed=1
}
# seeded <fault> <name> [argument...]: runs that program with the fault. The
# stats are on, as the suites have them, so that a freed object must really be
# freed.
seeded() {
	fault=$1
	program=$2
	shift 2
	AGL_SANITIZE_BUG=$fault AGL_RT_STATS=$run/stats "$run/$program" "$@"
}

seeded_unit() {
	cd "$root" && unit "$run/control" '--cfg agl_sanitize_bug' "$1"
}

address_controls() {
	# 1. A load from a freed block, in a module.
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
	module_control 'heap-use-after-free'

	# 2, 3, 5 and 6. Faults of the runtime, in a program of the suites.
	compiled run/0059-view-outlives-its-source views
	control no-bug none seeded none views
	control retain-after-free 'heap-use-after-free' seeded retain-after-free views
	control string-retain 'heap-use-after-free' seeded string-retain views
	control double-free 'attempting double-free' seeded double-free views
	# These two are read by rustc's prebuilt `core` alone, which has no checks.
	control utf8-after-free 'heap-use-after-free' seeded utf8-after-free views
	control has-past-end 'heap-buffer-overflow' seeded has-past-end views
	control wild-load 'SEGV on unknown address 0x0*10 ' seeded wild-load views
	case $host in
	*linux*) control raw-leak 'detected memory leaks' seeded raw-leak views ;;
	esac

	# 4. The unit tests read freed blocks too.
	control unit-freed 'heap-use-after-free' seeded_unit seeded_load_of_a_freed_block
	control unit-grown 'heap-use-after-free' seeded_unit seeded_load_of_a_block_that_grew
	control unit-bytes 'heap-use-after-free' seeded_unit seeded_bytes_of_a_freed_string
	# A slot of a channel's ring with no message, inside a live block.
	control unit-taken 'use-after-poison' seeded_unit seeded_load_of_a_taken_message
	control unit-dropped 'use-after-poison' seeded_unit seeded_load_of_a_dropped_message
}

# trapped <command...>: the command ends in a trap, as its case expects.
trapped() {
	"$@"
	[ $? -eq 101 ]
}

# frame <function>: the pattern of its frame in a report. The compiled module
# numbers a file's functions in order, from f0. One that the case does not have
# gives a pattern that no report has: an empty one would match any.
frame() {
	grep -E '^(pub )?fn ' conformance/$ways/src/main.agl |
		awk -v name="$1" 'index($0, "fn " name "(") { print "#[0-9]+ f" NR - 1 " "; found = 1 } END { if (!found) print "no-function-" name }'
}

# route <fault> <route> [patterns]: that route of the case, with the fault, must
# race between the two functions that only it has. A closure's own count is no
# proof: with no mark it races on every route.
route() {
	control "$1-$2" "data race & ${3:-$(frame "$2_here") & $(frame "$2_there")}" seeded "$1" routes "$2"
}

ways=agl-run/0205-build-storage-crosses-every-way
thread_controls() {
	# 10. Two system threads that store to one global.
	cat >"$run/module.ll" <<'END'
declare i32 @pthread_create(ptr, ptr, ptr, ptr)
declare i32 @pthread_join(ptr, ptr)
@shared = global i64 0
define ptr @stores(ptr %arg) #0 {
  store volatile i64 1, ptr @shared
  ret ptr null
}
define i32 @main() #0 {
  %a = alloca ptr
  %b = alloca ptr
  %1 = call i32 @pthread_create(ptr %a, ptr null, ptr @stores, ptr null)
  %2 = call i32 @pthread_create(ptr %b, ptr null, ptr @stores, ptr null)
  %ta = load ptr, ptr %a
  %tb = load ptr, ptr %b
  %3 = call i32 @pthread_join(ptr %ta, ptr null)
  %4 = call i32 @pthread_join(ptr %tb, ptr null)
  ret i32 0
}
attributes #0 = { uwtable }
END
	module_control 'data race & stores.*stores'

	# 12. A worker that frees into a page of another's as into its own.
	control unit-page 'data race & #0 [^ ]*take  & seeded_free_into_anothers_page' seeded_unit seeded_free_into_anothers_page

	compiled $ways routes
	compiled agl-run/1068-build-locked-trap-in-task trap
	control no-bug none seeded none routes
	control no-bug-trap none trapped seeded none trap
	for name in spawned sent locked each nested written copied freed dropped forgotten timer handles worked grown queued heaped cached sorted hashed constant text; do
		control "no-bug-$name" none seeded none routes "$name"
	done

	# 1. Storage that crosses with no shared mark: by each route, by a push into
	# marked storage (a list, a `Deque`, a `Heap`, an `Lru`, a `SortedMap`,
	# a `Map`), and by a copy that takes the place of marked storage.
	for name in spawned sent locked nested; do
		route unmarked "$name"
	done
	there=$(frame each_there)
	route unmarked each "$there.*$there"
	route unmarked-into written
	route unmarked-into queued
	route unmarked-into heaped
	route unmarked-into cached
	route unmarked-into sorted
	route unmarked-into hashed
	route unmarked-into constant
	route unmarked-copy copied
	# 6 and 7. What a dead task did is remembered, and a timer orders nothing.
	route unmarked forgotten
	route unmarked timer
	# 8 and 9. Nor does the drop of a handle of a `Locked` hand anything to its next reader,
	# and a task's access is remembered while it works on.
	route unmarked handles
	route unmarked worked
	# 2. A message whose send orders nothing.
	route no-hand-over sent "$(frame sent_made) & $(frame sent_there)"
	# The runtime reads its text where only `sys::bytes` says so.
	route no-hand-over text "#[0-9]+ agl_rt_bytes_utf8 & $(frame text_made)"
	# 3. Storage written in place under another task. An access of the compiled
	# module is one end of the race.
	route written-shared spawned "#0 f[0-9]+ & $(frame spawned_here) & $(frame spawned_there)"
	# 5. Storage freed while another task may read its items.
	route free-shared freed "#0 $(frame freed_there | cut -d' ' -f2) & races::on::freed"
	# 11. A shared node copied with its count, which its other owner changes. A
	# memcpy reads it, which macOS checks only with the options above. A `Heap`
	# has nodes of its own; the others share those of `tree.rs`.
	route copied-count heaped "#[0-9]+ [^ ]*heap::[^ ]*writable & $(frame heaped_there)"
	route copied-count cached "#[0-9]+ [^ ]*tree::[^ ]*writable & $(frame cached_there)"
	route copied-count sorted "#[0-9]+ [^ ]*tree::[^ ]*writable & $(frame sorted_there)"
	# 4. The last owner writes in place, after an unordered read of the count.
	control relaxed-owner 'data race' seeded relaxed-owner trap

	# 13. Several workers that count the owners of what none of them marked.
	compiled agl-run/0371-build-par-map-counted-nested par cc-par-control
	control no-bug-par none on_workers seeded none par
	control unmarked-par 'data race' on_workers seeded unmarked par
}

# on_workers <command...>: with 4 of them.
on_workers() {
	(
		export AGL_WORKERS=4
		"$@"
	)
}

# par_map: each par-map case, on the workers its `env` asks for, 10 times. What
# it prints, its status and what it leaves live are those of the case. One that
# times the help of other workers gets the longer time for it.
par_map() {
	wrong=0
	for case in conformance/agl-run/*-build-par-map-*; do
		grep -q '^AGL_WORKERS=' "$case/env" || continue
		program=${case##*/}
		(cd "$case" && AGL_CLANG=$run/cc-par "$target/debug/agl" build -o "$run/$program") || return 1
		out=$case/compiled-stdout
		[ -f "$out" ] || out=$case/stdout
		for n in 1 2 3 4 5 6 7 8 9 10; do
			rm -f "$run/par.stats"
			# shellcheck disable=SC2046 # a variable a word
			(cd "$case" && env -i PATH="$PATH" $(cat env) AGL_RT_STATS="$run/par.stats" AGL_TEST_HELPED=1 "$run/$program" >"$run/par.out" 2>"$run/par.err")
			status=$?
			if [ "$status" -eq "$(cat "$case/status")" ] && cmp "$run/par.out" "$out" &&
				cmp "$run/par.err" "$case/stderr" && grep -qx 'live 0' "$run/par.stats"; then
				continue
			fi
			echo "error: $program, run $n: status $status"
			head -5 "$run/par.err" "$run/par.stats"
			wrong=1
		done
	done
	return "$wrong"
}

# generate <wrapper> <directory for reports>: the generated programs. The suite
# takes the reports of a program away and fails with them.
generate() {
	# One worker says nothing of several.
	[ "$kind" = address ] || export AGL_STRESS_SEEDS=none
	AGL_CLANG=$run/$1 AGL_GEN_REPORTS=$2 AGL_GEN_SEEDS=$seeds \
		AGL_GEN_REPEAT=".claude/scripts/sanitize.sh $kind generated {}" \
		cargo test --locked -p agl --test gen_suite gen_suite -- --exact --nocapture
}

# planted <fault> <failure>: some generated program must fail so with the fault.
planted() {
	(
		export AGL_SANITIZE_BUG="$1" AGL_GEN_WANT="$2"
		step "planted-$1" generate cc-planted "$run/control"
	) || failed=1
}

if [ -z "$generated" ]; then
	"${kind}_controls"
	rm -rf "$run/control"
	mkdir "$run/control" || exit 2
	if [ "$kind" = address ]; then
		# Memory stays right, so only the output can tell.
		planted in-place 'the build stdout'
	else
		for fault in unmarked unmarked-into unmarked-copy written-shared copied-count; do
			planted "$fault" 'report data'
		done
	fi
fi
if [ "$failed" -ne 0 ]; then
	echo "sanitize.sh: a control did not do what it should, so the suites would prove nothing"
	exit 1
fi

if [ -z "$generated" ]; then
	threaded=
	[ "$kind" = address ] || threaded='-- pool:: konst:: count:: list:: table:: tree:: heap:: deque:: lock:: bias:: par:: helpers::'
	# shellcheck disable=SC2086 # the filters are words
	step unit-tests unit "$run/log" '' $threaded &
	units=$!
	AGL_CLANG=$run/cc-sim step sim_suite cargo test --locked -p agl --test sim_suite &
	sim=$!
	# One worker runs nothing new on four.
	[ "$kind" = address ] || export AGL_STRESS_SEEDS=none
	AGL_CLANG=$run/cc-build step build_suite cargo test --locked -p agl --test build_suite &
	build=$!
	unset AGL_STRESS_SEEDS
	for job in $units $sim $build; do
		wait "$job" || failed=1
	done
	step par_map par_map || failed=1
	if [ "$kind" = thread ]; then
		(
			export AGL_SUITE_ONLY_TASKS=1 AGL_CLANG="$run/cc-tasks"
			step tasks cargo test --locked -p agl --test build_suite
		) || failed=1
	fi
fi
step gen_suite generate cc-gen "$run/log" || failed=1
grep '^gen_suite: ' "$run/gen_suite.log"

# lines <name> <file> <what>: that the file has any, and how many.
lines() {
	n=$(cat "$2" 2>/dev/null | wc -l | tr -d ' ')
	[ "$n" -gt 0 ]
	rc=$?
	echo "$1 rc=$rc ($n $3)"
	[ "$rc" -eq 0 ] || failed=1
}
# A suite that did not use its wrapper checked nothing, and one whose programs
# start no task has no two accesses that could race. A few generated ones may
# well start none.
parts='sim build gen'
[ -z "$generated" ] || parts=gen
[ -n "$generated" ] || lines par_map-programs "$run/cc-par.linked" "linked with the sanitizer"
if [ "$kind$generated" = thread ]; then
	lines tasks-programs "$run/cc-tasks.linked" "linked with the sanitizer"
	lines tasks-started "$run/cc-tasks.tasks" "runs started a task"
fi
for part in $parts; do
	lines "${part}_suite-programs" "$run/cc-$part.linked" "linked with the sanitizer"
	[ "$kind$seeds" != threadfull ] || lines "${part}_suite-tasks" "$run/cc-$part.tasks" "runs started a task"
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
