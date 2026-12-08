# Toolchain

One binary, `agl`, holds every tool, and every command can answer in JSON
(DOC-SPEC 14). The tools are part of the language: an implementation without
them does not conform. This page lists what the specification defines and
what aglet builds today.

## Commands

| Command | Does | In aglet |
| --- | --- | --- |
| `agl check [path]` | Parses and checks every `.agl` file under `path` (default `.`). Reports every diagnostic it can, one per root cause | Lexical checks only |
| `agl explain <name>` | Prints the rule, an example and the fix for one diagnostic | Built |
| `agl lex <file>` | Prints the token stream of one file. A bootstrap aid, not in the specification | Built |
| `agl fix [--review]` | Applies every `safe` fix; with `--review`, also every `review` fix | Not yet |
| `agl fmt` | Rewrites files into canonical form | Built |
| `agl test [filter]` | Runs the tests whose cache key changed | Runs every test (no cache yet) over the core language; no flags yet |
| `agl run [-- args]` | Runs `main` in the interpreter with the real `Io` | Not yet |
| `agl build [--release]` | Compiles through the Rust backend | Phase 2 |
| `agl api [--check] [--diff <rev>]` | Writes or verifies the `api.agli` interface files, or labels a change as patch, minor or major | Not yet |
| `agl guide` | Prints a compact language reference sized for a model's context | Built: at most 40,000 bytes, every code block checked by `crates/agl/tests/guide.rs`; `--json` gives its sections |
| `agl oracle-diff`, `agl query`, `agl refactor`, `agl mutate`, `agl bench` | Protected-path review, code questions, semantic edits, mutation testing, benchmarks | Not in the binary yet |

A command that aglet does not build yet prints
`agl: this command is not implemented yet in the bootstrap compiler` and exits
with status 2.

`--json` is a global flag: it goes before or after the command, and makes the
command print one JSON object per line.

## Exit status

| Status | Meaning |
| --- | --- |
| 0 | Clean |
| 1 | Diagnostics or failures were reported |
| 2 | A usage or internal error |

A compiled AGL program exits 0 when `main` returns `Ok`, 1 when it returns
`Err`, and 101 on a trap.

## Limits

The interpreter that runs tests and evaluates constants enforces these limits
(DOC-SPEC 15). A test that passes one traps and fails alone; the run goes on.

| Limit | Value | Past it |
| --- | --- | --- |
| Call depth | 50,000 calls | Trap `StackOverflow` |
| Nesting | The interpreter's stack, 1 GiB less 64 MiB | Trap `StackOverflow` |
| Heap | 512 MiB per test, or per constant | Trap `OutOfMemory` |
| Compile-time evaluation | 100,000,000 steps per constant initializer | Error `type-constant-unfinished` from `agl check`, not a trap |
| Test steps | 1,000,000,000 steps per test, across all its tasks | The test fails, kind `steps`; not a trap |

`agl check` evaluates every constant's initializer of a package that has no
other diagnostic. A step is one expression evaluated, or one item a sequence
yields. An initializer that traps is `type-constant-traps`; one still running when its budget
is spent is `type-constant-unfinished`. A test has a budget of its own, counted over every task it
starts, so a test that never ends fails at the same step on every machine,
naming the task that was running. `isolate` does not catch it.

A package can lower these limits in `agl.toml`. This is a setting of aglet,
the bootstrap toolchain, not of the language; its conformance cases use it to
reach each limit without using much memory:

```toml
[bootstrap.limits]
calls = 2000      # call depth
heap_mib = 16     # heap per test or constant, in MiB
stack_mib = 16    # interpreter stack, in MiB; never above the default
steps = 1000000   # steps per constant initializer, and per test
```

Each value is a positive integer, and each one left out keeps its default. Any
other key in the table makes `agl.toml` unreadable (`package-manifest-invalid`).

## Diagnostics

Text output, from `agl check` on a file with two mistakes:

```text
demo.agl:5:9-5:11: error[foreign-compound-assignment] there is no `+=`; write `x = x + y`
  docs: agl explain foreign-compound-assignment
demo.agl:6:13-6:16: error[lex-number-invalid] a Float literal needs digits on both sides of the dot
  fix (safe): write `1.0e9`
    6:13-6:16 -> "1.0e9"
  docs: agl explain lex-number-invalid
```

The same second diagnostic with `--json`, pretty-printed here:

```json
{
  "code": "lex-number-invalid",
  "severity": "error",
  "message": "a Float literal needs digits on both sides of the dot",
  "span": {
    "file": "demo.agl",
    "start": { "line": 6, "col": 13 },
    "end": { "line": 6, "col": 16 }
  },
  "related": [],
  "fixes": [
    {
      "title": "write `1.0e9`",
      "applicability": "safe",
      "edits": [
        {
          "span": {
            "file": "demo.agl",
            "start": { "line": 6, "col": 13 },
            "end": { "line": 6, "col": 16 }
          },
          "replace": "1.0e9"
        }
      ]
    }
  ],
  "docs": "agl explain lex-number-invalid"
}
```

- `severity` is `error` or `note`. There are no warnings and no way to
  silence a diagnostic.
- Lines and columns start at 1. Columns count Unicode scalar values.
- A `safe` fix removes its diagnostic and cannot change the meaning of code
  that already compiled. A `review` fix changes behavior or guesses intent.
- Output is ordered by file, then position, and is the same on every run.

Diagnostic names, their areas and `agl explain`: [Diagnostics](diagnostics.md).

## Token stream

`agl lex` prints one token per line: position, kind, source text, and the
cooked value when it differs from the text.

```text
$ agl lex total.agl
    1:1 keyword      "let"
    1:5 lower        "s"
    1:7 punct        "="
    1:9 fstring_start "f\""
   1:11 string_part  "n: "
   1:14 interp_open  "{"
   1:15 lower        "n"
   1:16 interp_close "}"
   1:17 string_end   "\""
   1:18 newline      "\n"
    2:1 eof          ""
```

With `--json` it prints the array that the lexer's conformance cases record in
`tokens.json`.
