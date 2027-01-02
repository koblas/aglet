#!/usr/bin/env bash
# Prints docs_only=true when every file a pull request or a push to main
# changes is documentation, so that rust.yml and g1.yml can leave out the jobs
# no page can break. Anything in doubt prints false, which runs them all.
#
# Usage: docs-only.sh <event name> [<sha before the push>]
#
# A pattern belongs below only if nothing outside the `docs_*` test files
# reads what it matches: rust.yml still runs those. Other Markdown is not
# documentation here: `agl guide` prints crates/agl/src/guide.md, and the
# tasks' prompts under g1/ and g3/ are tested.
set -euo pipefail

docs='^(docs/.*|mkdocs\.yml|README\.md|CLAUDE\.md|\.claude/.*\.md)$'

base=
case "$1" in
# HEAD is the pull request merged into main, and its first parent is that main.
pull_request) if git rev-parse -q --verify 'HEAD^2' >/dev/null; then base='HEAD^1'; fi ;;
push) if git fetch -q --depth=1 origin "$2"; then base=$2; fi ;;
esac

docs_only=false
# --no-renames lists a file moved into docs/ under its old path too.
if [ -n "$base" ] && files=$(git diff --no-renames --name-only "$base" HEAD) && [ -n "$files" ] &&
	! grep -qvE "$docs" <<<"$files"; then
	docs_only=true
fi
echo "docs_only=$docs_only"
