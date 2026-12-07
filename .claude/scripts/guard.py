#!/usr/bin/env python3
"""PreToolUse hook: the aglet rules that have no exceptions, enforced.

Wired in .claude/settings.json for Bash, Edit and Write. It reads the hook's
JSON on stdin and exits 2 with a reason on stderr to block the call; any other
exit lets it through. The rules, each stated in CLAUDE.md or .claude/rules/git.md:

1. Never merge a pull request (`gh pr merge`). The user merges.
2. Open a pull request only for a commit the gate passed on (`gh pr create`).
   verify.sh records the tree it passed on; HEAD's tree must be that tree.
3. Never edit CHANGELOG.md, version.txt or .release-please-manifest.json.
   release-please owns them.

It guards Claude's tool calls only, and only the plain form of each command:
it is a seat belt for a slip, not a wall. A fault in the guard itself lets the
call through, so a bug here cannot stop a session.
"""

import json
import os
import re
import subprocess
import sys

RELEASE_FILES = {"CHANGELOG.md", "version.txt", ".release-please-manifest.json"}
# The command at the start of a line or after a shell separator, not the same
# words inside a message or a file body on the same line.
AT_COMMAND = r"(?:^|[;&|(]\s*|\bthen\s+|\bdo\s+)"
MERGE = re.compile(AT_COMMAND + r"gh\s+pr\s+merge\b", re.M)
CREATE = re.compile(AT_COMMAND + r"gh\s+pr\s+create\b", re.M)


def git(cwd, *args):
    out = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True)
    return out.stdout.strip() if out.returncode == 0 else None


def block(reason):
    print(f"aglet guard: {reason}", file=sys.stderr)
    sys.exit(2)


def check_bash(command, cwd):
    if MERGE.search(command):
        block("`gh pr merge` is not allowed. Never merge: report the checks and leave the "
              "merge to the user (agl-slice step 10).")
    if CREATE.search(command):
        git_dir = git(cwd, "rev-parse", "--absolute-git-dir")
        head_tree = git(cwd, "rev-parse", "HEAD^{tree}")
        if not git_dir or not head_tree:
            return
        try:
            with open(os.path.join(git_dir, "aglet-verify-ok")) as fh:
                passed_tree = fh.read().strip()
        except OSError:
            passed_tree = None
        if passed_tree != head_tree:
            block("`gh pr create` needs the gate to have passed on the commit being opened. "
                  "Run .claude/scripts/verify.sh, commit what it changed, and then open the "
                  "pull request in a call of its own (the guard reads HEAD before the call "
                  "runs, so `git commit && gh pr create` in one call is checked against the "
                  "old HEAD).")


def check_edit(path, cwd):
    root = git(cwd, "rev-parse", "--show-toplevel")
    if not root or not path:
        return
    full = os.path.realpath(path if os.path.isabs(path) else os.path.join(cwd, path))
    rel = os.path.relpath(full, os.path.realpath(root))
    if rel in RELEASE_FILES:
        block(f"{rel} belongs to release-please. Never edit it by hand; a wrong changelog "
              "line is fixed with a commit override in the merged PR's body (.claude/rules/git.md).")


def main():
    try:
        event = json.load(sys.stdin)
        tool = event.get("tool_name")
        inp = event.get("tool_input") or {}
        cwd = event.get("cwd") or os.getcwd()
        if tool == "Bash":
            check_bash(inp.get("command") or "", cwd)
        elif tool in ("Edit", "Write"):
            check_edit(inp.get("file_path"), cwd)
    except SystemExit:
        raise
    except Exception as err:  # fail open: see the module docstring
        print(f"aglet guard: skipped ({err})", file=sys.stderr)
    sys.exit(0)


if __name__ == "__main__":
    main()
