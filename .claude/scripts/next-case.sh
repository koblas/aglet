#!/bin/sh
# Prints free conformance case numbers for one kind, lowest first.
#
# usage: .claude/scripts/next-case.sh <kind> <0|1> [count]
#   kind    a directory under conformance/: lex, parse, fmt, check, test, api, fix, ...
#   0|1     0 for accepting cases, 1 for rejecting ones (decision C-2)
#   count   how many numbers to print (default 1)
#
# A number is taken if a case uses it in the working tree, on origin/main, or
# on any branch pushed to origin (an open pull request). So two sessions that
# start together rarely pick the same number, and nobody reserves a range.
# A session that has not pushed yet is not seen: a number picked twice is
# allowed, because the case's whole name is what names it (decision C-6).
set -u

kind=${1:?usage: next-case.sh <kind> <0|1> [count]}
class=${2:?usage: next-case.sh <kind> <0|1> [count]}
count=${3:-1}
case $class in 0 | 1) ;; *)
	echo "next-case.sh: class must be 0 or 1, got '$class'" >&2
	exit 2
	;;
esac
case $count in '' | *[!0-9]*)
	echo "next-case.sh: count must be a number, got '$count'" >&2
	exit 2
	;;
esac

root=$(git rev-parse --show-toplevel) || exit 2
cd "$root" || exit 2
if [ ! -d "conformance/$kind" ]; then
	echo "next-case.sh: no conformance/$kind" >&2
	exit 2
fi

# A failed fetch (offline) leaves the refs from the last one; say so and go on.
git fetch -q --prune origin 2>/dev/null || echo "next-case.sh: fetch failed, using the refs already here" >&2

taken=$(
	{
		ls "conformance/$kind"
		for ref in $(git for-each-ref --format='%(refname)' refs/remotes/origin); do
			git ls-tree --name-only "$ref" "conformance/$kind/" 2>/dev/null | sed 's|.*/||'
		done
	} | sed -n "s/^\\($class[0-9][0-9][0-9]\\)-.*/\\1/p" | sort -u
)

n=1
printed=0
while [ "$printed" -lt "$count" ] && [ "$n" -le 999 ]; do
	num=$(printf '%s%03d' "$class" "$n")
	if ! printf '%s\n' "$taken" | grep -qx "$num"; then
		echo "$num"
		printed=$((printed + 1))
	fi
	n=$((n + 1))
done
if [ "$printed" -lt "$count" ]; then
	echo "next-case.sh: only $printed free number(s) left for conformance/$kind class $class" >&2
	exit 1
fi
